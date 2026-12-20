"""Controller for disposable private etcd peers. No AWS credentials on targets."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

from seed_mlx import require

VERSION = "3.7.5"
PIN = "c94423a71b2fd7ce4f291968ae7d7bc76194ee16b99d2d8a83001f25f64712b4"


def run(*argv, **kwargs):
    return subprocess.run(argv, check=True, timeout=kwargs.pop("timeout", 90), **kwargs)


def certificates(root, addresses, *, independent=False):
    def openssl(*args):
        run("openssl", *args, cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    for role in ("peer", "client"):
        openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                "-subj", f"/CN=seed-{role}-ca", "-addext", "basicConstraints=critical,CA:TRUE",
                "-keyout", role+".key", "-out", role+".ca")
    for i, address in enumerate(addresses):
        folder = root/str(i)
        folder.mkdir()
        for role in ("peer", "server", "client"):
            if role == "client" and i != 0 and not independent:
                continue
            ca = "peer" if role == "peer" else "client"
            name = f"{i}/{role}"
            openssl("req", "-new", "-newkey", "rsa:2048", "-nodes",
                    "-subj", f"/CN={role}-{i}", "-addext", f"subjectAltName=IP:{address}",
                    "-addext", "extendedKeyUsage="+dict(peer="clientAuth,serverAuth",
                       # The embedded JSON gateway uses its server cert for local gRPC.
                       server="serverAuth,clientAuth", client="clientAuth")[role],
                    "-keyout", name+".key", "-out", "request")
            openssl("x509", "-req", "-in", "request", "-CA", ca+".ca", "-CAkey", ca+".key",
                    "-days", "1", "-copy_extensions", "copy", "-out", name+".crt")
            (folder/(ca+".ca")).write_bytes((root/(ca+".ca")).read_bytes())


def etcd_args(i, addresses, *, peer_ports=None, client_port=2379):
    url = "https://"+addresses[i]
    peer_ports = peer_ports or [2380]*len(addresses)
    cluster = ",".join(f"m{j}=https://{host}:{peer_ports[j]}" for j, host in enumerate(addresses))
    peer = f"{url}:{peer_ports[i]}"
    client = f"{url}:{client_port}"
    return ["--name", f"m{i}", "--data-dir", "private/data", "--initial-cluster", cluster,
            "--initial-advertise-peer-urls", peer, "--listen-peer-urls", peer,
            "--listen-client-urls", client, "--advertise-client-urls", client,
            "--peer-cert-file=private/peer.crt", "--peer-key-file=private/peer.key",
            "--peer-client-cert-auth=true", "--peer-trusted-ca-file=private/peer.ca",
            "--cert-file=private/server.crt", "--key-file=private/server.key",
            "--client-cert-auth=true", "--trusted-ca-file=private/client.ca",
            "--enable-grpc-gateway=true", "--log-level=warn"]


def ssh(state, cmd):
    return ["ssh", "-o", "ConnectTimeout=10", "-o", "BatchMode=yes", "-o",
            "StrictHostKeyChecking=yes", "-o", "UserKnownHostsFile="+state["known_hosts_file"],
            "-i", state["pem_file"], "ubuntu@"+state["public_ip"], "cd seed && "+cmd]


def configure(states, addresses, *, independent=False):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        certificates(root, addresses, independent=independent)

        def start(i):
            payload = run("tar", "-C", root/str(i), "-cf", "-", ".", stdout=subprocess.PIPE,
                          env=dict(os.environ, COPYFILE_DISABLE="1")).stdout
            args = ["sudo", "systemd-run", "--collect", "--unit=seed-etcd", "--uid=ubuntu",
                    "--working-directory=/home/ubuntu/seed", "-p", "RuntimeMaxSec=1800",
                    "-p", "UMask=0077", "/home/ubuntu/seed/etcd", *etcd_args(i, addresses)]
            run(*ssh(states[i], "tar -xf - -C private && "+shlex.join(args)), input=payload)

        with ThreadPoolExecutor(3) as pool:
            list(pool.map(start, range(3)))
    supervisor = states[2] if independent else states[0]
    run(*ssh(supervisor, "python3 -B scripts/seed_ha.py setup "+" ".join(addresses)))


def install():
    name = f"etcd-v{VERSION}-linux-amd64"
    with tempfile.TemporaryDirectory() as tmp:
        archive = Path(tmp)/"etcd.tar.gz"
        run("curl", "-fsSL", "--retry", "2", "-o", archive,
            f"https://github.com/etcd-io/etcd/releases/download/v{VERSION}/{name}.tar.gz")
        require(hashlib.sha256(archive.read_bytes()).hexdigest() == PIN, "wrong etcd binary")
        run("tar", "-xzf", archive, "--strip-components=1", name+"/etcd", name+"/etcdctl")

def drill(states, addresses, root):
    command = ".venv/bin/python -B scripts/seed_ha.py "
    server = ssh(states[0], command+"run "+" ".join(addresses))
    with subprocess.Popen(server, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as proc:
        require(proc.stdout.readline().strip() == "ready", "supervisor unavailable")
        with ThreadPoolExecutor(1) as pool:
            job = pool.submit(run, *ssh(states[1], command+"peer "+addresses[0]),
                              stdout=subprocess.PIPE)
            require(proc.stdout.readline().strip() == "cut", "not ready to isolate")
            # Drop both directions of existing and future Raft sessions, not client or SSH.
            rules = [f"sudo -n iptables -w 3 -I {chain} -p tcp --{side}port 2380 -j DROP"
                     for chain in ("INPUT", "OUTPUT") for side in ("s", "d")]
            run(*ssh(states[2], " && ".join(rules)))
            print("witness Raft links isolated", flush=True)
            out, _ = proc.communicate("isolated\n", timeout=75)
            require(proc.returncode == 0, "supervisor failed")
            report = json.loads(out)
            peer = json.loads(job.result().stdout)
    publication = json.loads((root/"publication.json").read_text())
    require(publication["source_terminated"] and publication["pins"] == report["seed_pins"]
            and peer["retry"] == report["remote_retry"], "inconsistent evidence")
    for key, value in (("result", report), ("peer", peer)):
        with (root/(key+".json")).open("x") as file:
            json.dump(value, file, indent=2)
    print(json.dumps(report))


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1] == "install":
        install()
    else:
        action, a, b, c, *ips = sys.argv[1:]
        states = [json.loads(Path(path).read_text()) for path in (a, b, c)]
        addresses = [str(ipaddress.IPv4Address(ip)) for ip in ips]
        require(len(addresses) == len(set(addresses)) == 3 and
                all(ipaddress.ip_address(ip).is_private for ip in addresses), "wrong addresses")
        if action in ("configure", "independent"):
            configure(states, addresses, independent=action == "independent")
        elif action == "run":
            drill(states, addresses, Path(a).parent)
        else:
            raise ValueError("invalid controller action")
