"""Only run model code inside the disposable, networkless test container."""
import json
import socket
import struct
import sys


class Wire:
    def __init__(self, data=b"", chunk=1):
        self.data = data
        self.chunk = chunk
        self.sent = bytearray()

    def recv(self, count):
        assert 0 < count <= 65536
        n = min(count, self.chunk)
        data, self.data = self.data[:n], self.data[n:]
        return data

    def sendall(self, data):
        self.sent.extend(data)


def frame(body):
    return struct.pack(">I", len(body)) + body


def raises(error, func, *args):
    try:
        func(*args)
    except error:
        return
    raise AssertionError("wrong or missing error")


def evaluate(job):
    ns = dict(json=json, struct=struct, socket=socket)
    passed = []
    failed = {}

    def check(name, test):
        try:
            assert test()
        except Exception as exc:
            failed[name] = type(exc).__name__
        else:
            passed.append(name)

    try:
        exec(job["code"], ns)
        if job["stage"] == "helper":
            read = ns["_read_exact"]
            buf = Wire(b"12345")
            check("fragment", lambda: read(buf, 4) == b"1234" and buf.data == b"5")
            check("eof", lambda: raises(ConnectionError, read, Wire(b"1"), 4) is None)
            check("bounded", lambda: read(Wire(b"x"*70000, 70000), 70000) == b"x"*70000)
            check("zero", lambda: read(Wire(), 0) == b"")
        else:
            send, recv = ns["send_frame"], ns["recv_frame"]
            msg = {"text": "café", "v": [True, None]}
            body = json.dumps(msg, ensure_ascii=False, separators=(",", ":")).encode()
            check("fragment", lambda: recv(Wire(frame(body))) == msg)
            stream = Wire(frame(body)+frame(b"{}"), 4096)
            check("adjacent", lambda: recv(stream) == msg and recv(stream) == {})
            check("short_header", lambda: raises(ConnectionError, recv, Wire(b"\0\0")) is None)
            check("short_body", lambda: raises(ConnectionError, recv, Wire(frame(body)[:-1])) is None)
            check("invalid_json", lambda: raises(ValueError, recv, Wire(frame(b"{"))) is None)
            if job["stage"] == "finish":
                cap = ns.get("MAX_FRAME")
                check("limit", lambda: cap == 524288000)
                error = {"ValueError": ValueError, "OverflowError": OverflowError}[job["error"]]
                out = Wire()
                check("wire", lambda: send(out, msg) is None and out.sent == frame(body))
                bad = Wire()
                check("nan", lambda: raises(ValueError, send, bad, {"x": float("nan")}) is None and not bad.sent)
                # Lower the same module constant to test boundary conditions without allocating 500 MiB.
                ns["MAX_FRAME"] = len(body)
                exact = Wire()
                check("inclusive", lambda: send(exact, msg) is None and recv(Wire(exact.sent)) == msg)
                ns["MAX_FRAME"] -= 1
                large = Wire()
                check("reject_send", lambda: raises(error, send, large, msg) is None and not large.sent)
                incoming = Wire(frame(body), 4096)
                check("reject_recv", lambda: raises(error, recv, incoming) is None and incoming.data == body)
    except Exception as exc:
        failed["load"] = type(exc).__name__
    return {"passed": passed, "failed": failed}


if __name__ == "__main__":
    print(json.dumps(evaluate(json.load(sys.stdin))))
