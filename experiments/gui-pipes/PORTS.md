# Local occurrence ports · challenge 2

[CONTRACT.md](CONTRACT.md) defines the unchanged replacement value and native consumer lifecycle. Use [pipe.lua](pipe.lua) for validation and scoped identity. Work only with synthetic ordinary data. This test uses trusted local code and separate native processes. There is no protection from a module with filesystem access.

## Source module

Return a table with one pure function `sample(seq,start_ms)`. The host calls it once at startup with seq=1, then once per second with increasing integer seq. start_ms is constant Unix UTC milliseconds for the run. Return exactly `{issuer="example",dataset="things",rows={...}}`. Rows obey the existing contract, already sorted and bounded to the latest 32. Issuer and dataset must remain constant. Overlapping rows keep their IDs. Never reuse an ID for a different occurrence. The host supplies epoch, stream, revision, partial coverage, window and ancestry. A thrown error or invalid value withdraws publication until a valid sample. No timers, external files or dependencies. Test a run of at least 100 samples.

## Consumer module

The existing panel interface works unchanged. No knowledge of the provider or upstream panels is available. The input can disappear, shrink, reorder by replacement or have no measured rows. Do not infer units or category meaning. A panel can end the pipeline or additionally support the following hook.

## Optional output

`C.select(state,cut) -> keys` is pure. Return a dense array of distinct strings from `pipe.key(cut,row)` for this exact input. An empty array is valid. Only the keys choose membership. The host restores the input order, values, identity and coverage. Invented, duplicate, sparse or out-of-scope keys and selector exceptions yield unavailable output. Output is separate from the incoming cut. The host computes after receive and update, deduplicates unchanged membership on the same input, and assigns its own stream, revision and path. A new input always replaces even if the IDs are identical. No sorting, custom row fields or export code in a panel. The panel's users can pause future output. Copies cannot be recalled.

## Independent testing

From experiments/gui-pipes run `python3 -B run.py --input source --producer PATH --consumer PATH --shot-dir DIR`. Use `fixture.lua` as the neutral source when developing a consumer. Omit --consumer for the reference inspector when developing a source. The shot is Destination.png. Insert up to sixteen `--via PATH` intermediate modules implementing select. Each gets a ViaN.png. The 384-byte ancestry limit still applies. Omit --shot-dir for live use. Plain Lua tests may require pipe from this directory. Never depend on a specific path, emitted fields beyond the contract, or another builder's choices.

## Trial rule

Freeze this interface, implementation and fixtures before either builder starts. Each builder records its own goal and falsifier first, without seeing the other task. Require zero upstream edits between freeze and integration. Test independent source → independent consumer directly, through selection and through the existing intermediate. Compare exact ordered rows, coverage, identities and replacement behavior. Check user changes to membership, empty and lost input. If the new consumer implements select, also feed its result to the reference inspector. Failure to combine meaningfully is evidence against the proposal even if all values validate.

## Interruption behavior clarified after review

Pause stops publishing this panel's output. It leaves live input running. Resume sends the current selection to the configured readers. Existing copies stay with recipients. A saved root stays fixed while the chain is open. Output revisions carry no cursor, filter settings or explanation of an empty result.

An observed outage, pause/resume, or recalled input starts a new downstream stream, even when the next IDs match. Readers reset local interaction state on reopening (including Hold and budget). A removed row on a continuing stream is a different event. Panels choose how to handle that case. Unobserved failures that never interrupt publication cannot be inferred. The launcher checks ancestry space before chaining saved inputs and conservatively reserves 20 digits for subsequent revisions.
