# ACB-7 | Decisions-only recognition

Pre-test protocol. Eight synthetic advisers cross three priorities:
cost vs speed; fidelity vs accessibility; local discretion vs uniformity.
Every adviser appears on both pinned models. One enrolment and two
held-out domains, each with differently worded briefs and nine binary
decisions: three single-axis items, then two per pair of axes. Each
adviser faces one aligned and one conflicting item per pair. No ranking
of priorities supplied. Adviser IDs never appear in prompts. These are
configured behaviours, not persistent instances or proof of identity.

Neon reviewed before testing: prompted compliance could masquerade as
identification. Compare with a three-bit decoder (one simple choice per
axis) and separately match using only the six paired items. Freeze all
mappings before inference. Canonical 0 means low cost, fidelity or local
discretion respectively on simple items. For each axis pair XY, 0 favours
X0 and Y0 on its first item and X0 and Y1 on its second; 1 the complement.
This alignment is curator knowledge, not inferred from the outputs.

Local greedy Ollama, seed 312, 2048 context, one fresh nine-decision
batch per presentation. Fixed task and option permutations shared by
all profiles within a panel. Reverse every option and repeat. Shuffle
jobs within model (seed 707); 96 calls. No retries or exclusions.
Malformed or unfinished batch = nine missing answers. Count semantic
agreement across orders, within-agent agreement across domains, and
comparison with all seven other agents. Report paired versus unrelated
agreement and one-trait neighbours. Missing answers cannot agree.

Classify each held-out batch independently by minimum Hamming distance
to observed enrolments. Matcher receives only aligned decisions. Strict:
an unstable coordinate in either signature costs a mismatch; require
both query and unique winner fully stable. Ties and abstentions miss.
Report single-presentation diagnostics separately, never as a rescue.
All 16 held-out panels per direction count. Compare enrolment and
probe on same model and across models. Exact null: permute eight
enrolment labels jointly for both probes (40320 assignments), include
ties in the upper tail. For evidence beyond prompt compliance require
>=12/16 strict IDs and a positive same-minus-other agreement gap,
strictly beat the three-bit decoder and p<=.025 in BOTH cross directions.
Report same-model results descriptively. No population, migration,
authentication or write-authority claim.
