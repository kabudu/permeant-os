"""After inflight armed, kill only the disposable leader and resume both peers."""
from concurrent.futures import ThreadPoolExecutor
import json
import subprocess
import sys
import time


def release(config):
    started = time.monotonic()

    def ssh(host, command):
        return subprocess.check_output(
            ["ssh", "-F", config, "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes",
             host, command], timeout=2, text=True).strip()

    def state(host):
        pid = ssh(host, "systemctl show -p MainPID --value ember-raft.service")
        if not pid.isdecimal() or int(pid) < 2:
            raise RuntimeError("no voter")
        return pid, ssh(host, "ps -o state= -p " + pid)

    def resume(host):
        pid, status = state(host)
        if status != "T":
            raise RuntimeError("follower not stopped")
        ssh(host, "sudo systemctl kill --signal=SIGCONT ember-raft.service")
        current, status = state(host)
        if current != pid or status not in ("S", "R", "D"):
            raise RuntimeError("follower restarted or still stopped")
        return pid

    ssh("authority", "sudo systemctl kill --signal=SIGKILL ember-raft.service")
    if ssh("authority", "systemctl show -p MainPID --value ember-raft.service") != "0":
        raise RuntimeError("leader still active")
    killed = time.time()
    with ThreadPoolExecutor(2) as pool:
        peers = dict(zip(("west", "east"), pool.map(resume, ("west", "east"))))
    return dict(leader_stopped=killed, followers_resumed=time.time(),
                elapsed=time.monotonic()-started, retained_pids=peers)


if __name__ == "__main__":
    print(json.dumps(release(sys.argv[1])))
