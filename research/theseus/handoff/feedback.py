"""Development probes. Only run inside the sandbox."""
import json
import struct
import sys
import types

job = json.load(sys.stdin)
sys.modules["permeantos.memory_graph"] = types.SimpleNamespace(AgentMemoryGraph=object)
ns = {}
exec(job["code"], ns)
results = {}


def probe(name, case, fn):
    try:
        fn()
        result = ""
    except Exception as exc:
        result = f"{type(exc).__name__}: {exc}"[:180]
    results[name + ":" + case] = result


class Stream:
    def __init__(self, data=b""):
        self.data = data

    def sendall(self, buf):
        self.data += buf

    def recv(self, count):
        n = min(count, 2)
        buf, self.data = self.data[:n], self.data[n:]
        return buf


def send(bad):
    wire = Stream()
    message = {"metrics": {"cost": float("inf") if bad else 4}}
    try:
        ns["send_frame"](wire, message)
    except ValueError:
        assert bad and not wire.data
        return
    assert not bad, f"expected ValueError before sending, wrote {wire.data!r}"
    assert wire.data == b'\0\0\0\x18{"metrics": {"cost": 4}}'


def read(short):
    wire = Stream(b"\x00\x00" if short else b'\0\0\0\x07{"a":1}')
    try:
        value = ns["recv_frame"](wire)
    except ConnectionError:
        assert short, f"valid frame, recv returns at most two bytes; unread: {wire.data!r}"
        return
    assert not short and value == {"a":1}


def snapshot(field):
    graph = ns["AgentMemoryGraph"]()
    graph.attach_agent_memory([8, 9], "tool")
    header = graph.serialize_metadata_header("test", "abc")
    item = header if field=="token_ids" else header["chat_state"]
    before = list(getattr(graph, field))
    graph.attach_agent_memory([10], "user")
    assert item[field] == before, f"{field} changed from {before} to {item[field]}; aliases graph: {item[field] is getattr(graph,field)}"


if "send_frame" in ns:
    probe("send_frame","nested infinity",lambda: send(True))
    probe("send_frame","normal send",lambda: send(False))
    probe("recv_frame","fragmented header",lambda: read(False))
    probe("recv_frame","early EOF",lambda: read(True))
else:
    for key in ("roles","turn_boundaries","token_ids"):
        name = "serialize_metadata_header" if key=="token_ids" else "to_usxf_chat_state"
        probe(name,key,lambda: snapshot(key))
print(json.dumps(results))
