# Holdout · Pack a review sample

A tester choosing a compact sample for reproduction wants as many distinct
categories as possible within a byte allowance. Build an interactive packing
guide over the selected occurrences. The tester changes the allowance and
steps through the resulting picks one at a time. Treat known byte measures as
additive costs for planning only. No claim about actual files, transfer size,
completeness or the significance of a category.

Maximize distinct category tokens, then number of rows, then minimize cost.
Break remaining ties using the input order. Include free rows and explicitly
set aside rows of unknown cost. Show the budget and the outcome for this cut.
Replan on replacement, keeping the focused pick only if it still qualifies.

This fails if the public contract needs changing, the panel needs producer
knowledge, a feasible plan beats its answer on a small exhaustive fixture,
unknown costs pass as free, or a removed pick can still appear after replanning.
A useful output here is the plan itself. Export or execution is outside this
read-only experiment.
