---
name: bump-version
description: Prepare an Aktis release by bumping the project version to X.Y.Z. Use when the maintainer says "update/bump the version to X.Y.Z", "prepare release X.Y.Z" or "release X.Y.Z". Updates Cargo.toml, Cargo.lock, CHANGELOG.md, README.md, docs/roadmap.md and docs/dev/ci-and-release.md, runs the checks, and ends with a commit message. Never commits, pushes or tags.
---

# Bump the Aktis version

The maintainer gives a version `X.Y.Z` (optionally with a pre-release suffix such as
`0.2.0-beta.1`). Prepare the release in the working tree so it is ready to commit, then
stop. The maintainer does the GitHub part (commit, push, PR, tag).

The workspace version is the single source: every crate uses `version.workspace = true`,
the app logs `CARGO_PKG_VERSION`, and the packaging scripts and `release.yml` read it from
Cargo. So no script, workflow or crate manifest needs editing.

## Hard limits

- **Never** run `git commit`, `push`, `tag`, `merge`, `rebase`, `stash` or `checkout`.
  Read-only git (`status`, `diff`, `log`, `tag --list`) is fine.
- Do not touch the release workflow, packaging scripts or crate manifests.
- Do not edit or reword existing changelog entries; only move them and add the heading
  and summary.

## 1. Validate

Run these and stop with a short explanation if any check fails:

```sh
grep -m1 '^version' Cargo.toml          # current version
git status --short                      # must be clean, or only release-related files
git tag --list 'v*'                     # the new tag must not exist yet
sed -n '/^## \[Unreleased\]/,/^## \[/p' CHANGELOG.md
```

- `X.Y.Z` must be valid SemVer and **greater** than the current version.
- `## [Unreleased]` must have entries. If it is empty, ask whether to release anyway.
- A dirty tree is fine only if the maintainer says so; otherwise ask (the release commit
  should contain only the bump).
- Today's date (`date +%F`) is the release date unless the maintainer gives another.

## 2. Ask (once, numbered, with defaults)

Before editing, ask only what you can't derive. Offer defaults so "defaults" is a valid
answer:

1. **Summary paragraph** under the new changelog heading. Draft one from the Unreleased
   entries in the style of earlier releases (what the release is about, the milestones it
   finishes, how it was tested, compatibility with older projects) and show it.
2. **Stage** (`beta` or otherwise), used in the README status line and the roadmap
   "State" column. Default: the same as the previous release.
3. **Roadmap "Contents"** cell, e.g. `M10 (…), <notable fix>`. Default: drafted from
   `docs/roadmap.md` milestones marked done since the last release, plus notable fixes.
4. **README features list**: only if the release adds a user-visible feature the list
   doesn't mention. Default: propose the lines, or "no change".

## 3. Edit

Mirror the previous release commit (`git log --grep '^chore: release' -1 --stat`).

| File | Change |
|---|---|
| `Cargo.toml` | `[workspace.package]` → `version = "X.Y.Z"` (only this line) |
| `Cargo.lock` | Regenerate the workspace crates' versions: `cargo update --workspace --offline` (fallback without `--offline`). Only the seven `aktis-*` entries may change; if anything else changes, revert `Cargo.lock` and use `cargo metadata --format-version 1 >/dev/null` instead |
| `CHANGELOG.md` | Below `## [Unreleased]` insert a blank line, `## [X.Y.Z] - YYYY-MM-DD`, a blank line and the summary paragraph, so all former Unreleased entries now sit under the new heading. Leave `## [Unreleased]` empty (heading only, followed by one blank line) |
| `README.md` | Status line: `> **Status: <stage> (X.Y.Z).**` and update the milestone range (e.g. `M1–M10`) if new milestones finished. Feature list only if agreed in step 2 |
| `docs/roadmap.md` | `## Releases` table: append `\| X.Y.Z \| YYYY-MM-DD \| <contents> \| <state> \|` |
| `docs/dev/ci-and-release.md` | "How to release" → the "Released so far" sentence: the previous prepared version becomes released (list all tagged ones, e.g. `` `v0.1.0` (beta, 2026-12-01), `v0.1.1` (beta, 2026-12-02) ``), and X.Y.Z is the one "prepared in `CHANGELOG.md` → `## [X.Y.Z] - YYYY-MM-DD` and `Cargo.toml`, waiting for the `vX.Y.Z` tag" |

Check the previous version's tag with `git tag --list` (or `git ls-remote --tags upstream`)
before calling it released; if it was never tagged, say so in the sentence and in your report.

Keep lines wrapped at ~95 columns like the surrounding text.

## 4. Verify

```sh
grep -rn --exclude-dir=target --exclude-dir=.git -F 'OLD_VERSION' . | grep -v CHANGELOG.md
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
git diff --stat
```

- The grep should show only historical mentions (the roadmap releases table, the
  "Released so far" sentence, code comments about loading old projects). Fix any that
  still claim the old version is current.
- Expected diff: `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, `README.md`,
  `docs/roadmap.md`, `docs/dev/ci-and-release.md`, nothing else.
- If a check fails for a reason unrelated to the bump, report it; don't fix it in this
  change.

## 5. Report

Say what changed (one line per file), how it was verified, anything open (e.g. an
untagged previous version), then give the commit message and the maintainer's next steps.

Commit message (one commit), in a fenced block:

```
chore: release X.Y.Z

Bump the workspace version to X.Y.Z and move the Unreleased changelog
entries under [X.Y.Z] - YYYY-MM-DD (<one-line summary>). Update the
README status, the roadmap's releases table and the release doc.
```

Wrap the body at 72 columns, and add the `Co-Authored-By` trailer the session asks for.

Next steps for the maintainer (from `docs/dev/ci-and-release.md`), shown, never run:

```sh
git fetch upstream
git tag -a vX.Y.Z upstream/main -m "Aktis vX.Y.Z"
git push upstream vX.Y.Z
```

after the release commit is merged on upstream. `release.yml` checks that the tag matches
the Cargo version; tags with `-` become pre-releases.
