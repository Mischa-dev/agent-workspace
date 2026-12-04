---
name: cluster-leases
description: Use when changing how a cluster lease is taken, renewed, given up or released in Agent Workspace's server (apps/server/src/cluster/mod.rs: try_acquire, beat, run_heartbeat, release; apps/server/src/cluster/leases.rs: the statements; apps/server/src/startup.rs: the startup lease; crates/kernel/src/cluster.rs: still_sure and the timings).
---

# Check a change to cluster leases against every order of steps

A cluster lease makes one promise: only one server instance works under it
at a time, and a holder has stopped a third of the lease's life before
anyone else could take it. A break means two built-in hosts driving the
same machine, or one consumer's events handled twice, and it only shows
when a database answer is slow or lost, which tests rarely reach.

`crates/kernel/src/cluster/model.rs` checks that promise in every order of
steps: one lease, two instances, each with a worker (asks for the lease,
works, lets it go) and a heartbeat (renews, lets go of what was renewed
after the worker gave it up). Every statement reaches the database at any
moment or never, is answered at any moment or never, and dates the lease
from any moment in between. Renewals are sent at any moment, so nothing
depends on how often the heartbeat runs.

## Run it

```bash
cargo test -p agent-workspace-kernel cluster::
```

About ten seconds: the kernel crate builds without the server. No
database. CI runs it with the other Rust tests. The fixes it led to are
also checked against PostgreSQL in
`apps/server/tests/integration/cluster.rs` (the tests under "AWD-245").

## What it covers

| In the model | In the code (`apps/server/src/cluster/`) |
| --- | --- |
| Whether a lease can still be counted on | `cluster::still_sure` in the kernel crate, the real function |
| "asks for the lease" | `Cluster::try_acquire`, which notes the moment before it sends (one call per name at a time) |
| "take reaches the database" | `leases::try_acquire`'s statement: takes a lease that has run out or is this instance's own, always under a token nobody has held, for a time to live from when its transaction began |
| "hears it has the lease and starts work" | `try_acquire` returning the lease, counted on from the moment it was sent |
| "hears it has the lease too late to be sure of it, and lets it go" | `try_acquire` when `still_sure` says no: it releases the lease and returns `None` |
| "finishes its work and lets the lease go" | `while_held` after `work` returns, calling `Cluster::release` |
| "can't be sure of its lease any longer and stops work" | `give_up_unsure`, which the heartbeat task runs at each lease's own deadline (`watch_deadlines`), during a slow renewal too |
| "sends a renewal" | `beat`, which notes the moment and the tokens held before it sends |
| "renewal reaches the database" | `leases::renew`'s statement: renews exactly the tokens it names, if they are still this instance's and haven't run out |
| "hears its lease was renewed" | `beat` moving that lease's `sure_from` to when the renewal was sent |
| "hears its lease wasn't renewed and stops work" | `beat` cancelling a lease it asked about that didn't come back |
| "hears a lease it no longer holds was renewed, and lets it go" | `beat` releasing a lease that was given up while the renewal ran |
| "release reaches the database" / "never reaches the database" | `leases::release`, which only ends the token it names |

Last confirmed against the code at the commit that added this skill
(AWD-245). When `cluster/mod.rs` or `cluster/leases.rs` has changed since
then, read the change against this table before trusting a pass.

The model keeps how long ago each thing happened, in thirds of a lease, up
to a whole lease (older changes nothing), so it has no last moment and
covers a run of any length; the lease is taken up to four times. It
refuses to run if a timing stops being a whole number of thirds (change
`TICK`). It assumes what the code assumes: an instance's clock and the
database's run at the same rate, a holder wakes on time to give a lease up,
cancelled work stops at once, a statement whose call failed doesn't run
later, and one instance asks for a lease one call at a time.

It does not cover `fence` (the second check a write under a lease makes in
its own transaction, which is what protects a write if an assumption
fails), more than one lease (leases share only the heartbeat), or the job
leases in `jobs.rs` (the `job-leases` skill).

The startup lease in `startup.rs` follows the same rule with the same
kernel functions in a simpler loop of its own (one task that takes, renews
by taking again, and stops at `sure_for` from the last statement that was
answered in time). The model is not of that loop; keep it to the rule.

## What it found

All fixed in AWD-245; each has a test in the model that turns the fix off
and shows two instances at work.

- **An answer to a take was trusted however late it came.** The lease
  could run out on the way and be taken by the other instance before the
  answer started work here.
- **Every lease was trusted from the start of the last good heartbeat,**
  even a lease that heartbeat never renewed because it was taken while the
  heartbeat ran. It was trusted for up to a third of a lease longer than it
  had. Now each lease is counted on from its own last statement.
- **Taking your own unexpired lease again kept its token.** A release
  still on its way for the earlier holding then ended the new one in the
  database while its work went on.
- **A renewal renewed by name.** One sent for a holding since let go could
  renew the lease taken again after it, find nobody held it yet, and
  release it just before the take's answer started work. Nothing has to
  fail for this one; a slow renewal is enough.
- **A wrong timing it replays:** a holder that counts on its lease for
  its whole life is still at work when the other instance may take it.

## Reading a failure

A failing test prints the shortest order of steps that breaks the promise,
then the state it ends in. Spans are in thirds of a lease:

```
  1. instance 1 asks for the lease
  2. instance 1's take reaches the database: the lease is its own under token 1, with 3 of its 3 thirds left
  3. instance 2 asks for the lease
  4. a third of a lease passes
  5. a third of a lease passes
  6. a third of a lease passes
  7. instance 1 hears it has the lease and starts work
  8. instance 2's take reaches the database: the lease is its own under token 2, with 3 of its 3 thirds left
  9. instance 2 hears it has the lease and starts work
  ends in World { row: Some(Row { holder: 1, token: 2, left: 3 }), instances: [Instance { worker: Working { token: 1, sure_since: 3 }, … }, Instance { worker: Working { token: 2, sure_since: 3 }, … }], … }
```

(That one is the first finding: a late answer trusted.)

Two instances `Working` at once is the harm. So is one `Working` under a
token that isn't the row's, or whose row has less than one third `left`:
from then on the other instance may take the lease before this one's work
has stopped.

- If your change is to `still_sure`, `sure_for`, `renew_every` or the time
  to live, the path is a real bug in it. Fix the code, not the model.
- If your change is to the steps (a new place work starts, a statement
  that takes, renews or releases differently), the model no longer
  describes the code. Change the matching step in `model.rs`, run it, and
  update the table above.
- Never make a failing property pass by narrowing it or by removing a step
  the code still takes.
