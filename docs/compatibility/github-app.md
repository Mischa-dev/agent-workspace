# GitHub App compatibility

## Locked API and permissions

- REST API version: `2026-03-10`
- App JWT: RS256, issued 60 seconds in the past, expires after nine minutes
- Installation tokens: repository-scoped, opaque, and discarded after the
  child API or Git operation
- Initial permissions: Metadata read, Contents read/write, Pull requests
  read/write, Checks read
- Actions read is optional. It is needed for one thing: reading a finished
  workflow run again before the accounts that watch its workflow are told
  (`docs/public-api.md`, "Repository watches")
- Events: installation/repository access, push, pull request, review, check
  suite, and check run; `workflow_run` is optional and goes with Actions read

The installation API's explicit `events` array does not enumerate GitHub's
automatically delivered installation and repository-access webhook types. The
retained live installation reports `push`, `pull_request`,
`pull_request_review`, `check_suite`, `check_run`, and an optional legacy
`repository` subscription. M5 accepts that configuration but the webhook
listener does not accept or persist `repository` deliveries; its payload
allowlist remains limited to the product events above.

The development App is installed only on
`Mischa-dev/agent-workspace-m0-spike`. The private key and webhook secret are
stored outside Git with owner-only permissions.

The live development registration is `Agent Workspace M0 Development` (App ID
`4442593`, installation ID `150232852`). App and installation IDs are public
identifiers, not credentials. The installation has access to the spike
repository only.

## Credentialed Git boundary

M5 publication is an explicit Project-scoped action against one terminal Agent
Run. The backend re-inspects the managed worktree and accepts only a clean
worktree on the recorded branch whose exact 40-character HEAD descends from the
recorded base commit. It records that intended commit in a durable leased job
before requesting credentials. The backend does not stage, commit, force-push,
or hold a repository lock during a network operation.

Pushes use an absolute Git executable, argument arrays,
`core.hooksPath=/dev/null`, empty credential helpers, a temporary owner-only
`GIT_ASKPASS` script, and a cleared child environment. System and global Git
configuration, interactive prompts, SSH commands, and HTTP redirects are
disabled. The exact intended commit is pushed through a non-force refspec to
the recorded collision-safe branch. The installation token exists only in the
child environment and is redacted from bounded error output. It never appears
in a URL, argument, durable Git configuration, log, fixture, or provider
environment.

The worker compares the remote branch before the push and again afterward.
An already matching ref completes idempotently; a different remote commit is a
terminal divergence; and an unconfirmed remote result remains retryable. Job
identity is immutable, leases recover after restart, retry count and backoff are
bounded, and a dirty or changed worktree is preserved for operator inspection.

## Pull-request creation boundary

Pull-request creation uses a fresh repository-scoped installation token with
Metadata read, Contents read, and Pull requests write. The durable request is
bound to the exact published head commit, collision-safe head branch, recorded
base branch, Repository Workspace, Agent Run, requesting Actor, and selected
Work Items. It stores only the bounded title/body needed to perform that
explicit action.

Every attempt first queries the exact repository, owner-qualified head, and
base tuple. An existing single open pull request completes idempotently; more
than one is a visible terminal conflict. The worker records
`mutation_attempted_at` before POSTing to GitHub. If the response is uncertain,
later attempts query for the result but never issue another create blindly.
Canonical records retain bounded identity and status fields only, while diffs,
comments, reviews, merge, and close remain on GitHub.

## Checks and review reconciliation boundary

Pull-request, review, check-suite, and check-run webhooks are treated as
bounded invalidation hints. A leased durable job resolves the registered pull
request by exact repository plus pull-request number, falling back to the exact
head commit only when the delivery does not contain a pull-request number. It
then requests a fresh repository-scoped installation token with Metadata,
Contents, Pull requests, and Checks read permission and fetches the canonical
pull request, up to 100 check runs, and up to 100 reviews.

The durable projection stores bounded check identity, name, status,
conclusion, HTTPS details URL, timestamps, latest review state per login, and
up to 50 requested reviewer logins. It does not retain logs, annotations,
review bodies, comments, diffs, email addresses, or arbitrary provider JSON.
Checks reduce to `unknown`, `pending`, `success`, or `failure`; reviews reduce
to `unknown`, `pending`, `approved`, or `changes_requested`; mergeability is
`unknown`, `blocked`, or `ready`. A missing GitHub mergeability answer remains
unknown and a failed check, changes request, draft, closed, or merged pull
request cannot be projected ready.

Canonical state, the delivery result, Integration Actor audit containing the
separate external update time, and linked Thread/Work Item invalidations commit
together. Manual refresh uses an authenticated, CSRF-protected, idempotent
Project command. Unresolved delivery hints and external failures retry with
bounded leases/backoff, become visibly exhausted, and never expose response
bodies or credentials.

