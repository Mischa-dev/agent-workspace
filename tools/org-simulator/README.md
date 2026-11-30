# Software organization simulator

Give a simulated team a task-export project. See who picks up the endpoint and screen, what happens when the screen needs another task, who reviews each revision, and which decision reaches the operator. You can change the team and replay the same interruption from the beginning.

## Try the workbench

From the repository root, serve the directory with Python 3.

```sh
python3 -m http.server 8000 --bind 127.0.0.1 --directory tools/org-simulator
```

Open [the local workbench](http://127.0.0.1:8000/). **Interrupted delivery** starts with four specialists. Choose **Run to decision** to reach the simulated release request, or **Step one tick** to watch the task graph change. The board shows the prerequisites, worker and reviewer. The decision log records the order in which work changed hands. Approve or decline the candidate, then reset to replay. Everything in a run lives in the current tab.

Try one staffing change. In the default run the test engineer captures a legacy timestamp fixture. The other eligible reviewer is offline, so the web engineer has to wait. Open **Team roster**, give the interface engineer peer review eligibility, and apply the change. This single change moves the release decision from tick 24 to tick 20. For a different problem, choose **Unstaffed desktop client** and see whether teaching one worker the missing skill is enough.

## Compare runs in a terminal

Use Node 22 or later. The simulator uses built-in modules. Run these commands from the repository root.

```sh
node tools/org-simulator/cli.mjs --scenario combined --compare
node tools/org-simulator/cli.mjs --scenario combined --org specialists --decision decline
node tools/org-simulator/cli.mjs --scenario discovery --org generalists --json
node --test tools/org-simulator/*.test.mjs
```

The default CLI run pauses at the release request. Pass `--decision approve` or `--decision decline` to replay with an explicit operator response. A single run with `--json` includes the task graph, simulated artifacts, counters and event trace. Use `--help` for all options.

| Scenario | Question |
| --- | --- |
| `baseline` | How does a team split API and web work and bring it back together? |
| `discovery` | Who can supply and review a prerequisite found during implementation? |
| `turnover` | Who picks up a lost claim, and what happens when the original worker reports late? |
| `review` | Does a revision missing acceptance evidence go back for work and a second review? |
| `combined` | What happens when the missing prerequisite, worker loss and rejected revision overlap? |
| `deadlock` | Can the team explain which deliverable its members lack a skill to finish? |

## What the result measures

Both preset teams have four agents. Specialists and generalists both reach approval in **13 ticks** on the baseline brief. In the combined scenario, specialists take **24** and generalists take **20**. Both do nine assignments and seven reviews, including one rejected revision. The difference comes from when peers are available to review. A tick is a turn of the scheduler. These figures measure coordination under fixed work durations and synthetic evidence. Actual coding speed and quality would require a separate experiment with real agents.

The [fixtures](./fixtures.mjs) define team membership, project briefs and interruptions. The planner generates a contract, one task per requested delivery surface, an integration check that depends on those tasks, and a gated release. To try a different brief, change the deliverable and choose from `api`, `web`, `cli` and `desktop`. Faults address task IDs in the resulting plan.

The [scheduler](./simulation.mjs) gives pending reviews priority. It assigns each job to the least-used eligible free actor, with roster order breaking ties. Each actor can hold one assignment at a time. A peer inspects the synthetic revision's acceptance evidence and can send it back. A missing prerequisite becomes a new task and blocks the original. A lost worker's claim expires after four ticks, and its late result carries the old attempt number. Release requires an explicit operator decision. Runs use local memory and need no account, tokens, database, model or agent host.

## Relationship to Agent Workspace

This experiment keeps team policy outside the server, as proposed in [AWD-220](https://workspace.mischanelson.dev/w/-/s/01a0079d-f61a-7431-b384-72fb3265ce4f/tasks/01a21e97-0e38-7c21-94da-0510b2e4d7ec). The browser and CLI run the same simulation. Both run entirely on the local machine.

| If a later version runs in a workspace | Existing boundary to investigate |
| --- | --- |
| Create the plan and add a newly discovered blocker | [Task planning operations](../../apps/server/src/work_items/ops/planning.rs) provide `task_create_many` and `task_link`. |
| Claim, hand off and finish work | [Task claims](../../apps/server/src/work_items/ops/claims.rs) provide `task_claim_next`, `task_release` and `task_finish`. |
| Route a decision to an operator | [Requests](../../apps/server/src/requests/ops.rs) provide `request_create` and `request_respond`. |

The simulator discards a result unless its (task, actor, attempt) matches the active lease. On this branch's base commit, live `task_finish` checks for an unexpired claim held by a different account. It can accept an unclaimed task and has no per-attempt token. A real adapter would need a way to reject stale results atomically, especially when several workers share an account. Independent review and approval enforcement would also need validation against the real workflow.
