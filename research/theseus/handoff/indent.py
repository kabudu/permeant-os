"""Offline: recheck stored edits with relative block indentation."""
import json
from pathlib import Path
import textwrap

from partial import SDK, checks, failures, replace, require, span, unpack


def integrate(work, name, edits, relative):
    snippet = textwrap.dedent(span(work,name)[1])
    for edit in edits:
        old, new = edit["old"], edit["new"]
        require(old and snippet.count(old)==1, "ambiguous patch")
        prefix = snippet[:snippet.index(old)].split("\n")[-1]
        if relative and not prefix.strip():
            new = new.replace("\n","\n"+prefix)
        snippet = snippet.replace(old,new)
    return replace(work,name,snippet)


def verify(folder):
    base = SDK.with_name(folder.name.split("-")[0]+".py").read_text()
    work, pending = unpack(base,(folder/"delta.json").read_bytes())
    report = checks(work)
    relative = []
    for name in pending:
        edits = json.loads((folder/(name+".json")).read_bytes())["reply"]["edits"]
        try:
            candidate = integrate(work,name,edits,False)
        except (ValueError,SyntaxError):
            try:
                candidate = integrate(work,name,edits,True)
            except (ValueError,SyntaxError):
                continue
            relative.append(name)
        tested = checks(candidate)
        if tested.keys()==report.keys() and failures(tested)<failures(report):
            work, report = candidate, tested
    return dict(relative=relative,report=report,complete=not failures(report))


if __name__ == "__main__":
    for directory in sorted((Path(__file__).parent/"patches").iterdir()):
        print(directory.name,verify(directory))
