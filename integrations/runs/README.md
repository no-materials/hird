# Compare attempts at the same work

A run covers one attempt, such as a scheduled report or a proposed patch.
Its original audit log links execution, model calls and prices. A separate
review can later identify the artifact that someone actually checked.

## Try it offline

From the repository root with Bash, OTP 28 and `hird` on PATH, record two
simulated attempts. The example uses a local handler and illustrative rates.
It needs no credentials.

```sh
dir=$(mktemp -d)
HIRD_OPENAI_PRICES=integrations/openai/prices.example.json \
  demo/run-integration.sh runs --audit-file "$dir/original.jsonl"

HIRD_RUN_LOG="$dir/original.jsonl" \
  demo/run-integration.sh assess --audit-file "$dir/assessment.jsonl"
```

The comparison prints one JSON object per attempt. The first call was
refused but reported usage. The retry made two calls with cached input.

| Attempt | Execution | Calculated USD | Review |
| --- | --- | ---: | --- |
| First | Failed | 0.040 | Unknown |
| Retry | Succeeded | 0.068 | Unknown |

To add a review, put one JSON object per line in a separate file. Replace
the example ID with the retry's `run.id`. In real data, use an immutable
artifact reference such as the full commit SHA.

```json
{"id":"REPLACE_ME","artifact":"patch-b","reviewer_seconds":180,"outcome":{"verdict":"accepted","evidence":"review/2"}}
```

```sh
HIRD_RUN_LOG="$dir/original.jsonl" HIRD_REVIEWS="$dir/reviews.jsonl" \
  demo/run-integration.sh assess --audit-file "$dir/reviewed.jsonl"
```

Reviewer seconds and outcome are independently optional. A verdict
requires an evidence reference. The reader checks the ID and artifact
match, rejects conflicting or duplicate reviews and leaves missing facts
as `null`. The reviewer supplies the independent verification. Execution
success alone says nothing about the usefulness of a result.

## Record a run

Copy `runs.{hird,erl}` alongside your program. For OpenAI pricing, also
copy `openai.{hird,erl}` and `pricing.{hird,erl}` from the OpenAI directory.
See the [example](../../demo/runs/main.hird) for a complete caller.

```hird
let id = Runs.start("diagnostics", None) in
let _ = Pricing.snapshot() in
let result = work() in
Runs.finish(id, result.succeeded, result.artifact)
```

Give a retry the same work reference and `Some(previous_id)`. Start a
fresh run for each scheduled round. Keep the markers, price snapshot
and calls in one process. The [reader](../../demo/assess/main.hird)
groups the current BEAM audit format by the process suffix after `@`.
Calls appear in order within each attempt, including repeated identical
calls. Only OpenAI `Generate` calls contribute to the cost.

A new start on the same stream or the end of the file leaves an unfinished
run with `execution: null`. A crash can lose the last call or buffered
records. A truncated JSON line, mismatched end, unscoped generation or
duplicate run ID fails the comparison. Use complete local recordings
small enough to read into memory.

## Calculate cost automatically

Set `HIRD_OPENAI_PRICES` to an operator-maintained JSON file in the
[example format](../openai/prices.example.json). Use one entry per exact
request model and prices applicable to that account. Record the source
and version. The snapshot captures the sheet once per attempt, before
the first generation. Changing the file affects future snapshots only.

All four rates are integer millionths of USD per million tokens.
For USD 2 per million, enter 2000000. Set the cache write rate equal
to ordinary input when both have the same price. Cached reads and writes
are included in input, and reasoning tokens in output. The calculation
charges each token once, retaining all twelve USD decimal places without
rounding. Output amounts are decimal strings.

Missing or invalid pricing, duplicate model entries, unknown usage, an
unmatched model or a missing required cache breakdown leaves the total
unknown. `known_usd` sums priced calls. `calculated_usd` is available only
for a completed attempt with all calls priced. A completed attempt with
no model calls has zero model cost. Keep invoices and adjustments separate.

## Replay and privacy

```sh
demo/run-integration.sh runs --replay "$dir/original.jsonl" \
  --audit-file "$dir/replay.jsonl"
```

Replay serves the original IDs, rates and results. It makes no new
provider calls. Use only original live recordings for spending. The
wire format cannot distinguish a replay or fixture from a live log.
Keep them separate and use fresh audit paths because the sink appends.

Use public or sanitized data and a private directory. The assessment
omits prompts and generated answers, but the original contains both.
Protect review references and pricing too. See [audit evidence](../../docs/audit-evidence.md).
