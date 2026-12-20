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


def now():
    return datetime.now(timezone.utc).isoformat()


def write(root, name, report):
    with (root/name).open("x") as file:
        json.dump(report, file, indent=2)


def publication(states, ips, snapshot, root):
    with ExitStack() as stack:
        jobs = []
        for role, state in zip("ab", states[:2]):
            cmd = CMD+"store "+role+" "+" ".join(ips)
            job = stack.enter_context(subprocess.Popen(ssh(state, cmd), stdout=subprocess.PIPE))
            require(job.stdout.readline() == b"ready\n", "share receiver failed")
            jobs.append(job)
        dest = ssh(states[2], "python3 -B scripts/seed_independent.py distribute c "+" ".join(ips))
        result = run(sys.executable, "-B", Path(__file__).with_name("seed_source.py"),
                     snapshot, *dest, stdout=subprocess.PIPE, timeout=190)
        for job in jobs:
            require(job.wait(timeout=10) == 0, "share handoff failed")
    pub = json.loads(result.stdout)
    require(pub["source_terminated"] and pub["history_bytes"] == 7744, "source not stopped")
    write(root, "publication.json", dict(pub, observed_at=now(), observed_monotonic=time.monotonic()))
    print("both shares acknowledged; source terminated", flush=True)


def check_loss(state):
    require(state.get("cleanup_verified_at") and not Path(state["pem_file"]).exists(),
            "supervisor cleanup incomplete")
    status = run("aws", "ec2", "describe-instances", "--region", state["region"],
                 "--instance-ids", state["instance_id"], "--query",
                 "Reservations[0].Instances[0].State.Name", "--output", "text",
                 stdout=subprocess.PIPE, text=True).stdout.strip()
    require(status == "terminated", "supervisor is not terminated")
    return now()

def recover(states, ips, root):
    pub = json.loads((root/"publication.json").read_text())
    require(pub["source_terminated"], "source still active")
    terminated = check_loss(states[2])
    start = time.monotonic()
    print("AWS termination verified; starting independent recovery", flush=True)
    addresses = " ".join(ips[:2])
    with subprocess.Popen(ssh(states[0], CMD+"recover a "+addresses), stdout=subprocess.PIPE) as a:
        require(a.stdout.readline() == b"ready\n", "listener failed")
        b = run(*ssh(states[1], CMD+"recover b "+addresses), stdout=subprocess.PIPE)
        data, _ = a.communicate(timeout=30)
        require(a.returncode == 0, "A failed")
        reports = [json.loads(data), json.loads(b.stdout)]
    end = time.monotonic()
    left, right = reports
    require(left["ledger_sha256"] == right["ledger_sha256"]
            and left["pins"] == right["pins"] == pub["pins"]
            and left["fence_won"] != right["fence_won"]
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
    action, snapshot, a, b, c, *ips = sys.argv[1:]
    states = [json.loads(Path(p).read_text()) for p in (a, b, c)]
    require(len({state["instance_id"] for state in states}) == 3, "duplicate host")
    ips = [str(ipaddress.IPv4Address(ip)) for ip in ips]
    require(len(set(ips)) == len(ips) == 3, "invalid topology")
    root = Path(a).parent
    if action == "publish":
        publication(states, ips, snapshot, root)
    elif action == "recover":
        recover(states, ips, root)
    else:
        raise ValueError("unexpected command")
