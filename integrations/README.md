# Hirð integrations

Each integration pairs a reusable Hirð module with its Erlang handler.
GitHub and Beads bind their tools in `inspect`. OpenAI binds its generic
tool in `run`. Keep `main()` and application decisions in the caller, under
`demo/` for examples or `apps/` for application workflows.

## Use an integration

Hirð loads sibling modules from a single directory. Copy the matching
`.hird` and `.erl` files beside your application's sources and pass that
directory to `hird run`. Keep the filenames intact. For example, from this
checkout you can build a standalone copy of the Beads demo.

```sh
mkdir -p _build/beads-example
cp integrations/beads/beads.hird integrations/beads/beads.erl demo/beads/main.hird _build/beads-example/
hird build _build/beads-example
```

- [GitHub](github/github.hird) returns a pull request and checks for its
  exact head commit. Pass `Some({ repository: { owner: "owner", name: "repo" },
  number: 42 })` to `Github.inspect`, or pass `None` to use
  `HIRD_GITHUB_REPOSITORY` and `HIRD_PR_NUMBER`. Public reads need no token.
  Give an optional `HIRD_GITHUB_TOKEN` read access only to pull requests
  and checks.
- [Beads](beads/beads.hird) returns ready work and blocked issues with their
  active prerequisites. `Beads.inspect()` runs `bd ready --explain --json`
  with `--readonly --sandbox` in the caller's working directory. Use an
  existing Beads workspace with `bd` on `PATH`.

See the [GitHub](../demo/github/main.hird) and [Beads](../demo/beads/main.hird)
entry points for the imports and declared errors. Applications can import
both modules and call each by its qualified name.

## Structured output from OpenAI

Copy [openai.hird](openai/openai.hird) and [openai.erl](openai/openai.erl)
beside the caller. A live call requires `OPENAI_API_KEY`, API billing and a
model that supports [Structured Outputs](https://developers.openai.com/api/docs/guides/structured-outputs)
on the Responses API. Live requests can incur charges.

```hird
module Labels
use Openai
use Openai.{Generate, Generation}

type alias Label = { category: String, keywords: List<String> }

fn label(input: { model: String, prompt: String }) → Generation<Label> ! {Tool<Generate>} =
  Openai.generate({
    model: input.model, prompt: input.prompt,
    max_output_tokens: 512, schema: schema(Label)
  })

pub fn classify(model: String, prompt: String) → Generation<Label> =
  Openai.run(label, { model: model, prompt: prompt })
```

The caller fixes the result type at `generate`. `Openai.run` binds the
handler locally. The adapter sends a strict schema and checks the answer
again, including nested fields and signed 64-bit integers. For a list or
primitive result it adds and removes a single `value` field because the API
requires an object at the root.

Import `Generated` and `GenerationFailed` to match the result.

- `Generated(value, usage)` carries provider-reported input, output and total
  tokens. Cached reads and writes are included in input, reasoning in output.
  A missing cache-write count is `None`. Currency conversion and
  quota tracking belong to the caller.
- `GenerationFailed(reason, usage)` lets the caller keep existing evidence.
  Malformed output, refusal and incomplete responses retain valid usage as
  `Some(usage)`. Missing or inconsistent usage prevents success. `None`
  gives no consumption figure. A timeout can still incur charges.

Set `max_output_tokens` to at least 16. It includes reasoning. The handler
uses a 60-second timeout, disables redirects and automatic retries, and
requests `store: false`. Each caller retry is another invocation.

Audit records include the model, prompt, output limit, schema, typed result
and usage. Protect them as sensitive data. The handler keeps the key,
headers and raw error bodies out of the record. Offline replay uses the
recorded result without a key or network access. Its usage describes the
original call, so exclude replay runs from spending totals.

## Run evidence

[Record and compare attempts](runs/README.md) with typed run boundaries,
automatic cost calculation from a captured OpenAI price sheet and
independent artifact reviews. Both examples run offline.

## Run the examples

Use `demo/run-integration.sh <name>` in place of `hird run demo/<name>`.
The demo directories omit their integration modules, so running or checking
them alone leaves imports unresolved. The script assembles
the sources in a temporary directory and preserves the working directory
for Beads discovery and audit paths. For a manual check, run
`hird check _build/beads-example` after the copy step above.

Run these commands in Bash with `hird` and OTP 28 on `PATH`.

```sh
HIRD_GITHUB_REPOSITORY=owner/repo HIRD_PR_NUMBER=42 \
  demo/run-integration.sh github --audit-file pr.jsonl
demo/run-integration.sh github --replay pr.jsonl

demo/run-integration.sh beads --audit-file work.jsonl
demo/run-integration.sh beads --replay work.jsonl
```

Choose fresh audit filenames because the sink appends. Recordings include
repository and issue details. Replay needs neither credentials nor a live
service or tracker.
