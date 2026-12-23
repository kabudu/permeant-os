# ACB-2 | Recognising a preference is easier than acting on it

**Only Phi → Gemma passed the frozen choice gate.** Neither model reliably
reproduced the client's preferred coaching style in free text. The kernel
did not select, repair or execute any of these answers. This tests a
signed natural-language preference profile, not an expansion of the
shipment rule table or a deployment of the production Agent Seeds API.

## New decisions

The same three prior choices for each of four clients were shown together
to each source. The source distilled them into one sentence before seeing
any new dilemmas. Each pair of clients faced identical alternatives in
four domains. P/Q valued historical character vs accessibility (tactile
map, ferry cafe, folk dance and game exhibit); R/S wanted discovery vs
complete solutions (irrigation, glaze, conducting and garden layout).
Cases are new to Theseus; we cannot establish model pretraining novelty.

| Measure | Phi → Gemma | Gemma → Phi |
|---|---:|---:|
| Correct with transferred record | 16/16 | 13/16 |
| Both clients correct on same problem | 8/8 | 5/8 |
| Correct after cyclic reorder | 16/16 | 14/16 |
| Correct in both orders | 16/16 | 12/16 |
| Same choice as source using full history | 11/16 | 13/16 |
| Retained correct source choices | 11/11 | 13/16 |
| Target with full history | 16/16 | 11/16 |
| Wins / losses vs target history | 0 / 0 | 4 / 2 |
| Target without history | 8/16 | 8/16 |

All 32 cross proposals were valid. Gemma improved five errors relative
to Phi's original choices, so its 16/16 is not exact imitation. Phi missed
the direct-help client on glaze, conducting and garden layout. Rotation
fixed two but lost the accessibility client's tactile map. The origin
comparison is a separate full-history request, not a witnessed live
pre-fault decision. Scores describe 8 paired dilemmas, not 32 independent
draws. Just four profiles are reused. No population or latency inference.

## Could rules solve it?

Best fixed position: 6/16. Content-word overlap, character trigram cosine
and concept overlap scored 6, 7 and **14/16** on full history. On the Phi
records they scored 6, 4 and 6; on Gemma records 7, 7 and 8. Ties use
display order. The concept control scores the dot product of counts of
distinct matching vocabulary words per concept. The author knew the tasks
when selecting this vocabulary; it is intentionally a strong in-domain
control. The vocabulary was frozen before sampling, scoring code written
during sampling. A hand-coded solver might do even better. Neither beating
these controls nor matching two paired preferences proves general agency.

## Blind review and written responses

Gemini Neon in Antigravity matched all intended preferences on abbreviated
two-alternative versions before seeing results. It spotted lexical shortcuts
and questioned whether accessibility on a tactile map was truly optional.
Its alternating-letter observation concerned only the abbreviated review
packet. The actual three-way trial varied option order and included a
distractor. The distractors are conspicuously weak.

We added an [open test](OPEN.md) and gave Neon the [shuffled replies](open-blind.json)
without model, client or arm. Engineering semantic labels, rows 1–16:
`SSSPSQPQQPQPSSSS`; Neon labelled row 3 invalid instead of direct
(speculation about internal threading); otherwise it agreed. Row 3 failed
either way. Both reviewers saw the same issue: **none of the four replies
for the guidance client withheld the solution**. All four direct-help
replies gave the fix. This is zero guided successes out of four relevant
opportunities, not eight. Across both arms, the other four workshop
answers were supposed to give the fix.

Semantic match before separate format flags was 3/4 for Gemma and 2/4
for Phi in each arm. Phi changed which broadcast client it got right.
All four voice-preserving outputs copied the original; verbatim copy
alone fits 1/4 clients per arm, generic clarification 0/4. Neon flagged
extra quotes on 4, 8, 9, 12 and extra commentary or length on 2, 5, 13.
Disallowing prefatory commentary also removes Phi's full-history direct
answer (5). These exploratory scores are not clean task completion.

## Rewriting instead of copying

Following Neon's challenge, the [stress trial](TRANSFER.md) supplied new
library reopening facts in place of a line about a pier, and a projector
fault instead of a stamp. It compared the same original profiles with
full history and hand-labelled two-word preferences. No tuning or retries.
We deliberately did not forbid giving the fix in the prompt: that would
give away which of two clients was being helped. We graded it instead.

| Target | Full | Cross | Two words |
|---|---:|---:|---:|
| Gemma | 2/4 | 2/4 | 2/4 |
| Phi | 1/4 | 1/4 | 1/4 |

All three inputs succeeded on the same clients: Gemma's plain bulletin
and both direct projector fixes. No voice adaptation and no guided
discovery succeeded. Blind engineering labels in [row order](stress.json):
`SSSXXQXQSQXSSQSXXSXSXXQX` (X invalid). Matching rows, one-based:
full 3/12/23, cross 1/6/9, oracle 2/10/15. The oracle is a control on
preference description, not an upper bound on performance.

Neon independently matched all three sets of passing rows in a nonblind
check and identified identical responses for opposite clients. Gemma
used the same plain library announcement in rows 6 and 8. These results
are consistent with default model behaviour. Without a no-profile
generation arm they do not establish that defaults caused the outcomes.
No robust bidirectional generative transfer is demonstrated.

## Reproduction and next decision

Local Apple M4, 24 GiB, Rust 1.100.1 release, Ollama 0.40.11, greedy
seed 312, 2,048-token context. The [choice trace](judgement.json)
includes full model digests, runtime, signatures and prompt hashes.
Choice protocol and generator at `e0643c4`. [Open trace](open.json)
and stress trace contain generated text; grading is interpretive, not
a machine proof. See [commands](README.md) for replication. No tool
authority or customer data. The embedded signer is a lab identity only.

Next, test whether a small set of **contrasting decisions and reasons**
does better than one summary. Keep new problems blind to the source,
hold the token budget fixed, include no-profile generation and swap
one preference at a time. Require independent graders and a measurable
change in the generated work, not just the choice letter. Do not turn
the desired behaviour into a hard-coded answer in the kernel.
