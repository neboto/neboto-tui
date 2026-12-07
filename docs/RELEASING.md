# Releasing

How a version of neboto gets built and published, and how people install it.
The mechanics live in `.github/workflows/release.yml`; this is the runbook.

## What a release is

A git tag `vX.Y.Z` on `main` that matches `version` in `Cargo.toml`. Pushing
the tag runs the Release workflow, which:

1. creates a **draft** GitHub Release with auto-generated notes (the merged
   PRs / commits since the previous tag);
2. builds `neboto` in release mode for every target in the matrix and uploads
   `neboto-<target>.tar.gz` + `neboto-<target>.sha256` (sha256sum format,
   one line per asset) into the draft;
3. flips the draft to published (and marks it *latest*) only once every
   target succeeded.

Targets today: `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
`aarch64-apple-darwin`, `x86_64-apple-darwin`. Linux builds run on
`ubuntu-22.04` so the binaries need glibc ≥ 2.35; arm64 Linux is
cross-compiled with `cross`, Intel macOS is cross-compiled from Apple Silicon.

The tarball layout is flat — `neboto`, `README.md`, `LICENSE`,
`PERMISSIONS.md`, `config.example.toml` — and the archive name is load-bearing:
`install.sh` and the `[package.metadata.binstall]` table in `Cargo.toml` both
derive it from `<bin>-<target>.tar.gz`. Change all three together.

## Supply-chain rules for the workflows

- Every `uses:` is pinned to a **full commit SHA**, with the human-readable
  version in a trailing comment (`# v4.4.0`). Tags and branches are mutable
  and have been retargeted in real attacks (tj-actions, March 2025); a SHA
  cannot be. The repo setting *Require actions to be pinned to a full-length
  commit SHA* is on, so an unpinned `uses:` fails the run.
- `.github/dependabot.yml` bumps the pins weekly in one grouped PR. Review the
  diff of the action itself when a bump lands — the pin only helps if the
  new SHA gets a look.
- The moving refs those actions rely on (`dtolnay/rust-toolchain@stable`,
  `taiki-e/install-action@cross`) are expressed as inputs instead
  (`toolchain: stable`, `tool: cross`) so the action code stays pinned while
  the toolchain / tool selection still works.
