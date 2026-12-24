# Contributing to EtchRay

Thanks for wanting to help. Anyone is welcome to open a pull request — you do not need to be
a maintainer, and you do not need to ask first. There is exactly one thing to get right before
you start: **which branch your pull request targets.**

## The one rule: never target `main`

Pull requests must target the **current release branch**, never `main`.

```
feature/… · bug/… · issue/…  ──►  release/V0_3_5  ──►  main
                                    (you open it)      (maintainer, at release time)
```

- `main` is the stable line. **Only a release branch is ever merged into `main`**, and only by a
  maintainer, when a release happens.
- **Nobody opens a pull request against `main`.** If you do, it will be redirected to the release
  branch or closed.
- **Name the branch for the kind of work**, so the branch list says what is going on:
  - `feature/…` — adding something new, e.g. `feature/rotary-tool-path`.
  - `bug/…` — fixing a bug that has **no** tracked issue, e.g. `bug/svg-gradient-crash`.
  - `issue/…` — addressing a **tracked GitHub issue**; include its number, e.g.
    `issue/42-import-crash`.
  Never use an unprefixed/root branch name: every branch must sit under `feature/`, `bug/`,
  `issue/` or `release/`; only `main` lives at the root. If a bug already has an issue, use
  `issue/` — that is the one that ties the work to the report. These are conventions for clarity,
  not gates: nothing rejects a pull request because of its source branch name.
- There is **exactly one open release branch at a time**. Right now it is `release/V0_3_5`.
  If this file and the branch list disagree, the branch list is right — or open an issue and ask.
- Branches named `release/*` are maintained by the maintainer. Do not open a pull request against
  an older release branch that has already been merged.

### GitHub defaults to `main`, so change it

This is the step people miss. When you open the pull request, GitHub picks the base branch for
you, and for a fork it defaults to `main`. Change it:

1. Open <https://github.com/waltersenekal/EtchRay/compare> and pick your branch in **compare**.
2. Change the **base** dropdown from `main` to the current release branch (`release/V0_3_5`).
3. Check the sentence under the title reads **"into `release/V0_3_5` from `<your branch>`"**
   before you click *Create pull request*.

The pull request template repeats this as a checkbox, because it matters more than anything else
here.

## What your pull request must contain

### A description detailed enough to review without asking you

Assume the reviewer has not read your code and cannot run your machine. Say:

- **What** changes, in a sentence or two. Name the files or modules if it is not obvious.
- **Why** — the problem, the bug report, the use case. Link the issue if there is one.
- **How** it works, if the approach is not self-evident. Note the trade-offs you rejected.
- **What a reviewer should check**, and anything you are unsure about. Being upfront about a
  weak spot is much better than having it found later.

### Evidence that you tested it

"I tested it" alone is not enough. State concretely:

- **What you ran** — the command, the file you imported, the button you clicked.
- **On what** — OS and version ("Windows 11", "Ubuntu 24.04"), and the **hardware** if a laser was
  involved: make, model, controller (GRBL / Ruida / LaserPecker / galvo), firmware version.
- **What you saw**, and what you expected to see.
- If it is a **fix**, say how you reproduced the bug first and that it is now gone.
- If it is **UI or output work**, attach a screenshot or the before/after SVG. Pictures resolve
  arguments faster than prose.
- If it touches **importers, geometry or job output**, include the file or a minimal sample that
  shows the problem.
- If you could **not** test something (a controller you do not own, macOS, a huge file), say so
  explicitly. Untested is acceptable and honest; unmentioned is not.

Also run the checks locally and report the result:

```bash
cargo test --workspace                     # must pass
cargo clippy --workspace --all-targets      # should be clean
```

The controller drivers are tested against simulated hardware (a fake Ruida over UDP, a fake GRBL
serial link, a fake galvo USB board), so most of the stack can be exercised without a laser
plugged in.

### No merge conflicts

**If your pull request has conflicts, fix them before asking for review.** A conflicted pull
request cannot be merged, so it cannot be reviewed against reality:

```bash
git switch <your-branch>
git fetch origin
git rebase origin/release/V0_3_5     # rebase, or merge the release branch in
# resolve the conflicts, then:
cargo test --workspace
git push --force-with-lease
```

Rebasing and force-pushing **your own** branch is fine and normal. Never force-push a shared
branch, and never force-push `release/*` or `main`.

## Commit messages

The history uses [Conventional Commits](https://www.conventionalcommits.org/), e.g.
`feat(canvas): keep every outline edge visible`, `fix(svg): import text that uses generic font
families`, `docs: …`, `ci: …`.

Keep the pull request to one topic. A focused change with three commits reviews far faster than a
mixed one with thirty, and it can be reverted on its own if something turns out to be wrong.

## Before you spend a lot of time

For anything large — a new controller driver, a new import format, a UI redesign, a new
dependency — open an issue first and describe the plan. It is much better to find out early that
the approach conflicts with something in flight than after a weekend of work.

Small fixes, documentation, test cases and bug reproductions need no prior discussion at all.

## Practical notes

- **Do not commit generated files** by hand. Icons come from `assets/brand/etchray.svg` via
  `scripts/render-icon.sh`; the manual PDF from `scripts/build-manual.sh`. If your change needs
  these regenerated, say so in the pull request and include the regenerated files.
- Version numbers are bumped by the maintainer on the release branch, just before the release is
  merged into `main`. **Do not bump the version** in your own pull request.
- Match the surrounding code style. There is no separate formatting configuration to argue with.
- Keep GPL notices and the BurnCraft credit intact — EtchRay is a GPL-3.0-or-later fork of
  [BurnCraft](https://github.com/DnG-Crafts/BurnCraft), and that credit stays.

## Licensing

Unless you state otherwise, anything you submit is licensed under GPL-3.0-or-later, the same
licence as the project. Only submit work you have the right to license that way. If your change
remixes code from another project, say which and check its licence is GPL-compatible.

## Bugs and questions

Open an issue at <https://github.com/waltersenekal/EtchRay/issues>. Please include your OS, the
EtchRay version (the title bar and **Help → About** show it), and your laser's make and
controller if the bug is hardware-related.
