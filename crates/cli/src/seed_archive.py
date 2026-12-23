"""Trusted effect dispatcher. Install beside recovery_ledger.py on a trusted host."""
import base64
import ipaddress
import json
import os
from pathlib import Path
import re
import runpy
import sqlite3
import stat
import sys
import tempfile
import time

bridge = runpy.run_path(str(Path(__file__).with_name("recovery_ledger.py")))
Ledger, compare, encode, put, require = (bridge[k] for k in
                                         ("Ledger", "compare", "encode", "put", "require"))


def archive(path, service, request, payload):
    """The idempotency record and the external mutation share a transaction."""
    db = sqlite3.connect(path)
    try:
        with db:
            db.execute("BEGIN IMMEDIATE")
            db.execute("CREATE TABLE IF NOT EXISTS reports (service TEXT, request TEXT, "
                       "payload TEXT NOT NULL, PRIMARY KEY(service,request))")
            db.execute("CREATE TABLE IF NOT EXISTS totals (service TEXT PRIMARY KEY, jobs INTEGER)")
            old = db.execute("SELECT payload FROM reports WHERE service=? AND request=?",
                             (service, request)).fetchone()
            if old:
                require(old[0] == payload, "conflicting effect replay")
                return False
            db.execute("INSERT INTO reports VALUES(?,?,?)", (service, request, payload))
            db.execute("INSERT OR IGNORE INTO totals VALUES(?,0)", (service,))
            db.execute("UPDATE totals SET jobs=jobs+1 WHERE service=?", (service,))
            return True
    finally:
        db.close()


