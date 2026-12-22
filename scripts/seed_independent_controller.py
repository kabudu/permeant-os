"""AWS supervisor-loss controller. Receives pins and metrics, never recovery shares."""
from contextlib import ExitStack
from datetime import datetime, timezone
import ipaddress
import json
from pathlib import Path
import subprocess
import sys
import time

from seed_ha_controller import ssh, run
from seed_mlx import require

CMD = ".venv/bin/python -B scripts/seed_independent.py "
FOUR = "PYTHONPATH=threshold-libs python3 -B scripts/seed_four.py "
GPU = "PYTHONPATH=threshold-libs .venv/bin/python -B scripts/seed_four.py "


def release_links(states, ips):
    # Separate trust root for share transport. D never gets Raft or client keys.
    import tempfile
    import os
    from seed_ha_controller import certificates, configure
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        certificates(root, ips)
        for i, state in enumerate(states):
            directory = root/str(i)
            names = ["release.ca", "release.crt", "release.key"]
            for name in names:
                (directory/name.replace("release", "peer")).rename(directory/name)
            data = run("tar", "-C", directory, "-cf", "-", *names, stdout=subprocess.PIPE,
                       env=dict(os.environ, COPYFILE_DISABLE="1")).stdout
            run(*ssh(state, "tar -xf - -C private"), input=data)
    configure(states[:3], ips[:3], independent=True)


def now():
    return datetime.now(timezone.utc).isoformat()


def write(root, name, report):
    with (root/name).open("x") as file:
        json.dump(report, file, indent=2)


def publication(states, ips, snapshot, root):
    four = len(states) == 4
    with ExitStack() as stack:
        jobs = []
        for role in ("abd" if four else "ab"):
            state = states["abcd".index(role)]
            cmd = (FOUR if four else CMD)+"store "+role+" "+" ".join(ips)
            job = stack.enter_context(subprocess.Popen(ssh(state, cmd), stdout=subprocess.PIPE))
            require(job.stdout.readline() == b"ready\n", "share receiver failed")
            jobs.append(job)
        exe = FOUR if four else "python3 -B scripts/seed_independent.py "
        dest = ssh(states[2], exe+"distribute c "+" ".join(ips))
        result = run(sys.executable, "-B", Path(__file__).with_name("seed_source.py"),
                     snapshot, *dest, stdout=subprocess.PIPE, timeout=190)
        for job in jobs:
            require(job.wait(timeout=10) == 0, "share handoff failed")
    pub = json.loads(result.stdout)
    require(pub["source_terminated"] and pub["history_bytes"] == 7744, "source not stopped")
    write(root, "publication.json", dict(pub, observed_at=now(), observed_monotonic=time.monotonic()))
    print("all shares acknowledged; source terminated", flush=True)


def check_loss(state):
    require(state.get("cleanup_verified_at") and not Path(state["pem_file"]).exists(),
            "supervisor cleanup incomplete")
    status = run("aws", "ec2", "describe-instances", "--region", state["region"],
                 "--instance-ids", state["instance_id"], "--query",
                 "Reservations[0].Instances[0].State.Name", "--output", "text",
                 stdout=subprocess.PIPE, text=True).stdout.strip()
    require(status == "terminated", "supervisor is not terminated")
    return now()

def recover(states, ips, root, *, resume=False):
    pub = json.loads((root/"publication.json").read_text())
    require(pub["source_terminated"], "source still active")
    terminated = check_loss(states[2])
    start = time.monotonic()
    print("AWS termination verified; starting independent recovery", flush=True)
    four = len(states) == 4
    addresses = " ".join(ips[:2]+ips[3:])
    command = GPU if four else CMD
    mode = "resume" if resume else "recover"
    require(not resume or four, "resume requires threshold mode")
    with ExitStack() as stack:
        faults = []
        if four:
            for role in "ab":
                job = stack.enter_context(subprocess.Popen(
                    ssh(states[3], FOUR+"fault "+role+" "+addresses), stdout=subprocess.PIPE))
                require(job.stdout.readline() == b"ready\n", "fault service unavailable")
                faults.append(job)
        a = stack.enter_context(subprocess.Popen(
            ssh(states[0], command+mode+" a "+addresses), stdout=subprocess.PIPE))
        require(a.stdout.readline() == b"ready\n", "listener failed")
        b = run(*ssh(states[1], command+mode+" b "+addresses), stdout=subprocess.PIPE)
        data, _ = a.communicate(timeout=30)
        require(a.returncode == 0, "A failed")
        reports = [json.loads(data), json.loads(b.stdout)]
        for job in faults:
            require(job.wait(timeout=5) == 0, "fault service failed")
        if four:
            require(all(r["approved_holders"] == ["a", "b"] and r["rejected_holder"] == "d"
                        and r["corrupt_signature_valid"] and r["insufficient_batches_rejected"] == 3
                        for r in reports), "threshold evidence missing")
    end = time.monotonic()
    left, right = reports
    require(left["ledger_sha256"] == right["ledger_sha256"]
            and left["pins"] == right["pins"] == pub["pins"]
            and ((resume and all(r["resumed_fence"] and r["fence_won"] is None for r in reports))
                 or (not resume and left["fence_won"] != right["fence_won"]))
            and left["granted"] != right["granted"]
            and [r["role"] for r in reports] == ["a", "b"], "inconsistent evidence")
    winner = next(r for r in reports if r["granted"])
    bound = left["start_bound_s"]
    report = dict(supervisor_terminated_at_check=terminated,
                  supervisor_cleanup_at=states[2]["cleanup_verified_at"],
                  source_exit_to_recovery_launch_s=start-pub["observed_monotonic"],
                  launch_to_both_reports_s=end-start,
                  source_exit_to_both_reports_s=end-pub["observed_monotonic"],
                  winner=winner["role"], authorised_writers=1,
                  confirmation_lower_s=winner["completed_s"],
                  confirmation_upper_s=winner["completed_s"]+(bound if winner is right else 0),
                  replicas=dict(a=left, b=right))
    write(root, "result.json", report)
    print(json.dumps(report))


if __name__ == "__main__":
    action, snapshot, *args = sys.argv[1:]
    count = len(args)//2
    require(count in (3, 4), "invalid cluster")
    paths, ips = args[:count], args[count:]
    states = [json.loads(Path(p).read_text()) for p in paths]
    require(len({state["instance_id"] for state in states}) == count, "duplicate host")
    ips = [str(ipaddress.IPv4Address(ip)) for ip in ips]
    require(len(set(ips)) == len(ips) == count and all(ipaddress.ip_address(ip).is_private for ip in ips),
            "invalid topology")
    root = Path(paths[0]).parent
    if action == "configure" and count == 4:
        release_links(states, ips)
    elif action == "publish":
        publication(states, ips, snapshot, root)
    elif action in ("recover", "resume"):
        recover(states, ips, root, resume=action == "resume")
    else:
        raise ValueError("unexpected command")
