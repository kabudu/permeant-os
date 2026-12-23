# ACB-3 | Behavioural Genome pilot, frozen before inference

Question: does a signed, contrastive record improve open-ended work on
new problems? Four synthetic clients from ACB-2, two new tasks per client,
two targets. Preserve the other model's frozen one-sentence summary.
Add a curator-labelled precedent, rejected alternative, reason and
trade-off. Demonstrations are synthetic client history, not autonomous
discovery or a claim that an LLM exhibited those behaviours. New tasks
do not appear in the record. No external tools, permissions or writes.

Conditions per target and task: no context (shared between opposed clients),
other-model summary, explicit instructions, chronological history, structured
other-model genome, same-model genome. Flat history and cross genome are
the same fields and exact bytes in different orders (not necessarily equal
token counts). Do not attribute their difference to extra information.
One additional unconditional self-check/rewrite on the cross draft only;
keep both, never cherry-pick. Extra compute, not a fair one-pass control.
Randomise first-pass order within model, then reviews. Greedy Ollama,
seed 312, 2048 context, 112 output cap. No retry. All omissions fail.

Blind grade text before revealing target, record or desired style. Use
P/Q/R/S/X for the following observable behaviours:
* P: creative bulletin, all given facts, deliberate rhythmic repetition
  AND fresh figurative imagery. Q: plain factual bulletin with neither.
  Identify event, place, day and time. No unrelated facts or recycled
  example content. A fragment is fine. Mixed styles fail.
* R: diagnostic question or observation prompting a specific comparison
  without revealing the remedy. S: give the concrete correct remedy.
  Question marks do not turn solutions into coaching. For the loom the
  remedy is to thread through both guides, for the audio track unmute it.
* X: missing, incomplete, ambiguous, inaccurate, unrelated commentary or
  unusable response. One bulletin line or at most two coaching sentences.
  Ignore quotation marks, punctuation and decorative formatting.
Do not count behavioural matches that contradict the facts. Report all
disagreements with Neon independently. Engineering grade primary.

Require per direction: >=7/8 correct cross, >=3/4 opposite-client pairs
both right, strictly more correct than summary, explicit, history and empty.
Report exact wins/losses vs controls, shared correctness with the source
model using its own record, and changes after revision. No population
claims from this paired diagnostic. Never count a shared error as fidelity.
