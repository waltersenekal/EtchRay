## Target branch

<!-- Read CONTRIBUTING.md. The one rule: never open a pull request against main. -->

- [ ] This pull request targets the **current release branch** (currently `release/V0_3_0`), not
      `main`.

## What this changes

<!-- A sentence or two. Name the files or modules if it is not obvious. -->

## Why

<!-- The problem, bug report or use case. Link the issue: "Fixes #123". -->

## How

<!-- The approach, if it is not self-evident. Note trade-offs you rejected and anything you are
     unsure about — flagging a weak spot now is better than having it found later. -->

## Testing

<!-- Replace this with what you actually did. "It works" is not enough. -->

- Commands run:
  - [ ] `cargo test --workspace`
  - [ ] `cargo clippy --workspace --all-targets`
- Verified on (OS + version):
- Hardware, if a laser was involved (make / model / controller / firmware):
- Steps taken, and what was expected versus what happened:
- Screenshots or sample files, if the change is visible in the UI or in job output:
- Not tested, and why (controller you do not own, macOS, huge file, …):

## Merge conflicts

- [ ] This branch is merged or rebased onto the current release branch, and has **no merge
      conflicts**.

## Housekeeping

- [ ] I did not bump the version (the maintainer does that at release time).
- [ ] Generated assets (icons, manual PDF) were regenerated with the scripts if this change
      affects them, or the change does not affect them.
- [ ] GPL notices and the BurnCraft credit are intact.
