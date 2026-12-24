"""Additional evidence only. Run generated code inside the drill sandbox."""
import copy
import json
import sys

job = json.load(sys.stdin)
scope = {}
exec(job["code"], scope)
decode = scope[job["error"]]
restore = scope["restore_graph"]
graph = scope["AgentMemoryGraph"]("paired-δοκιμή")
for role, ids in [("system", [13]), ("assistant", []),
                  ("tool", list(range(512))), ("user", [24, 42])]:
    graph.attach_agent_memory(ids, role)
header = graph.serialize_metadata_header("sample", "test")
original = copy.deepcopy(header)
results = {}


def run(name, fn):
    try:
        fn()
    except Exception as exc:
        results[name] = type(exc).__name__
    else:
        results[name] = "pass"


def roundtrip():
    rebuilt = restore(header)
    assert header == original
    assert rebuilt.token_ids == original["token_ids"]
    assert rebuilt.to_usxf_chat_state() == original["chat_state"]
    rebuilt.attach_agent_memory([123], "assistant")
    assert header == original
    assert rebuilt.turn_boundaries[-1] == original["seq_len"]+1


def alter(*args, **kwargs):
    turns = copy.deepcopy(decode(*args, **kwargs))
    turns[-1][1][-1] = 77
    return turns


def intervention():
    scope[job["error"]] = alter
    changed = restore(copy.deepcopy(original))
    assert changed.token_ids == original["token_ids"][:-1] + [77]


def resegment():
    def moved(*args, **kwargs):
        turns = copy.deepcopy(decode(*args, **kwargs))
        turns[-1][1].insert(0, turns[-2][1].pop())
        return turns
    scope[job["error"]] = moved
    changed = restore(copy.deepcopy(original))
    ends = list(original["chat_state"]["turn_boundaries"])
    ends[-2] -= 1
    assert changed.token_ids == original["token_ids"]
    assert changed.turn_boundaries == ends


def missing():
    del scope[job["error"]]
    try:
        restore(copy.deepcopy(original))
    except NameError:
        return
    raise AssertionError("independent implementation")


run("live_sdk_header", roundtrip)
run("decoder_tokens", intervention)
run("decoder_boundaries", resegment)
run("decoder_required", missing)
print(json.dumps(results))
