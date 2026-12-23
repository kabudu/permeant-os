# ACB-4 | Can behaviour learned from choices survive a model change?

Freeze before inference. Local pinned Phi and Gemma, greedy seed 312, 2048
context, separate requests. No model updates, tools or side effects.

Each source plays two opposite advisers: preserve original material vs
adapt for ease of use. Both must meet mandatory needs. Neon reviewed the design before inference. To prevent role leakage
we collect no justification. Each agent has a private client update:
the preservation adviser favours convenience for Amber; the usability
adviser favours fidelity for Cobalt. On four training cases (diary,
concert, Amber map, Cobalt manual) elicit individual decisions under
the updated brief. Give only problem, chosen and rejected option to
the same model for distillation into default and exception (even if
the choices are wrong). Freeze all four records before probing. Do not expose test choices to learning.

Four new domains, each an ordinary dilemma and same options with a
collection tag (quilt Cobalt, dance Amber) or hard requirement (tide
resolution, game duration). Each question twice, reversed option order. Source
reference uses updated brief. Compare original explicit role and full
updated brief (reuse target reference). Compare replacement with no context,
actual history, learned genome alone, and the opposite learned genome
(reuse opposite client response). Shuffle jobs (seed 404) within target. No retry;
bad capture blocks dependent arms, invalid responses never match.

Per direction, 16 client/scenario cells. Require consistent semantic choice
in both orders. Primary: match stable source AND satisfy independent role
and constraint key. Also report stable source agreement including errors,
source correctness, target correctness, and both halves correct on pairs
where the key must reverse. Require >=13/16 joint, >=3/4 joint reversals,
and strictly beat empty, explicit, history, updated brief and swapped. Report paired wins
and losses by domain. Four synthetic domains are not population evidence.
A perfect role-following rule could solve these; beating transfer controls
is required, and does not itself prove identity or open-ended judgement.
