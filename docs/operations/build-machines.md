# Building and testing on the project's own machines

For sessions running on the maintainer's machines. Anywhere else (a cloud
session, your own computer), [`AGENTS.md`](../../AGENTS.md) has all you
need.

Builds and tests don't run on the Mac (it's short on disk). `tools/ci/run.sh`
runs the full CI on the best machine that's free: the NixOS laptop when it
is on mains power with its GPU quiet, otherwise the Red Hat host. On the laptop
each step also waits its turn behind agents' builds, then checks CPU and memory
before it starts. It checks the working tree as it is, so run it before
pushing; add `--areas rust` or `--areas web` to run one side. Release builds for
a deploy happen on the Red Hat host, which serves the app, unless it can't
spare the memory: then the on-demand Host release workflow builds the same
commit on an arm64 runner and `deploy-release.sh` installs it
(`AGENT_WORKSPACE_PREBUILT`, see `docs/operations/alpha-deploy.md`). Cap build
memory: a cap limits the job it's on, not the whole machine.

On the NixOS laptop, run finite heavy commands (cargo build, check, clippy
and test; `pnpm test` and `pnpm build`; Playwright runs) as
`~/.local/bin/build-run <command>`. Jobs run one at a time inside T3's capped
agent slice, with one Cargo job unless `CARGO_BUILD_JOBS` is set, and take turns
with laptop CI on `/run/build-admission.lock`, so waiting is expected. Keep them
finite and in the foreground, with no dev server or detached build inside. Run
`tools/ci/run.sh` outside it, since it refuses from inside. If the cap, queue or
lock isn't set up, `build-run` refuses with exit 125: report that rather than
running the build another way, and don't use plain `systemd-run --user
--scope`, which escapes the cap.

Before a deploy: `tools/ci/run.sh`, then try the change once on the live
server.
