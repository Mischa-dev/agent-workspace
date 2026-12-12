---
name: request-receipts
description: Use when changing how a retried call is answered in Agent Workspace's server, such as apps/server/src/idempotency.rs, crates/kernel/src/receipts.rs, the request-id steps in apps/server/src/ops/dispatch.rs, an operation's IDEMPOTENCY or OWN_TRANSACTION, or a command that commits and then does more work.
---

# Check a change to request ids against every order of steps

A call that carries a request id (`clientRequestId`) makes one promise:
however it is retried, its write is made once. A break means a second page,
a second message or a second charge, and it only shows when a server stops
or an answer is lost at the wrong moment, which tests rarely reach.

`crates/kernel/src/receipts/model.rs` checks that promise in every order
of steps: three calls with the same id, a server that may stop between any
two steps, and time passing. It is not a test of cases someone thought of.

## Run it

```bash
cargo test -p agent-workspace-kernel receipts::
```

A few seconds: the kernel crate builds without the server. No database. CI runs it with the
other Rust tests.

## What it covers

| In the model | In the code |
| --- | --- |
| The decision when a call arrives | `receipts::standing` in the kernel crate, the real function, called by `idempotency::reserve` and `finished` (and proved for every row in `crates/kernel/src/proofs.rs`) |
| "reserves the id and commits" | `idempotency::reserve_apart`, then the commit, in `ops/dispatch.rs::dispatch` (`apart`) |
| "reserves, writes and keeps its answer in one transaction" | `idempotency::reserve` on `call.tx()`, `O::run`, `idempotency::complete`, one commit |
| "the command commits its write" | `O::run` of an `OWN_TRANSACTION` operation (every `tool_op!`) |
| "refuses" / "fails" | `OpError::is_refusal` on the command's error: a refusal turns the request down, anything else (`Unavailable`) is a failure |
| "gives its reservation back" | `idempotency::release` in `dispatch`'s `Err(error)` arm, after a refusal |
| "keeps "outcome unknown" under the id" | `idempotency::complete` with `OpError::request_outcome_unknown`, in the same arm, after a failure |
| "keeps its answer under the id" | `idempotency::complete` |
| "time passes" | `stalled` and `lapsed` in `row_for_key!`: 30 minutes (`STALLED_AFTER`) and the 24 hours a row is kept |
| An arrival is one step | The advisory lock `reserve` takes first |
| "arrives and can't find what it acts on" | `admit` answering `not_found` in `ops/dispatch.rs::pipeline`, before any request-id step: an earlier call with the same id removed the thing (an operation with `REMOVES_TARGET`) |
| "is answered with the kept answer", after that | `answered_before`: one read with `idempotency::finished_at`, under the caller, the operation, the thing's id, the request id and the input, then admission (`admit_there`) to the place kept with the id (`reserve_at`) |

Last confirmed against the code at commit `5c2ab68`, with the change on top
of it that answers a call whose thing is gone from its kept answer. When
any file above
has changed since then, read the change against this table before trusting
a pass, then move the commit here forward.

## What it found

- **Holds:** an id kept with the write is written once, and no caller sees
  it unanswered. An id kept apart is written once within its day, whether
  its command fails before its commit or after it. A caller told done, or
  replayed, has its write. A call whose command refused can run again. The
  retry of a call whose command failed is told at once that the outcome
  isn't known. A call that arrives after a delete with the same id has
  finished is given that delete's answer, never "not found".
- **The past bugs it replays:** before #358 an unanswered reservation lapsed
  after ten minutes (`reserve_briefly`), and the model finds the double
  write in seven steps (`the_ten_minute_lapse_ran_a_lost_call_twice`). The
  dispatcher gave a reservation back on any error, so a command that
  committed and then failed was run again by its retry; the model found
  this one itself (`giving_back_a_failed_calls_id_ran_it_twice`).
  `mcp/memory_tools.rs::page_write` was one such command: it commits, then
  reads the page back, and a failed read-back becomes the call's error.
  The dispatcher looked for the thing before it looked for a kept answer,
  so the retry of a delete that had worked was told "not found"
  (`a_retried_delete_was_told_not_found`).
- **By contract, not checked:** a command refuses before it writes. One
  that commits and then refuses has its id freed and is run again by a
  retry (`a_command_that_refuses_after_its_commit_is_run_again`). Past the
  day an id is kept, a lost call can run again.

## Reading a failure

A failing test prints the shortest order of steps that breaks the promise,
in plain words, then the state it ends in:

```
  1. call 1 arrives
  2. call 1 reserves the id and commits
  3. call 1's command commits its write
  4. call 2 arrives
  5. time passes: TenMinutes
  6. call 2 reserves the id and commits
  7. call 2's command commits its write
  ends in World { row: …, writes: 2, calls: […] }
```

`writes: 2` is the harm: the same request made its change twice.

- If your change is to `standing`, `reserve`, `complete` or `release`, the
  path is a real bug in it. Fix the code, not the model.
- If your change is to the dispatcher's steps (a new transaction, a
  different order, a new place a call can end), the model no longer
  describes the code. Change the matching step in `model.rs`, run it, and
  update the table above.
- Never make a failing property pass by narrowing it or by removing a step
  the code still takes.

## What it does not cover

- A different request sent under a used id (`Mismatch`).
- What a replayed answer contains, and whether a replay checks the caller's
  access again. It does: `admit` runs first while the thing can be found.
  Once it can't, only an operation that removes its target
  (`REMOVES_TARGET`) is answered, since only there does a finished answer
  mean the thing is gone and not hidden, and the retry is first admitted to
  the workspace and space kept with the id (module, permission, the
  credential's limits, as they are now). `tests/integration/ops_edges.rs::a_retried_delete_is_answered_as_its_first_call_was`
  holds that nobody else, no other thing, no other id, no caller who lost
  the role and no other kind of call gets the answer.
- Commands that keep their own request id (`Idempotency::Command`): each
  reserves in its own transaction with its write, which is the "with the
  write" shape, but nothing here checks that each one does.
- The SQL itself. The model trusts that `stalled` and `lapsed` mean what
  the table says; `tests/integration/ops_edges.rs` and the operations'
  own tests run the real statements.
