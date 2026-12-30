# Hirð integrations

Each integration pairs a reusable Hirð module with its Erlang handler.
Its public `inspect` function binds the read-only tools locally. Keep
`main()` and decisions about how to use the results in the caller, under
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

## Run the examples

Use `demo/run-integration.sh <name>` in place of `hird run demo/<name>`.
Each demo directory contains only the entry point, so running or checking
it alone leaves the integration import unresolved. The script assembles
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
