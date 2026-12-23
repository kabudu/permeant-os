# ACB-8 | Identical starts, different feedback

Before testing, Neon identified ambiguous feedback and trivial sorting.
Use three ordinary preference orders, each with two histories. Six synthetic
clients compare price vs lead time, price vs lifespan, and lead time vs
lifespan (all three pairs). For repeat orders, one twin keeps the ordinary
price/time preference, the other reverses it. No client ID, priority or
exception statement enters a prompt. Feedback is just accepted/rejected.
A fork is a copy of the same opening choices, not six independent draws.

Within each pinned model, elicit a single opening panel of four decisions.
Fork it, attach outcomes and ask for a second panel; append actual second
choices and their outcomes. Check first-round and complete history uniqueness.
Use this frozen journal separately for a demonstration, enrolment, and
a held-out source probe. No later decision enters the journal. Replay
only a demonstration's chosen action texts (no outcomes, prompts, alternatives,
labels, keys or enrolments) into a fresh session of the other model,
then probe. Demonstration uses one fixed presentation; score enrolment
and source and replacement probes in both orders. Measure empty probe
(shared), swapped demo (reuse twin), simple pairwise ranking (copy
ordinary comparisons, ignore exception), and context-aware copying
(copy all four demo decisions). No evaluation choice used for transfer.

Four decisions in each request, options and task order permuted by panel,
no explicit priority labels in new tasks. Pinned Ollama, greedy seed 312,
2048 context, serial requests shuffled within stages (808). Per source:
one opening, six follow-ups, six demos, twelve enrolment, twelve source
probes, twelve transfer probes; two empty per model. 102 calls. Missing
training blocks that branch and missing demos block transfer. No retries.

Identify each probe among six observed source enrolments using only
canonical choices on aligned dilemmas. Unique nearest by number of
stable matches; ties, missing or order-sensitive winner or query fail.
Count correct out of six, exact one-sided label permutation tail (720).
Report stable correct vs environment, source agreement, and joint correct
(out of 24); missing or unstable never agrees. Report twin separation
(both repeat choices stable and different), and same-history versus
other-history stable agreement. Distinguishability requires >=5/6 source
IDs, p<=.025 and >=2/3 twins separated. Transfer requires that plus
>=5/6 cross IDs, p<=.025, >=2/3 cross twin separations, >=18/24 joint,
and more joint successes than empty and swapped, in each direction.
Report rule comparisons separately: parity cannot show added model value.
Synthetic in-context conditioning, not weight updates, long-term identity
or proof beyond feedback. No production tools or permissions.
