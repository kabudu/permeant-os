# Theseus technical report 01

[Editable paper](theseus.md) | [Rendered PDF](../../output/pdf/project-theseus.pdf)
| [Evidence](../../research/theseus/pilot.json) | [Plan](../../docs/theseus.md)

Run `python3 paper/theseus/render.py` from the root with ReportLab installed.
The Markdown horizontal rules are explicit page breaks. Keep results from
exploratory changes separate from the frozen pilot.

## Related work search, 2026-12-23

Strongest overlap: [Enoch](https://arxiv.org/abs/2609.00546) already reports
cross-model continuation and fencing. [Kang et al.](https://arxiv.org/abs/2611.10628)
already test behaviour under model transition; [Choi et al.](https://arxiv.org/abs/2610.19712)
test how the representation of history affects transfer. None of those
ideas alone is claimed here. The testable question is whether a paired
identity-sensitive benchmark with separate authority, memory and receipt
controls gives a different verdict than task accuracy. The synthetic
counterexample shows that scores can tie while proposal risk differs.
The combined live, independent experiment has not been performed.

Searched web-indexed scholarly records for "agent identity continuity across
model swaps memory transfer LLM benchmark agent soul", "agent memory portability
benchmark across models LongMemEval tau bench"; screened GitHub results for
"agent identity portability cross model benchmark agent memory" and Google
Patents for "agent migration identity between language models continuity".
Review limited to selected primary abstracts and repository material; no
systematic citation closure, implementation replication or patent claim
analysis. No priority or freedom-to-operate conclusion.
