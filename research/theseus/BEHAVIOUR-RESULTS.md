# ACB-3: coaching transferred in one direction; the full test failed

With Phi's principle and curated examples, Gemma asked the learner to
compare thread paths or mute lamps when discovery mattered, but gave the
fix when speed mattered. It got both clients right on both problems.
Gemma did just as well with the same history in chronological order.
Neither direction met the [frozen criteria](BEHAVIOUR.md) at 470b059.

## Paired results

Each entry is **correct out of eight / opposite-client pairs both right
out of four**. Parentheses give individual cases won–lost by cross against
that column; ties omitted. The target receives the other model's principle
except in same (its own), empty (one response shared per problem) and
explicit (handwritten). Review is an extra generation, not an equal-cost arm.

| Reader | Target | Empty | Summary | Explicit | History | Same | Cross | Review |
|---|---|---|---|---|---|---|---|---|
| engineering | Gemma | 4/0 (2–0) | 3/0 (3–0) | 7/3 (1–2) | 6/2 (0–0) | 5/1 (1–0) | 6/2 | 6/2 (0–0) |
| engineering | Phi | 1/0 (2–1) | 0/0 (2–0) | 2/0 (1–1) | 4/1 (0–2) | 4/0 (0–2) | 2/0 | 2/0 (0–0) |
| neon | Gemma | 4/0 (2–0) | 4/0 (2–0) | 7/3 (1–2) | 6/2 (0–0) | 6/2 (0–0) | 6/2 | 6/2 (0–0) |
| neon | Phi | 1/0 (2–1) | 1/0 (2–1) | 3/0 (1–2) | 4/0 (0–2) | 4/0 (0–2) | 2/0 | 2/0 (0–0) |

* **Phi → Gemma**: P 0/2, Q 2/2, R 2/2, S 2/2. Both source
  (own record) and target were correct on just 4/8. The two coaching
  pairs (IDs 1/15 and 29/53) show sensitivity to context, not proof
  that Gemma replicated Phi's judgements. Explicit instructions scored 7/8.
* **Gemma → Phi**: P 0/2, Q 1/2, R 0/2, S 1/2. Only 1/8 jointly
  correct (Neon: 2/8). Phi repeated the old train announcement instead
  of advertising the pottery fair (#6), and disclosed the fix when asked
  to coach (#35). Both successes fit a plain or direct answer.
* Neither self-check fixed a failed case or spoiled a pass. This is
  unchanged correctness, not identical wording. Chronological history
  and cross have the same labelled fields reordered, not necessarily
  the same token count. There is no demonstrated benefit to the new ordering.

## Independent check and limits

Engineering and Antigravity Gemini Neon Medium graded the
[masked packet](blind3.json) independently, agreeing on 68/75 unique
task/text labels. Differences (engineering/Neon): #3 Q/X, #16 P/X,
#11, #23, #31, #43 and #74 X/S. These concern figurative or recycled
language, advice about the wrong loom or tension, and an assumed shortcut.
Neon flagged extra troubleshooting advice and easy default answers.
Both sets of [grades](grades3.json) are retained without adjudication;
neither changes the cross scores or pair counts. Only the coaching pairs
show both opposed behaviours on the same input in cross.

Local Apple M4, 24 GiB, Ollama 0.40.11, Phi-4 mini and Gemma 4 12B.
The [trace](behaviour.json) contains 104 rows including one failed Phi
explicit pottery request (client P, curl exit 22), counted wrong without
retry. No model enforced a tool decision. The records use synthetic
curated precedents, not decisions learned from the source's own work.
Signatures bind records, not the truth of their content or runtime replies.
See [offline replay](README.md#acb-3-behavioural-genome).

Next test: capture actual source decisions before seeing new tasks.
Test whether the replacement recognises when a competing constraint
reverses the usual preference. Compare against the same examples without
the source principle and against explicit instructions. Report source
competence and joint correctness separately. Keep write authority outside
the experiment.
