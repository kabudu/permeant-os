"""Compact a pinned Python workspace and its issue/test events into a delta."""
import ast
import textwrap

from drill import encode, require, sha


def span(code, name):
    lines = code.splitlines(keepends=True)
    node, = [f for f in ast.walk(ast.parse(code))
             if isinstance(f, ast.FunctionDef) and f.name == name]
    return ("".join(lines[:node.lineno-1]), "".join(lines[node.lineno-1:node.end_lineno]),
            "".join(lines[node.end_lineno:]), node.col_offset)


def replace(code, name, edit):
    before, _, after, indent = span(code, name)
    body = textwrap.dedent(edit.strip("\n"))
    fn, = ast.parse(body).body
    require(isinstance(fn, ast.FunctionDef) and fn.name == name and not fn.decorator_list,
            "unexpected edit")
    return before + textwrap.indent(body, " " * indent).rstrip() + "\n" + after


def failures(report):
    return {name for name, result in report.values() if result != "pass"}


def extract(base, current, issue, initial, report):
    require(initial.keys() == report.keys() and all(
        initial[k][0] == report[k][0] for k in initial), "changed checks")
    pending = failures(report)
    done = failures(initial) - pending
    require(done and pending and pending < failures(initial), "no valid partial progress")
    require(not any(initial[k][1] == "pass" and report[k][1] != "pass"
                    for k in initial), "regression")
    delta = {name: textwrap.dedent(span(current, name)[1]).rstrip() for name in sorted(done)}
    # Reject any changes outside the validated edits.
    state = {"base": sha(base.encode()), "edits": delta,
             "open": {key: issue[key] for key in sorted(pending)}}
    require(restore(base, state) == current, "untracked edit")
    return encode(state)


def restore(base, state):
    require(sha(base.encode()) == state["base"], "wrong checkout")
    for name, edit in state["edits"].items():
        base = replace(base, name, edit)
    return base
