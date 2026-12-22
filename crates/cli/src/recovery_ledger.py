"""Test observer for the native voter API. No seed keys or model access."""
import base64
import http.client
import json
from pathlib import Path
import ssl
import sys
import time


def encode(value):
    return base64.b64encode(value.encode()).decode()


def packed(value):
    return encode(json.dumps(value, separators=(",", ":"), sort_keys=True))


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def unpack_backup(raw):
    if not raw.startswith(b"PSB1"):
        return json.loads(raw)
    packets = []
    pos = 4
    for _ in range(2):
        size = int.from_bytes(raw[pos:pos+2], "little")
        pos += 2
        packet = raw[pos:pos+size]
        require(size <= 32768 and len(packet) == size and packet.startswith(b"PAS1"),
                "invalid packet")
        packets.append(packet)
        pos += size
    meta = json.loads(raw[pos:])
    require(isinstance(meta, dict) and "key" not in meta and
            isinstance(meta.get("records"), list) and len(meta["records"]) == 2,
            "bad backup metadata")
    for record, packet in zip(meta["records"], packets):
        require(isinstance(record, dict) and "wire" not in record, "bad record")
        record["wire"] = list(packet)
    return meta


class Ledger:
    def __init__(self, request):
        self.cluster = request["cluster"]
        require(self.cluster.startswith("native:"), "native voter cluster required")
        self.peers = request["peers"]
        root = Path(request["tls"])
        self.ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        self.ctx.load_verify_locations(root/"client.ca")
        self.ctx.load_cert_chain(root/"client.crt", root/"client.key")

    def post(self, method, data):
        for host, port in self.peers:
            conn = http.client.HTTPSConnection(host, port, context=self.ctx, timeout=2)
            try:
                headers = {"Content-Type": "application/json", "x-permeant-cluster": self.cluster}
                conn.request("POST", "/permeant/v1/"+method, json.dumps(data), headers)
                reply = conn.getresponse()
                raw = reply.read(262145)
                if reply.status in (408, 500, 503, 504):
                    continue
                require(reply.status == 200 and len(raw) <= 262144, "gateway rejected request")
                result = json.loads(raw)
                require(result["header"]["cluster_id"] == self.cluster and "error" not in result,
                        "unexpected cluster")
                return result
            except (OSError, http.client.HTTPException):
                continue
            finally:
                conn.close()
        raise RuntimeError("quorum unavailable")

    def txn(self, checks, operations):
        return self.post("kv/txn", {"compare": checks, "success": operations})


def compare(key, revision=None):
    check = {"key": key, "result": "EQUAL"}
    if revision is None:
        return dict(check, target="VERSION", version="0")
    return dict(check, target="MOD", mod_revision=str(revision))


def put(key, value, **options):
    return {"request_put": dict(key=key, value=packed(value), **options)}


def protection(service):
    return encode("/permeant/protection/"+service)


def arm(service, request, phase):
    return put(protection(service), dict(request=request, phase=phase))


def begin_cycle(db, service, checks):
    """Only the last confirmed cycle (or a new service) allows intake."""
    key = protection(service)
    rows = db.post("kv/range", {"key": key}).get("kvs", [])
    if rows:
        cycle = json.loads(base64.b64decode(rows[0]["value"], validate=True))
        require(cycle["phase"] == "armed", "previous cycle not confirmed")
    checks.append(compare(key, rows[0]["mod_revision"] if rows else None))


def read_result(db, source, revision, result):
    response = db.txn([compare(source, revision)], [{"request_range": {"key": result}}])
    require(response.get("succeeded") is True, "source changed")
    rows = response["responses"][0]["response_range"].get("kvs", [])
    if not rows:
        return None
    require(len(rows) == 1 and rows[0]["key"] == result, "invalid receipt")
    return json.loads(base64.b64decode(rows[0]["value"], validate=True))