During the August 1, 2026 M5 acceptance run, GitHub's pull-request REST
response retained `merged_at` but returned a null `merge_commit_sha` after the
merged head branch was deleted. The signed `pull_request.closed` delivery for
the same pull request retained the actual merge commit. Agent Workspace keeps
that bounded fallback only when the signed event is exactly
`pull_request.closed` and `pull_request.merged` is true. Open, synchronize,
review, check-suite, and check-run deliveries never supply a merge fallback,
so a delayed event cannot promote GitHub's temporary test-merge SHA into the
canonical record. A mismatch between non-null REST and signed merged-close
identities remains a conflict.
After that signed identity has committed canonically, later authenticated
manual refresh jobs may retain the same stored merge commit when REST again
returns null. They never invent or replace it: a non-null REST mismatch remains
a conflict, and an unmerged pull request never consumes the fallback. This
keeps refresh and stale-lease recovery convergent after the remote head branch
has been deleted without making an unsigned refresh a new source of identity.
The redacted provider contract fixture is
`apps/server/tests/fixtures/merged-close-rest-null-sha.json`.

## Work Item automation boundary

Automation consumes only the canonical pull-request state committed by the
checks/review reconciliation worker. Each Project has two versioned settings:
open-to-Review is disabled by default and merge-to-Verification is enabled by
default. The browser may change those settings only through an authenticated,
CSRF-protected, idempotent, optimistic-versioned Project management command.

Only confirmed links whose source is `explicit` are eligible. Each rule must
resolve exactly one enabled Work Item status with the corresponding semantic
category and pass the existing Project workflow transition table. Draft or
closed pull requests, disabled rules, absent explicit links, ambiguous target
statuses, disallowed transitions, already-targeted items, and terminal or
archived work become visible bounded skips. This automation never moves work
to Done and never reopens Done or Canceled work. Closing a task once its work
is live is separate (`docs/public-api.md`, "Tasks that close when their work
is live").

The status update, optimistic Work Item version, Integration Actor activity,
audit event, outbox invalidation, exact pull-request-version result, and
aggregate pull-request automation projection commit in one transaction. A
unique result per pull-request version, rule, and Work Item makes reconciliation
idempotent without treating webhook delivery order as canonical.

## Webhook boundary

The listener binds separately on `127.0.0.1:3101`. It verifies:

- `X-Hub-Signature-256` using HMAC-SHA256 and constant-time comparison
- a non-empty `X-GitHub-Delivery`
- an explicitly subscribed `X-GitHub-Event`
- exact `repository.full_name`
- durable, installation-scoped duplicate delivery IDs with payload-checksum
  mismatch rejection

An identical signed redelivery may requeue a failed or exhausted job. Job
identity and its original bounded payload remain immutable; newly recognized
bounded fields are stored on the already checksum-verified delivery record and
are available only to that recovery attempt. The immutable checksum read takes
no row lock; both webhook recovery and the job worker serialize on the job row
before either updates delivery state. Concurrent redeliveries therefore
converge without a second job or a delivery/job lock inversion.

A `workflow_run` delivery is accepted only with action `completed`; a run
that was requested or is in progress is refused like any other unknown
event. Its job keeps the run id, the attempt number, the workflow's file,
the head commit and the conclusion, and no title or commit message. The job
drops a run of a workflow nobody watches without calling GitHub. For a
watched one it mints a token with Metadata read and Actions read for that
repository alone, reads
`GET /repos/{owner}/{repo}/actions/runs/{run_id}/attempts/{attempt}`, and
records the attempt and wakes its watchers only if the answer is the same
run, attempt, repository and workflow file, with status `completed` and a
conclusion GitHub documents. What a watcher is told (conclusion, head
commit, address) comes from that answer, never from the webhook. Recorded
attempts are unique by repository, run id and attempt number, so a
redelivery changes nothing; an attempt lower than one already recorded is
kept as superseded and wakes nobody. Without Actions read the token can't
be minted: the job is tried again and ends as `actions_read_unavailable`,
and nobody is told anything.

To turn workflow runs on for an App that is already installed: add the
"Actions: read-only" repository permission and the "Workflow run" event to
the App, accept the new permission on each installation, then link the
installation again in the space's GitHub settings so the server stores what
it now has. Until then a `workflow_run` watch says it is not ready.

The Cloudflare Quick Tunnel exposes only this listener and is stopped
immediately after the signed delivery proof.

## Verification record

Automated tests cover signature rejection, repository identity, delivery
deduplication, opaque-token redaction, and the child-only Git credential
boundary.

The live M0-008 sequence completed on July 30, 2026 (America/Denver):

- The App was created and installed only on the private spike repository.
- Each remote operation requested a fresh repository-scoped installation
  token. The backend cloned the repository, pushed a unique branch, opened
  pull request `#2`, read an empty Checks result, closed the pull request, and
  deleted the branch.
- Actions access was not added because the Checks endpoint was readable; the
  spike repository simply had no check runs configured.
- GitHub delivered signed push and pull-request events through the Quick
  Tunnel. Delivery `7790a17e-8c99-11f1-9b64-0d912688f536` returned HTTP 202.
  Redelivering the same delivery produced `duplicate: true` and HTTP 200.
- The tunnel was stopped immediately after duplicate proof. The App webhook
  was then deactivated while the development App and repository installation
  were retained for repeatability.
- The redacted evidence fixture is
  `tools/github-spike/fixtures/live-evidence.json`.

The current GitHub settings form retained
`integration[hook_attributes][_destroy]=true` when the previously inactive
webhook was first enabled. The browser acceptance run corrected that hidden
marker to `false`, submitted the intended active configuration, and re-read
the persisted state. Once the App webhook exists, later temporary URL and
secret changes use the documented `PATCH /app/hook/config` JWT endpoint through
the checked-in `configure-webhook` binary. The App remained inactive after the
proof.
