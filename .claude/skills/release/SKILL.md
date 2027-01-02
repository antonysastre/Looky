---
name: release
arguments: input
description: >
  Plan and publish Looky releases. Judges whether a pushed commit, merge or pull request is a
  patch, minor or major change, suggests which release it belongs to, and keeps RELEASES.md up to
  date. With "ship", builds and publishes the next release. Use after a push to main, after a pull
  request is opened or merged, and when the user asks about versions, bumps, what is in the next
  release, or making a release.
---

`$input` is empty or a PR number to plan, or `ship` to publish the next release.

## How releases work

- Releases are built from `main`, so every commit on `main` ships in the next release. Only its number is open.
- A pull request can wait. Choosing a later release for it means not merging it until the earlier one is out.
- The next number is the last `v*` tag raised by the largest bump among the next release's entries.
- `RELEASES.md` is public. Never put private details in it.

## Judging the bump

Read the change itself (`git show --stat <sha>`, then the files that matter), not just its title. Judge what someone using the app notices.

| Bump | Looky changes |
|---|---|
| none | Docs, tests, tooling, refactoring with no visible effect |
| patch | Fixes, speed, wording, packaging |
| minor | New features, changed shortcuts or defaults, a removed feature, a dropped macOS version or Mac type, lost settings |
| major | Before 1.0: only when the user decides to call it 1.0. After 1.0: changed shortcuts or defaults, a removed feature, a dropped macOS version or Mac type, lost settings |

When a change sits between two, say which two and why, and suggest the larger one.

## Plan

1. `git fetch --tags origin main`, then `sh scripts/unplanned.sh` for commits without a place. Read `RELEASES.md` and `gh pr list --json number,title,body`.
2. Judge each unplanned commit, and the PR if one was just opened or named. If there is nothing to place, show the plan in a few lines and stop.
3. Show a short table: change, bump, one-phrase reason, release. Say so plainly if the next number changes, for example 0.1.1 to 0.2.0.
4. Ask with AskUserQuestion, suggested choice first:
   - Commits on `main`: accept the bumps, or change them. Once the next release holds something users would notice, also offer to ship it now.
   - A pull request: the next release, or a later one. If the next release holds fixes and the PR is a minor, suggest shipping the fixes first.
   - If the new number is already used by a later release in the plan, ask whether to join the two or move the later one up.
   - The question must say that accepting commits and pushes `RELEASES.md` to `main`, or edits the PR's description.
5. Record the answer:
   - Commits go under the next release in `RELEASES.md`, in the order they landed. Commit only that file as `Plan <version>` and push. Do this only in a checkout that is on `main` and level with `origin/main`. Anywhere else, give the recommendation and say to run `/release` from `main`.
   - A pull request gets one line at the end of its description: `Release: 0.2.0 (minor)`. When it has merged, its commit is planned like any other, starting from that line.

### RELEASES.md

```markdown
## 0.2.0 (next)

- `abc1234` minor: Filter by camera
- `def5678` patch: Keep the scroll position after a rename
- `9876fed` none: Update the README

## 0.3.0

- minor: Something the user has asked to plan

## Released

- [0.1.0](https://github.com/antonysastre/Looky/releases/tag/v0.1.0), 2027-01-01
```

Seven-character hashes in backticks; `scripts/unplanned.sh` looks for them. Exactly one release is marked `(next)`. Later releases hold only what the user has asked to plan; never fill them with ideas of your own.

## Ship

1. Stop unless the checkout is on `main`, clean and level with `origin/main`. Run `sh scripts/check.sh` (Clippy with the crate's lint rules, then `cargo audit`) and stop if it fails. If `scripts/unplanned.sh` prints anything, plan first. If every entry is `none`, say there is nothing to release.
2. Draft the notes: one line per `minor` and `patch` entry, in words a tester understands. Copy the install and FFmpeg sections from the last release (`gh release view v<last> --json body`), with the new file name.
3. Show the version and notes. Ask for one approval to push to `main` and publish publicly on GitHub, and whether to run the full test suite first.
4. `sh scripts/set-version.sh <version>`. In `RELEASES.md`, replace the shipped section with a line at the top of Released, and mark what follows as `(next)`: the following planned release, or an empty patch release saying "Nothing yet." Commit all of it as `Release <version>`. Do not push yet.
5. `PATH="/usr/bin:$PATH" bun run tauri build`, in the background. Then check:
   - `codesign --verify --deep --strict` passes on `src-tauri/target/release/bundle/macos/Looky.app`
   - its `Info.plist` has the new version
   - `git status` is clean
   If anything fails, stop and report. Nothing is public yet.
6. If `git diff --quiet v<last> HEAD -- scripts/build-ffmpeg.sh` finds a change, publish `src-tauri/binaries/ffmpeg-*-source.tar` as its own release tagged `ffmpeg-<version>`, adding `-2` and so on if the tag exists, and link to it in the notes. The licence requires this.
7. `git push origin main`, then `gh release create v<version> --target <full sha> --title "Looky <version>" --notes-file <file> <dmg>`. Add `--prerelease` while `signingIdentity` in `src-tauri/tauri.conf.json` is `-`.
8. Download the disk image from its public URL and compare its checksum with the local file. `git fetch --tags`. Report the link, the version and what is next.

Never move or reuse a published tag. Fix a bad release with a new patch.
