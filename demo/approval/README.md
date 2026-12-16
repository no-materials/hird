# Approval before deployment

Run the example from the repository root with Erlang on the path.
The [backend](release.erl) runs locally and needs no credentials.

```sh
hird run demo/approval --audit-file /tmp/approval.jsonl
hird run demo/approval --replay /tmp/approval.jsonl
```

Both environments call the same `run("api")` in [approval.hird](approval.hird).
The agent calls `Deploy` and knows nothing about review. The approver
stands in for a human by allowing only the `api` service. Change that
decision in `Approver` to plug in a different policy.

- Staging installs the Erlang deployment function directly. The
  approver gets `None` from `NextApproval` and has nothing to do.
- Production captures a single `gate()` in three handlers. The `Deploy`
  wrapper calls `gate_ask` with the service name and waits. The approver
  calls `NextApproval` to take the oldest pending request, then `Approve`
  with its ticket and a Boolean verdict. `Approve` returns whether the
  ticket was outstanding. A successful answer can still deny deployment.
- Only an affirmative verdict lets the wrapper call `next`. The function
  stays in the waiting handler. Only the service name, ticket and verdict
  cross the gate.

## Denial and replay

To see a refusal, change the last call in `main` to
`production(gate(), "db")`. The wrapper raises `Denied("db")` before
the backend runs. The audit stream records the declared `DeployError`
under `result.err`. The uncaught error ends the agent with the OTP exit
reason `{bad_return_value, {hird_exn, {denied, <<"db">>}}}`.

The gate operations wait without a timeout. The example uses a
synchronous reviewer and the ordinary actor request timeout. A workflow
with a human reviewer needs to allow enough time for that response.

The approver learns of requests through a tool. A message sent from
inside the deployment handler would disappear on replay because replay
skips handlers. Both actors consume their own recorded calls, so their
lines can interleave differently. The driver waits for both actors
before leaving the install.

Run the integration test to check approvals and denial together.
It observes the agent exit on both runs and counts calls to the gate
and backend to verify that replay skips them.

```sh
HIRD_REQUIRE_BEAM=1 cargo test -p hird-cli --test demo approval_replays
```