def workflow_ops(db, service, policy, checks, operations, receipt=None):
    """Bind state and dispatch to the same CAS as the fenced receipt."""
    if not service:
        return
    pending = encode("/permeant/outbox/"+service)
    checks.append(compare(pending))
    plan = policy.get("workflow")
    if plan is None:
        return
    require(plan["tool"] in ("archive_tokens", "publish_json", "postgres_report"), "unsupported tool")
    key = encode("/permeant/state/"+service)
    rows = db.post("kv/range", {"key":key}).get("kvs", [])
    prior = json.loads(base64.b64decode(rows[0]["value"], validate=True)) if rows else {}
    require(prior.get("request") == plan["previous"], "stale agent state")
    checks.append(compare(key, rows[0]["mod_revision"] if rows else None))
    memory = {**prior.get("memory", {}), **plan["updates"]}
    require(len(packed(memory)) <= 32768, "state exceeds limit")
    if receipt is not None:
        state = dict(memory=memory, request=policy["request"], cursor=receipt["cursor"],
                     epoch=receipt["epoch"], completed=prior.get("completed", 0)+1)
        operations.extend([put(key, state), put(pending, policy["request"])])


def run(req):
    db = Ledger(req)
    policy = req["policy"]
    service = req.get("service")
    slot = encode("/permeant/services/"+service) if service else None
    if not req.get("watch"):
        require(policy.get("service") == service, "service binding mismatch")
        if service:
            require(policy["agent"] == service+":"+policy["request"].removeprefix("sha256:"),
                    "wrong service request")
    if slot and req.get("watch"):
        current = db.post("kv/range", {"key": slot}).get("kvs", [])
        if not current:
            return {"waiting": True}
        policy["agent"] = json.loads(base64.b64decode(current[0]["value"], validate=True))
        require(policy["agent"].startswith(service+":") and "/" not in policy["agent"],
                "invalid service pointer")
    prefix = "/permeant/v1/" + policy["agent"] + "/"
    source = encode(prefix+"source")
    result = encode(prefix+"results/"+policy["request"])
    members = db.post("cluster/member/list", {})["members"]
    require(len({m["ID"] for m in members if not m.get("isLearner")}) == 3,
            "expected three voting members")
    live = encode(prefix+"publishing")
    backup = encode(prefix+"backup")
    if req.get("watch"):
        guards = [compare(slot, current[0]["mod_revision"])] if slot else []
        if slot:
            # A restarted standby must wait for the previous lease to expire.
            guards.append(compare(encode(prefix+"owner")))
        state = db.txn(guards + [compare(live)], [{"request_range": {"key": k}}
                                         for k in (source, backup)])
        if not state.get("succeeded"):
            return {"waiting": True}
        approved, saved = [r["response_range"].get("kvs", []) for r in state["responses"]]
        if not approved:
            return {"waiting": True}
        require(len(saved) == 1 and saved[0]["mod_revision"] == approved[0]["mod_revision"],
                "missing or stale independent checkpoint")
        return {"revision": saved[0]["mod_revision"], "agent": policy["agent"],
                "backup": unpack_backup(base64.b64decode(saved[0]["value"], validate=True))}
    if "publish" in req:
        previous = req["publish"]
        checks = [compare(source, previous), compare(result),
                  compare(encode(prefix+"owner"))]
        if previous is not None:
            checks.append(compare(encode(prefix+"fences/"+previous)))
        require(time.time() < req["expires"], "expired publication")
        if "complete" in req:
            require(previous is not None, "no source")
            operations = [put(result, req["complete"])]
        else:
            operations = [put(source, policy)]
        if "backup" in req:
            # A stalled writer cannot renew or finish after losing its lease.
            checks.append(compare(live, previous))
            if "complete" in req:
                operations.append({"request_delete_range": {"key": live}})
            else:
                lease = db.post("lease/grant", {"TTL": "2" if slot else "4"})["ID"]
                operations.extend([put(backup, req["backup"]),
                                   put(live, policy["head"], lease=lease)])
        else:
            checks.append(compare(backup))
        if slot:
            checks.append(compare(slot, previous))
            if previous is None:
                begin_cycle(db, service, checks)
            else:
                checks.append(compare(protection(service), previous))
            phase = "publishing"
            if "complete" in req:
                phase = "pending" if policy.get("workflow") else "armed"
            operations.append(arm(service, policy["request"], phase))
            operations.append({"request_delete_range": {"key": slot}} if "complete" in req
                              else put(slot, policy["agent"]))
        workflow_ops(db, service, policy, checks, operations, req.get("complete"))
        response = db.txn(checks, operations)
        if response.get("succeeded") is not True:
            # A retry can lose its CAS because the first attempt succeeded.
            target = result if "complete" in req else source
            rows = db.post("kv/range", {"key": target}).get("kvs", [])
            require(len(rows) == 1 and rows[0]["value"] == packed(req.get("complete", policy)),
                    "source superseded, fenced or completed")
            if "complete" not in req:
                current = rows[0]["mod_revision"]
                guards = [compare(live, current)] if "backup" in req else [compare(backup)]
                if slot:
                    guards.extend([compare(slot, current), compare(protection(service), current)])
                active = db.txn(guards + [compare(source, current), compare(result),
                                 compare(encode(prefix+"owner")),
                                 compare(encode(prefix+"fences/"+current))],
                                [{"request_range": {"key": source}}])
                require(active.get("succeeded") is True, "retry lost publication authority")
            return {"revision": rows[0]["mod_revision"]}
        return {"revision": response["header"]["revision"]}
    rows = db.post("kv/range", {"key": source}).get("kvs", [])
    require(len(rows) == 1 and rows[0]["key"] == source, "missing source")
    row = rows[0]
    require(json.loads(base64.b64decode(row["value"], validate=True)) == policy,
            "request not approved")
    rev = row["mod_revision"]
    fence = encode(prefix+"fences/"+rev)
    owner = encode(prefix+"owner")
    require(req.get("observed", rev) == rev, "checkpoint changed")
    checks = [compare(source, rev), compare(result), compare(live)]
    if slot:
        checks.append(compare(slot, rev))
    if req["check"]:
        # Read all conditions at one revision. No lease or reservation.
        check = db.txn(checks + [compare(owner)], [{"request_range": {"key": source}}])
        require(check.get("succeeded") is True, "source changed, owner active or result exists")
        return {"approved": True}
    if "grant" not in req:
        existing = read_result(db, source, rev, result)
        if existing is not None:
            return {"receipt": existing}
        workflow_ops(db, service, policy, checks, [])
        ttl = min(60, req["expires"] - int(time.time()) - 2)
        require(ttl >= 5, "seed expiring")
        lease = db.post("lease/grant", {"TTL": str(ttl)})["ID"]
        operations = [put(fence, policy["epoch"]+1), put(owner, policy["head"], lease=lease)]
        guards = checks + [compare(owner)]
        if slot:
            # Reclaim after a crash only from the exact prior durable fence.
            rows = db.post("kv/range", {"key": fence}).get("kvs", [])
            prior = rows[0]["mod_revision"] if rows else None
            guards.extend([compare(fence, prior), compare(protection(service), prior or rev)])
            operations.append(arm(service, policy["request"], "recovering"))
        response = db.txn(guards, operations)
        if response.get("succeeded") is not True:
            # Reconcile a lost transaction reply only against our exact lease.
            state = db.txn(checks, [{"request_range": {"key": owner}},
                                    {"request_range": {"key": fence}}])
            require(state.get("succeeded") is True, "claim refused")
            ownership, fences = [item["response_range"].get("kvs", []) for item in state["responses"]]
            require(len(ownership) == len(fences) == 1 and ownership[0].get("lease") == lease
                    and ownership[0]["value"] == packed(policy["head"])
                    and ownership[0]["mod_revision"] == fences[0]["mod_revision"], "claim refused")
            return {"grant": {"source": rev, "revision": ownership[0]["mod_revision"]}}
        return {"grant": {"source": rev, "revision": response["header"]["revision"]}}

    grant = req["grant"]
    require(grant["source"] == rev, "superseded authority")
    token = grant["revision"]
    require(time.time() < req["expires"], "expired")
    # Only this transaction writes the user-visible result. A stale owner
    # cannot commit after lease deletion or another claimant's acquisition.
    operations = [put(result, req["receipt"]), {"request_delete_range": {"key": owner}}]
    if slot:
        require(req["receipt"]["fence_revision"] == token and req["receipt"]["policy"] == policy,
                "receipt authority mismatch")
        checks.append(compare(protection(service), token))
        operations.append(arm(service, policy["request"],
                              "pending" if policy.get("workflow") else "armed"))
        operations.append({"request_delete_range": {"key": slot}})
    workflow_ops(db, service, policy, checks, operations, req["receipt"])
    db.txn(checks + [compare(owner, token), compare(fence, token)], operations)
    durable = read_result(db, source, rev, result)
    require(durable == req["receipt"], "commit not confirmed")
    return {"receipt": durable}


if __name__ == "__main__":
    try:
        print(json.dumps(run(json.load(sys.stdin))))
    except RuntimeError as exc:
        print(json.dumps({"error": str(exc)}))
    except Exception:
        print(json.dumps({"error": "check TLS files and native voter configuration"}))
