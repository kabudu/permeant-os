"""Publish the pinned MLX history over SSH, then stop only the disposable source."""
import hashlib
import json
from pathlib import Path
import selectors
import subprocess
import sys
import time

from seed_mlx import CURSOR, require


def capture(snapshot, destination):
    argv = [sys.executable, "-B", Path(__file__).with_name("seed_mlx.py"), "publish", snapshot]
    with subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as source:
        try:
            raw = bytearray()
            deadline = time.monotonic() + 120
            with selectors.DefaultSelector() as events:
                events.register(source.stdout, selectors.EVENT_READ)
                while len(raw) < 7744:
                    require(events.select(max(0, deadline - time.monotonic())), "capture timeout")
                    data = source.stdout.read(7744-len(raw))
                    require(data, "incomplete cursor")
                    raw.extend(data)
            require(hashlib.sha256(raw).hexdigest() == CURSOR, "different MLX cursor")
            ack = subprocess.run(destination, input=raw, stdout=subprocess.PIPE, check=True, timeout=60)
            pins = json.loads(ack.stdout)
            require(len(pins) == 2 and pins[0] != pins[1], "missing generation acknowledgement")
            require(source.poll() is None, "source exited before durable publication")
        finally:
            source.kill()
            source.wait(timeout=10)
        require(source.returncode == -9, "unexpected source status")
    print(json.dumps(dict(source_terminated=True, history_bytes=len(raw), pins=pins)))


if __name__ == "__main__":
    capture(sys.argv[1], sys.argv[2:])