- Builds run `--locked`, so Rust dependencies come from `Cargo.lock` exactly.
- Every archive gets a **build provenance attestation**
  (`actions/attest-build-provenance`, right after the build step): a
  Sigstore-signed statement that this exact file was built by this
  workflow, from this commit, on a GitHub-hosted runner, recorded in the
  public transparency log and stored on GitHub. The build job carries
  `id-token: write` + `attestations: write` for it. Verify with
  `gh attestation verify <archive> --repo neboto/neboto-tui` (add
  `--format json` for the full provenance: commit, workflow path, trigger,
  runner). It covers a swapped asset
  (the `.sha256` is uploaded by the same token, so a checksum alone can't),
  not a compromised build step — the SHA pins are what cover that — and it is
  not macOS code signing. Dry runs attest too, so a `workflow_dispatch`
  exercises the plumbing before a real tag relies on it. `install.sh` runs
  the same verification when the GitHub CLI is present and logged in, and
  refuses to install on a failure; its `UNATTESTED_VERSIONS` list names the
  releases cut before attestations existed (`v0.1.0`) and must never grow.
- Still unpinned, by design or for now: the `cross` docker image (pulled by
  tag; pin it by digest in a `Cross.toml` if this matters), the Rust
  `stable` toolchain itself, and the GitHub-hosted runner images.

## Dependency advisories

Run an advisory scan before tagging (`cargo install cargo-audit && cargo
audit`, or the OSV batch API against `Cargo.lock`). A targeted
`cargo update -p <crate>` fixes anything with a semver-compatible patch — the
v0.1.0 lock was several months stale and carried HIGH advisories in the TLS
stack (`aws-lc-sys`, `rustls`, `rustls-webpki`, `h2`, `time`) until those
were bumped.

**Don't run a bare `cargo update` without checking it builds.** For most of
2026-09 a full refresh resolved to a set that could not compile
(`aws-smithy-types 1.7.0` changed the public `Document` enum under an
`aws-smithy-json` the SDK crates still used), and it couldn't be pinned back
either. Upstream fixed it by `aws-smithy-types 1.8`, and the grouped
Dependabot refresh (#63) went through — but the shape can recur, so check
`cargo build` before trusting a refreshed lock. Minor and patch updates
arrive monthly as one `crates` PR; majors come one per PR (see
`.github/dependabot.yml`).

When you check out the monthly `crates` PR, run
`scripts/sdk-coverage.py --since origin/main`. It lists the read operations
the SDK crates gained, which is how new resource types show up (ECS gateways,
FSx SnapMirror). File the ones worth having, or add them to #421.

As of v0.15.0 only two *unmaintained* warnings are accepted (not
vulnerabilities; nothing to patch): `pin-utils` (RUSTSEC-2026-0441, via
`aws-smithy-http`, clears with an SDK bump) and `chrono` (RUSTSEC-2026-0543,
since v0.14.0) — a direct dependency, so clearing it means moving the date
code to `jiff` or `time`. Anything else showing up is new. `crypto-bigint
0.5.5` (RUSTSEC-2026-0387), accepted from v0.10.0, cleared when `aws-sigv4`
moved to 0.7. v0.15.0 also took `url` 2.5.9 (RUSTSEC-2026-0592); a plain
`cargo update -p url` stopped at 2.5.8, and `--precise 2.5.9` (which brings
`form_urlencoded` 1.2.3 along) was needed. The ones before it were the AWS SDK's legacy hyper-0.14 client
(`rustls 0.21` / `rustls-webpki 0.101` / `h2 0.3`), dropped in #145 by
taking every `aws-sdk-*` crate's default features minus `rustls` (see the
comment above the SDK block in `Cargo.toml`; a new SDK crate must follow it,
and `cargo tree -i rustls@0.21.12` should stay empty), and `lru 0.16`, which
cleared when `aws-sdk-s3` moved off it.

## Cutting a release

```bash
# 1. bump the version (Cargo.toml + Cargo.lock)
cargo set-version 0.2.0        # from cargo-edit; or edit Cargo.toml and run `cargo check`
git commit -am "Release v0.2.0"

# 2. tag + push — the tag push is the trigger
git tag v0.2.0
git push origin main v0.2.0

# 3. watch it
gh run watch
gh release view v0.2.0
```

The workflow refuses a tag whose version doesn't match `Cargo.toml`, so a
forgotten bump fails in the first job rather than shipping mislabelled
binaries. A tag with a pre-release suffix (`v0.2.0-rc.1`) is published as a
GitHub *pre-release* and never becomes *latest*.

**Release notes come from PR labels.** `--generate-notes` groups merged PRs
by the categories in `.github/release.yml`, first match wins, so give every
PR one label when you open it (`gh pr create --label …`): `bug`,
`area:security`, `area:new-service`, `area:service-depth`, `area:ux`,
`area:platform`, `documentation`, or `dependencies` / `github_actions` /
`area:testing` for build work. The release PR itself and pure chores get
`skip-changelog`. Dependabot PRs are dropped by author. An unlabelled PR
lands under "Other changes", which is how all of v0.7.0 ended up there.
The workflow publishes on its own, so check `gh release view vX.Y.Z` once it
has, and put a short highlights paragraph on top with `gh release edit
--notes-file`.

**Something failed mid-way?** The draft stays a draft with whichever assets
made it. Fix the problem on `main`, then delete the draft and the tag and
re-tag:

```bash
gh release delete v0.2.0 --yes
git tag -d v0.2.0 && git push origin :refs/tags/v0.2.0
git tag v0.2.0 && git push origin v0.2.0
```

**Trying a toolchain / target change without a tag:** run the workflow by
hand (`gh workflow run release.yml`, or the *Run workflow* button). A manual
run is a dry run — it builds every target and keeps the archives as workflow
artifacts, but creates no release and uploads nothing.

## Build time and cost (measured, 2026-09-15 dry run, cold cache)

| Target | Runner | Wall time | Billed at private-repo rates |
|---|---|---|---|
| x86_64-unknown-linux-gnu | ubuntu-22.04 | 92 min | 92 |
| aarch64-unknown-linux-gnu (cross) | ubuntu-22.04 | 101 min | 101 |
| aarch64-apple-darwin | macos-15 | 67 min | 670 |
| x86_64-apple-darwin | macos-15 | 57 min | 570 |
| CI (test + clippy) | ubuntu-latest | 33 min | 33 per push |

One cold release ≈ **1,430 billed minutes** against the free plan's 2,000 per
month; the macOS legs are 87% of it. `Swatinem/rust-cache` now holds ~1.4 GiB
of compiled dependencies per target, so a warm rebuild should be well under
half that, but any lockfile churn (a security bump) invalidates part of it.

**Zero-minute option (recommended while private): cut the release from a
workstation.** Set the repository variable `RELEASE_ON_CI=false` so a tag push
does nothing on GitHub (skipped jobs cost nothing), then:

```bash
git tag v0.1.0 && git push origin v0.1.0
scripts/release-local.sh v0.1.0          # draft → build 4 targets → upload → publish
```

The script builds the two macOS targets with cargo (Xcode's clang
cross-compiles either architecture from either kind of Mac) and the two Linux
targets with `cross` in Docker. Two things learned setting that up: the
released `cross` 0.2.5 (2023) fails with *"toolchain
'stable-x86_64-unknown-linux-gnu' may not be able to run on this system"*
under rustup ≥ 1.28 — install it from main instead
(`cargo install cross --git https://github.com/cross-rs/cross --rev 8c1a8aa4b661 --locked`);
and Docker Desktop's memory cap (~8 GB) gets rustc OOM-killed with the default
12 parallel jobs on the SDK crates (`could not compile aws-sdk-glue` with no
error text is the symptom) — the script passes `-j 4` (`NEBOTO_JOBS`). The
`aarch64-unknown-linux-gnu` image carries a cross-gcc, so nothing is
emulated. It refuses a dirty tree, a HEAD that isn't the tag, or a version
that doesn't match Cargo.toml, and it packs byte-compatible assets. Expect
roughly 15–25 minutes per target on a 6-core laptop, sequentially — parallel
release builds of this crate have been OOM-killed at 16 GB. Delete the
variable to hand releases back to CI (e.g. once the repo is public).

A middle ground is a **self-hosted runner** (Settings → Actions → Runners):
self-hosted minutes are free on any plan, so the unchanged workflow runs on
your own Mac with `runs-on` pointed at its labels. Don't do that once the repo
is public — a self-hosted runner on a public repo executes pull-request code
from anyone on your machine.

Two ways to keep just the macOS cost off GitHub:

- **Set the repository variable `BUILD_MACOS=false`** (Settings → Secrets and
  variables → Actions → Variables). The workflow then builds Linux only, and
  you upload the macOS tarballs from a Mac with
  `scripts/release-local.sh v0.1.0 aarch64-apple-darwin` and
  `… x86_64-apple-darwin` (cross-compiles from Apple Silicon). The script
  produces byte-compatible assets and refuses to run on a dirty tree or a
  mismatched version. Delete the variable (or set `true`) to go back.
- **Set an Actions spending limit** on the org (default is $0, which makes
  runs fail to start once the free minutes are gone). Beyond the free tier
  macOS is ~$0.08/min and Linux ~$0.008/min, so a cold four-target release is
  roughly $12 and a warm one a few dollars.

Once the repo is public, Actions are free and none of this applies.

`[profile.release] strip = true` is on: it halves the binary (256 → 139 MB
on arm64 macOS; the remaining ~135 MB is code from 80 SDK crates). Thin LTO
or `opt-level = "s"` would shrink it further at the price of longer builds.

## While the repo is private

- Releases in a private repo are visible only to collaborators. Nothing in
  the workflow changes when the repo goes public — existing releases and
  their assets become public along with it.
- GitHub Actions minutes on a private repo are metered (the `neboto` org is
  on the free plan: 2,000 minutes/month, **macOS counts 10×**, Linux 1×).
  A release runs two macOS builds, so budget several hundred billed minutes
  per release until the repo is public, where Actions are free. This is why
  CI is Linux-only.
- Installing from a private release needs a token. Either

  ```bash
  gh release download v0.1.0 -p 'neboto-aarch64-apple-darwin.*'
  shasum -a 256 -c neboto-aarch64-apple-darwin.sha256
  tar xzf neboto-aarch64-apple-darwin.tar.gz neboto && mv neboto ~/.local/bin/
  ```

  or the installer with a token (it switches to the asset API):

  ```bash
  GITHUB_TOKEN=$(gh auth token) sh install.sh
  ```

  (`curl … | sh` of `install.sh` itself doesn't work on a private repo — the
  raw URL needs auth too — so run it from a checkout.)

## Going public — checklist

Branch protection, rulesets, secret scanning and push protection all return
*"Upgrade to GitHub Pro or make this repository public"* on the free plan
while the repo is private, so the "main branch isn't protected" banner can't
be acted on yet. The day the repo flips public, in this order:

1. Rewrite history first if it's still wanted (the personal-handle commits) —
   the ruleset below blocks force pushes afterwards.
2. Apply the committed ruleset (no force push, no deletion, CI must pass):
   `gh api -X POST repos/neboto/neboto-tui/rulesets --input .github/rulesets/protect-main.json`
3. Turn on private vulnerability reporting (`SECURITY.md` and the issue
   template link to it; the API returns 404 on a private repo):
   `gh api -X PUT repos/neboto/neboto-tui/private-vulnerability-reporting`
4. Turn on secret scanning + push protection:
   `gh api -X PATCH repos/neboto/neboto-tui --input - <<< '{"security_and_analysis":{"secret_scanning":{"status":"enabled"},"secret_scanning_push_protection":{"status":"enabled"}}}'`
5. `gh variable delete RELEASE_ON_CI` — Actions are free on public repos, so
   releases go back to the workflow.
6. Merge settings: squash only, delete branches on merge —
   `gh repo edit --enable-squash-merge --enable-merge-commit=false --enable-rebase-merge=false --delete-branch-on-merge`
7. Require approval for workflows from **all** outside contributors (one
   merged typo fix shouldn't grant free workflow runs forever):
   `gh api -X PUT repos/neboto/neboto-tui/actions/permissions/fork-pr-contributor-approval --input - <<< '{"approval_policy":"all_external_contributors"}'`
   Never `pull_request_target`, never a self-hosted runner on the public repo.
8. Immutable releases — once published, a release's assets and tag can't be
   changed, which is what `install.sh` and binstall implicitly trust:
   `gh api -X PUT repos/neboto/neboto-tui/immutable-releases`
9. Protect the release tags too (the branch ruleset says nothing about tags):
   `gh api -X POST repos/neboto/neboto-tui/rulesets --input .github/rulesets/protect-release-tags.json`
10. Dependabot **security** updates (alerts alone just sit there; this opens
    a targeted PR the day a CVE lands, instead of waiting for the monthly group):
    `gh api -X PUT repos/neboto/neboto-tui/automated-security-fixes`
11. CodeQL (free on public repos; analyzes Rust, the Python guard script and
    the workflow files). Since 2026-09-17 it runs from
    `.github/workflows/codeql.yml` (advanced setup) rather than GitHub's
    default setup, so the triggers fit the cost: actions + python on every
    PR and push to main, Rust **weekly only** — its analysis walks the whole
    dependency tree (~20 min) and the default setup ran it on the PR and
    again on the identical merge commit. Default setup must stay **off**
    (`state: not-configured`) or the workflow's uploads are rejected:
    `gh api -X PATCH repos/neboto/neboto-tui/code-scanning/default-setup --input - <<< '{"state":"not-configured"}'`

All eleven were applied on 2026-09-15. Still on the account side, not the
API's: two-factor on the `sneboto` login and the org-wide 2FA requirement —
everything above is bypassable by whoever holds that login.

**Consequence of the branch ruleset**: the required status check applies to
direct pushes too, so a fresh commit pushed straight to `main` is rejected
until CI has passed on it. The working shape is branch → PR → CI → squash
merge (the merge settings in step 6 match). Build provenance attestations
are on the release job since 2026-09-16 (see the supply-chain rules above).

## How users install (once public)

| Method | Command |
|---|---|
| Installer script | `curl -fsSL https://raw.githubusercontent.com/neboto/neboto-tui/main/install.sh \| sh` |
| Homebrew (macOS, Linux) | `brew install neboto/tap/neboto` |
| cargo-binstall | `cargo binstall neboto` (needs a crates.io publish, or `--git https://github.com/neboto/neboto-tui`) |
| Manual | download `neboto-<target>.tar.gz` + `neboto-<target>.sha256` from the Releases page, `shasum -a 256 -c` the latter, put `neboto` on `PATH` |
| From source | `cargo install --git https://github.com/neboto/neboto-tui` |

`install.sh` honours `NEBOTO_VERSION` (pin a tag), `NEBOTO_INSTALL_DIR`
(default `~/.local/bin`) and `GITHUB_TOKEN`.

## Homebrew tap

`brew install neboto/tap/neboto` reads `Formula/neboto.rb` from the public
[`neboto/homebrew-tap`](https://github.com/neboto/homebrew-tap) repo. The
formula installs the release archives, not a source build: one URL + SHA-256
per OS × arch, the same four `neboto-<target>.tar.gz` that `install.sh` uses.
It installs `neboto`, puts `config.example.toml` in `$(brew --prefix)/share/neboto`
and `PERMISSIONS.md` in its doc dir, and tests `neboto --version`.

- **Generated, never hand-edited.** `scripts/homebrew-formula.sh <tag>`
  prints the formula from the release's `.sha256` assets. The Release
  workflow's `homebrew` job runs after `publish`. It first downloads the
  four archives and checks each one's checksum and build provenance
  (`gh attestation verify`). The formula pins whatever the `.sha256` says,
  and an archive and its checksum are uploaded by the same token, so a
  swapped pair would otherwise reach every `brew` user. Then it generates the
  formula, audits it (`brew audit --strict --online`), and installs and tests
  it on `macos-15` before pushing it to the tap. The script accepts only an
  exact `vX.Y.Z`, because the tag lands in Ruby that runs at install time.
  That also excludes prereleases.
- **`HOMEBREW_TAP_TOKEN`** is the repo secret the push uses: a fine-grained
  token, owned by the org, with *Contents: read and write* on
  `neboto/homebrew-tap` and nothing else. The workflow's own `GITHUB_TOKEN`
  can't push to another repo. Without the secret the job still checks the
  formula, then warns instead of pushing. When the token expires, pushes stop
  with an auth error in that job. The release itself is already live by then.
- **Releases cut locally** (`RELEASE_ON_CI=false`) skip the job. Update the
  tap by hand, verifying the archives as the job does:
  ```sh
  mkdir assets && gh release download vX.Y.Z --repo neboto/neboto-tui \
    --pattern 'neboto-*.tar.gz' --pattern 'neboto-*.sha256' --dir assets
  (cd assets && for f in neboto-*.tar.gz; do
     shasum -a 256 -c "${f%.tar.gz}.sha256" &&
     gh attestation verify "$f" --repo neboto/neboto-tui || exit 1; done)
  scripts/homebrew-formula.sh vX.Y.Z assets > ../homebrew-tap/Formula/neboto.rb
  ```
  then commit and push in the tap clone. A locally cut release has no
  attestations (they're made by the workflow), so the verify step fails for
  one. In that case, check the archives against your own build instead.
- **Checking a formula locally**: Homebrew only loads formulae from a tap,
  so use a throwaway one:
  `brew tap-new --no-git neboto-check/local`, copy the formula into
  `$(brew --repository neboto-check/local)/Formula/`, `brew trust
  neboto-check/local`, then `brew audit --strict --online`, `brew install`
  and `brew test` it. Clean up with `brew uninstall`, `brew untrust` and
  `brew untap`.
- **Keep the full name** in the install docs: Homebrew 7 refuses
  `brew tap neboto/tap && brew install neboto` for a third-party tap.
- **No `version` line**: brew reads it from the `/vX.Y.Z/` in the URL, and
  `--strict` rejects an explicit one as redundant.
- **Gatekeeper**: the binaries are unsigned, but Homebrew doesn't quarantine
  formula downloads, so the tap installs cleanly. Only a browser download
  hits Gatekeeper.
- **homebrew-core** (a plain `brew install neboto`) would mean a source-build
  formula and meeting core's notability bar. That's for later.

## Demo media

Everything under `demo/` is recorded against the local floci emulator
(`scripts/seed-floci.sh`), so nothing on screen is a real account and nothing
needs blurring. The `⚙ localhost:4566` badge in the tab bar is the honest
signal that it is an emulator — leave it in.

- **`demo/neboto.gif`** — the loop embedded at the top of `README.md`.
  Committed; ~1.5 MB. Re-record with `vhs demo/neboto.tape` (vhs **v0.11.0**,
  see the tape header — v0.12.0 silently writes nothing). Release builds only:
  the tape runs `./target/release/neboto`, so rebuild before recording or the
  GIF shows stale behaviour.
- **`demo/neboto.mp4`** — the same take, for the README video and social
  posts. **Not committed** (`.gitignore`); it duplicates the GIF and would grow
  history by ~1 MB per re-record.
- **Embedding the video in the README.** GitHub renders an inline player only
  for videos uploaded through its web UI, never for a file path in the repo:
  1. Open any issue, PR or release description on GitHub and drag
     `demo/neboto.mp4` into the comment box (no need to submit the comment).
  2. It expands to a `https://github.com/user-attachments/assets/<uuid>` URL —
     copy it.
  3. Paste that URL on a line of its own in `README.md` where the
     `<!-- Full walkthrough video … -->` comment sits. A bare URL line is
     what GitHub turns into a player; a Markdown link is not.
  Limits: 10 MB per video, mp4/mov/webm. The asset inherits the repo's
  visibility, so upload it while private and it stays viewable after going
  public.
- **More GIFs** (one feature each — log tail, metrics, the `W` timeline) go in
  `demo/<feature>.gif` from a `demo/<feature>.tape` that shares
  `demo/neboto.toml`, and are referenced from the matching README bullet
  rather than stacked at the top: the first screen should stay one loop.
- **`demo/brand/`** — the org avatar (`neboto-avatar.png`, 1024², GitHub
  crops it round; `-rounded` for places that don't mask), the bare wordmark
  (`neboto-social.png`, 1280×640) and the social preview
  (`neboto-preview.png`, 1280×640: wordmark, tagline, `demo/screenshot.png`),
  rendered from the in-app banner art by `demo/brand/make.sh` (ImageMagick 7 +
  a Nerd Font). Both are uploaded through the web UI — org avatar under the
  org's profile settings, social preview under the repo's General settings —
  there is no API for either, so re-upload after regenerating. The preview is
  also neboto.dev's `og:image` (`static/brand/neboto-preview.png`): copy it
  there too, and regenerate it when the screenshot or the service count
  changes.
- **Recording tips**: `Hide` the boot spinner, keep scenes ≥ 1.5 s so a
  reader can parse each screen, `Set Framerate 12` keeps the GIF small, and
  check a few frames (`ffmpeg -ss <t> -i demo/neboto.mp4 -frames:v 1 f.png`)
  before committing — the status bar is where stray warnings show up.

## Not done yet (in rough priority order)

- **crates.io publish**: `cargo publish` makes `cargo install neboto` and
  plain `cargo binstall neboto` work. Public source only.
- **macOS signing / notarization**: the binaries are unsigned. Installing
  through the script, Homebrew or `gh` is fine (no quarantine attribute), but a tarball
  downloaded in a browser will trip Gatekeeper; users can
  `xattr -d com.apple.quarantine neboto`. Signing needs an Apple Developer
  account and secrets in the workflow.
- **musl Linux builds** for old-glibc distros / Alpine — `aws-lc-sys` needs a
  musl C toolchain, so it's a `cross` job like the arm64 one.
- **Windows**: `crossterm` and the SDK support it, but the `$EDITOR` / SSM
  session hand-offs and the browser opener are Unix-shaped. Untested.
- **CHANGELOG.md**: release notes are GitHub's auto-generated PR list today; #236 adds a hand-written one and an in-app "What's new" pane.
