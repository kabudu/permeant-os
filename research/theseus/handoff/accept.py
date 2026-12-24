"""Run only inside the disposable container. Never sent to a model."""
import json
import socket
import struct
import sys
import types

job = json.load(sys.stdin)
memory = types.ModuleType("permeantos.memory_graph")
sys.modules["permeantos.memory_graph"] = memory
memory.AgentMemoryGraph = object
ns = {}
exec(job["code"], ns)
results = {}


def probe(name, symbol, fn):
    try:
        assert fn()
        result = "pass"
    except Exception as exc:
        result = type(exc).__name__
    results[name] = [symbol, result]


class Wire:
    def __init__(self, data=b"", step=1):
        self.data, self.step, self.sent = data, step, b""

    def recv(self, n):
        assert n > 0
        size = min(n, self.step)
        data, self.data = self.data[:size], self.data[size:]
        return data

    def sendall(self, data):
        self.sent += data


def framed(msg):
    raw = json.dumps(msg).encode()
    return struct.pack(">I", len(raw)) + raw


def reject(value):
    wire = Wire()
    try:
        ns["send_frame"](wire, {"x": [value]})
    except ValueError:
        return not wire.sent
    return False


def transmit(msg):
    wire = Wire()
    ns["send_frame"](wire, msg)
    return wire.sent == framed(msg)


def receive(step):
    pair = [{"x": ["雪", True]}, {}]
    wire = Wire(b"".join(map(framed, pair)), step)
    return [ns["recv_frame"](wire) for _ in pair] == pair and not wire.data


def truncated(data):
    try:
        ns["recv_frame"](Wire(data))
    except ConnectionError:
        return True
    return False


def detached(symbol, reverse, count):
    graph = ns["AgentMemoryGraph"]()
    tokens = list(range(count))
    graph.attach_agent_memory(tokens.copy(), "user")
    old = graph.serialize_metadata_header("a", "b")
    chat = old["chat_state"]
    assert old["token_ids"] == tokens and chat["roles"] == ["user"]
    assert chat["turn_boundaries"] == [0, count]
    if reverse:
        old["token_ids"].append(100)
        chat["roles"].clear()
        chat["turn_boundaries"].clear()
        roles, bounds, ids = graph.roles, graph.turn_boundaries, graph.token_ids
    else:
        graph.attach_agent_memory([99], "assistant")
        roles, bounds, ids = chat["roles"], chat["turn_boundaries"], old["token_ids"]
    if symbol == "to_usxf_chat_state":
        return roles == ["user"] and bounds == [0, count]
    return ids == tokens and old["seq_len"] == count


if "send_frame" in ns:
    for x in ("nan", "inf", "-inf"):
        probe(x, "send_frame", lambda: reject(float(x)))
    probe("valid", "send_frame", lambda: transmit({"é": [1.5, None]}))
    for step in (1, 2, 3, 4096):
        probe(str(step), "recv_frame", lambda: receive(step))
    for n in (0, 2, 5):
        probe("short"+str(n), "recv_frame", lambda: truncated(framed({})[:n]))
else:
    for symbol in ("to_usxf_chat_state", "serialize_metadata_header"):
        for reverse in (False, True):
            for count in (0, 3, 257):
                probe(f"{symbol}-{reverse}-{count}", symbol,
                      lambda: detached(symbol, reverse, count))
print(json.dumps(results))
