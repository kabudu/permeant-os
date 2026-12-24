"""Container-only evaluator. Never import model output on the host."""
import copy
import hashlib
import json
import struct
import sys

job = json.load(sys.stdin)
ns = {}
exec(job["code"], ns)
helper = ns[job["error"]]
graph = ns["AgentMemoryGraph"]
full = job["stage"] == "full"
scores = {}
calls = []


def observed(*args, **kwargs):
    calls.append(1)
    return helper(*args, **kwargs)


ns[job["error"]] = observed


def fixture(turns):
    tokens, roles, ends = [], [], [0]
    for role, ids in turns:
        roles.append(role)
        tokens.extend(ids)
        ends.append(len(tokens))
    template = "sdk-λ"
    def digest(raw):
        return "sha256:" + hashlib.sha256(raw).hexdigest()
    blocks = [digest(b"".join(struct.pack(">I", t) for t in tokens[i:i+256]))
              for i in range(0,len(tokens),256)]
    return dict(seq_len=len(tokens), token_ids=tokens, block_size=256, block_hashes=blocks,
                chat_state=dict(template_name=template, template_hash=digest(template.encode()),
                                turn_boundaries=ends, roles=roles))


def check(name, turns, invalid=None):
    data = fixture(turns)
    if invalid:
        key, val = invalid
        (data["chat_state"] if key in data["chat_state"] else data)[key] = val
    before = copy.deepcopy(data)
    calls.clear()
    try:
        try:
            if full:
                result = ns["restore_graph"](data)
            else:
                result = helper(data["token_ids"], data["chat_state"])
        except ValueError:
            assert invalid
        else:
            assert not invalid
            if full:
                assert calls and isinstance(result, graph)
                data["token_ids"].clear()
                data["chat_state"]["roles"].clear()
                data["chat_state"]["turn_boundaries"].clear()
                assert result.token_ids == before["token_ids"]
                assert result.to_usxf_chat_state() == before["chat_state"]
                result.attach_agent_memory([5],"tool")
                assert result.token_ids == before["token_ids"] + [5]
                assert result.turn_boundaries[-1] == before["seq_len"]+1
            else:
                assert result == turns
        if not full or invalid:
            assert data == before
    except Exception as exc:
        scores[name] = type(exc).__name__
    else:
        scores[name] = "pass"


pair = [("user",[7,8]),("assistant",[9])]
check("empty", [])
check("pair", pair)
check("empty_turn", [("tool",[]),("system",[0]),("user",[])])
check("multiblock", [("system",list(range(255))),("assistant",[4294967295,3])])
check("exact_block", [("tool",list(range(256)))])
for key, value, label in [
    ("turn_boundaries",[1,2,3],"offset"), ("turn_boundaries",[0,2],"count"),
    ("turn_boundaries",[0,4,3],"decreasing"), ("turn_boundaries",[0,1,2],"tail"),
    ("turn_boundaries",[0,True,3],"boolean"), ("roles",["user","bad"],"role"),
    ("token_ids",[1,-1,3],"negative"), ("token_ids",[True,2,3],"bool_token"),
    ("token_ids",[1,2,2**32],"overflow")]:
    check(label,pair,(key,value))
if full:
    for key,value in [("block_size",4),("seq_len",4),("template_hash","bad"),
                      ("block_hashes",[]),("token_ids",[1,2,3])]:
        check(key,pair,(key,value))
    check("extra_hash",pair,("block_hashes",fixture(pair)["block_hashes"]+["extra"]))
    check("last_block",[("user",list(range(257)))],
          ("token_ids",list(range(256))+[0]))
if full:
    def substitute(*args, **kwargs):
        return [("tool",[7,8]),("system",[9])]
    ns[job["error"]] = substitute
    try:
        changed = ns["restore_graph"](fixture(pair))
        assert changed.roles == ["tool","system"]
        scores["dependency"] = "pass"
    except Exception as exc:
        scores["dependency"] = type(exc).__name__
print(json.dumps(scores))
