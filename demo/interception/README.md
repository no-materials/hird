# Tool handlers in action

Each `.hird` file is a standalone program. Run one from the repository root.
The model is an offline Erlang stand-in, so no credentials are needed.

- [meter.hird](meter.hird) runs two agents. Each makes two model calls.
  The same wrapper tallies 4 tokens over the mock and 10 over the
  [Erlang model](model.erl). Each agent reads its total through `Usage`.
- [budget.hird](budget.hird) allows two lookups. The third produces
  an `err` record for `Denied(3)`.
- [rate_limit.hird](rate_limit.hird) allows one deployment per minute.
  The second attempt raises `TooSoon` with the gap in milliseconds.
  A concurrent caller that loses the atomic claim raises `SlotTaken`.
- [faults.hird](faults.hird) raises `Fault` with the call number on calls
  2, 4 and 6. Each replacement worker starts again at page 1.

```sh
hird run demo/interception/meter.hird
hird run demo/interception/budget.hird
hird run demo/interception/rate_limit.hird
```

The meter exits successfully. The other three examples deliberately exit
nonzero. An uncaught domain error ends the calling process, and the fault
example runs until the supervisor exhausts its restart budget.

## Replay the failures

Use a fresh log path for each recording. The audit sink appends to files.

```sh
hird run demo/interception/faults.hird --audit-file faults.jsonl
hird run demo/interception/faults.hird --replay faults.jsonl --audit-file replay.jsonl
```

The handler counts calls across restarts. The worker's first fetch succeeds
and its second raises a recorded error. The supervisor allows two restarts
in 60 seconds. The third failure ends the tree with
`reached_max_restart_intensity`.

Replay serves all six results from the log, including the three errors.
The same workers fail in the same order without running the handler.
Compare the two logs ignoring timestamps. The caller stays
`Worker.handle_msg/ReadPage@FetchSup/worker` across process replacements.