def publish_json(directory, service, request, payload):
    """Publish a complete report exactly once on a private POSIX volume."""
    require(re.fullmatch(r"[A-Za-z0-9_.-]{1,63}", service) and
            re.fullmatch(r"sha256:[0-9a-f]{64}", request), "invalid report identity")
    data = payload.encode()
    target = Path(directory) / f"{service}-{request[7:]}.json"
    # A hard link creates the final name without replacing a competing writer.
    with tempfile.NamedTemporaryFile(dir=directory, prefix=".pending-") as tmp:
        tmp.write(data)
        tmp.flush()
        os.fsync(tmp.fileno())
        try:
            os.link(tmp.name, target)
            inserted = True
        except FileExistsError:
            fd = os.open(target, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
            with os.fdopen(fd, "rb") as existing:
                require(stat.S_ISREG(os.fstat(fd).st_mode) and
                        existing.read(len(data)+1) == data, "conflicting effect replay")
            inserted = False
    # Also sync on retry: the original writer may have died after link().
    parent = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(parent)
    finally:
        os.close(parent)
    return inserted


def postgres_options(path):
    """Operator-owned libpq settings, never a connection string from a job."""
    opts = json.loads(Path(path).read_text())
    required = {"host", "dbname", "user", "sslrootcert"}
    require(isinstance(opts, dict) and required <= opts.keys() and
            opts.keys() <= required | {"port", "sslcert", "sslkey", "passfile"} and
            all(isinstance(opts[k], str) and opts[k] for k in required),
            "invalid PostgreSQL settings")
    return dict(opts, sslmode="verify-full", gssencmode="disable", connect_timeout=4,
                tcp_user_timeout=5000, options="-c search_path=pg_catalog -c statement_timeout=5000 "
                "-c lock_timeout=3000 -c synchronous_commit=on")


def postgres_report(options, service, request, payload):
    import psycopg
    # The connection context commits before returning. On an ambiguous commit,
    # propagate the error: the outbox remains pending for the next worker.
    with psycopg.connect(**options) as db:
        row = db.execute(
            "INSERT INTO permeant.reports(service, request, payload) VALUES (%s,%s,%s) "
            "ON CONFLICT (service,request) DO NOTHING RETURNING request",
            (service, request, payload)).fetchone()
        if row is None:
            old = db.execute("SELECT payload FROM permeant.reports WHERE service=%s AND request=%s",
                             (service, request)).fetchone()
            require(old == (payload,), "conflicting effect replay")
            return False
        db.execute("INSERT INTO permeant.totals(service,jobs) VALUES (%s,1) "
                   "ON CONFLICT (service) DO UPDATE SET jobs=permeant.totals.jobs+1", (service,))
        return True


def adapters(config):
    """Only operator configuration binds a built-in tool to a destination."""
    paths = config.get("adapters")
    if paths is None:
        paths = {"archive_tokens": config.get("database")}
    else:
        require("database" not in config, "choose adapters or legacy database")
    registry = {"archive_tokens": archive, "publish_json": publish_json,
                "postgres_report": postgres_report}
    require(isinstance(paths, dict) and paths and paths.keys() <= registry.keys(),
            "unknown or empty tool configuration")
    routes = {}
    for name, path in paths.items():
        require(isinstance(path, (str, Path)) and str(path) not in ("", ":memory:"),
                "durable destination required")
        if name == "publish_json":
            require(Path(path).is_dir() and not Path(path).is_symlink() and
                    not Path(path).stat().st_mode & 0o077, "private report directory required")
        if name == "postgres_report":
            path = postgres_options(path)
        routes[name] = (registry[name], path)
    return routes


def read(db, key):
    rows = db.post("kv/range", {"key":key}).get("kvs", [])
    if not rows:
        return None, None
    require(len(rows) == 1 and rows[0]["key"] == key, "wrong key")
    return rows[0]["mod_revision"], json.loads(base64.b64decode(rows[0]["value"], validate=True))


def approved_postgres(db, service, options, guards):
    """Pin one operator-approved destination, even after reboot or DNS changes."""
    key = encode("/permeant/sinks/"+service+"/postgres_report")
    revision, target = read(db, key)
    require(revision and isinstance(target, dict), "missing approved PostgreSQL sink")
    host = options["host"]
    require("," not in host and not host.startswith(("/", "@")) and
            target == dict(host=host, address=target.get("address"),
                           port=int(options.get("port", 5432)), dbname=options["dbname"],
                           user=options["user"]), "unapproved PostgreSQL sink")
    address = str(ipaddress.ip_address(target["address"]))
    guards.append(compare(key, revision))
    return dict(options, hostaddr=address, port=target["port"], target_session_attrs="read-write")


def deliver(db, service, routes):
    pending = encode("/permeant/outbox/"+service)
    revision, request = read(db, pending)
    if not revision:
        return None
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", request), "invalid request")
    agent = service+":"+request[7:]
    result = encode("/permeant/v1/"+agent+"/results/"+request)
    state = encode("/permeant/state/"+service)
    ack = encode("/permeant/effects/"+service+"/"+request)
    sr, memory = read(db, state)
    rr, receipt = read(db, result)
    if sr != revision or rr != revision:
        require(read(db, pending)[0] != revision, "inconsistent outbox")
        return None
    policy = receipt["policy"]
    require(policy["service"] == service and policy["agent"] == agent and
            policy["request"] == memory["request"] == request, "unapproved effect")
    tool = policy["workflow"]["tool"]
    if isinstance(routes, (str, Path)):
        routes = adapters({"database": routes})
    require(tool in routes, "tool not enabled on this worker")
    apply, path = routes[tool]
    cycle = bridge["protection"](service)
    guards = [compare(k, revision) for k in (pending, state, result, cycle)] + [compare(ack)]
    if tool == "postgres_report":
        path = approved_postgres(db, service, path, guards)
    # Never apply a cached outbox after a restart or a change of authority.
    proof_read = db.post("kv/txn", {"compare": guards, "success": [
        {"request_range": {"key": cycle}}]})
    require(proof_read.get("succeeded") and
            proof_read["responses"][0]["response_range"]["kvs"][0]["value"] ==
            bridge["packed"](dict(request=request, phase="pending")), "stale effect authority")
    payload = json.dumps(dict(state=memory, receipt=receipt), sort_keys=True, separators=(",", ":"))
    inserted = apply(path, service, request, payload)
    proof = dict(revision=revision, tool=tool)
    response = db.txn(guards, [put(ack, proof), bridge["arm"](service, request, "armed"),
                               {"request_delete_range":{"key":pending}}])
    require(response.get("succeeded") or read(db, ack)[1] == proof, "effect unconfirmed")
    return dict(event="effect_confirmed", revision=revision, tool=tool, inserted=inserted,
                unix_ms=time.time_ns()//1000000)


def serve(config):
    os.umask(0o077)
    service = config["agent"]
    require(re.fullmatch(r"[A-Za-z0-9_.-]{1,63}", service), "invalid service")
    config["peers"] = [(host, int(port)) for host, port in
                       (addr.rsplit(":", 1) for addr in config["endpoints"])]
    db = Ledger(config)
    routes = adapters(config)
    while True:
        event = deliver(db, service, routes)
        if event:
            print(json.dumps(event), flush=True)
        time.sleep(.1)


if __name__ == "__main__":
    serve(json.loads(Path(sys.argv[1]).read_text()))
