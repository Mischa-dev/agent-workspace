# Cutting a release

A release is a tag on `main`, the image built from it and a GitHub release
with its notes. Pushing the tag does the building and publishing; a person
decides when, and publishes the notes.

## Before the tag

1. **Pick the number.** Releases are `0.N.0` until the public release
   (`CHANGELOG.md`); a fix to a release is `0.N.1`.
2. **One pull request** that:
   - sets `version` under `[workspace.package]` in `Cargo.toml`, and the
     same number on the path dependencies in `apps/server/Cargo.toml`, then
     runs `cargo check` so `Cargo.lock` follows;
   - turns the changelog's `## 0.N.0 (not released yet)` heading into
     `## 0.N.0 (YYYY-MM-DD)` and reads the section as an operator would:
     everything to do by hand before or after upgrading is there.
3. **Merge it on green CI.** Then run the `Image` workflow on `main` by hand
   (Actions > Image > Run workflow). It builds both architectures and starts
   the stack the way a new operator would, online and offline, and publishes
   nothing. A release whose image doesn't start is found here, not after
   the tag.

## The tag

```sh
git switch --detach origin/main
git tag v0.N.0
git push origin v0.N.0
```

The `Image` workflow then:

- refuses to go on unless the tag is `v` plus the version in `Cargo.toml`
  and the changelog has that version's section
  (`tools/release/check_tag.py`);
- builds and smoke-tests the image for amd64 and arm64;
- publishes `ghcr.io/<owner>/agent-workspace:v0.N.0` (and the same image
  under the commit's id);
- leaves a **draft** GitHub release, marked as a pre-release, with the
  changelog section as its notes.

## After the tag

1. The first time only: the image's package starts private. Make it public
   under the repository owner's Packages > agent-workspace > Package
   settings, or nobody else can pull it.
2. Install it on a clean machine the way a stranger will, naming the new
   release (the feed still says the old one):
   `curl -fsSL https://raw.githubusercontent.com/<owner>/agent-workspace/main/deploy/install.sh | AW_VERSION=v0.N.0 sh`
   ([install](../self-host/install.md)). It should end with a setup link.
3. Open the draft release, read the notes once more, and publish it.
4. Set `latest` in `docs/release-feed.json` to the new number in a small
   pull request. From then on the installer installs it by default and
   running servers hear of it (see below).

## The update check

A server tells its operator about a newer release when
`AGENT_WORKSPACE_UPDATE_CHECK_URL` names a feed
([configuration](../self-host/configuration.md)). This repository's feed is
`docs/release-feed.json` on `main`, served raw by the code host. It changes
last, once the image can be pulled, so no server hears of a release it
can't install yet; a CI test keeps it from naming a version newer than the
tree's. A fork or a private mirror points the setting at its own copy.

## Taking a release back

A published tag and image stay: someone may already run them. Fix forward
with `0.N.1`. If a release must not be installed (it loses data, or leaks
it), say so at the top of its GitHub release and its changelog section, and
set the feed's `latest` to the fixed release as soon as that exists.
