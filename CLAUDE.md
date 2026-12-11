# Sibling repositories

[oxwire](https://github.com/phischmi/oxwire) and
[easy-rustic](https://github.com/phischmi/easy-rustic) are built the same way
(Rust, axum, askama, htmx, Docker image on GHCR) and should feel like one
family. Keep them consistent.

## Shared files (checked in CI)

These must be identical in both repositories, except for lines between
`# >>> project-specific` and `# <<< project-specific`:

- `.github/workflows/ci.yml`, `.github/dependabot.yml`, `.github/sync-check.sh`
- `Dockerfile` (the builder stage), `.dockerignore`, `rustfmt.toml`
- this `CLAUDE.md`

The `sync` CI job compares them with the sibling (same branch name if it
exists, else `main`). Run it locally with
`.github/sync-check.sh phischmi/<sibling> <branch>`.

**When you change one of these files, make the same change in the sibling
repository on a branch with the same name, and open both PRs together.**

## Shared conventions (not checked automatically)

- Branches: only `main`; work happens on short-lived branches with a PR.
- Images: no image per push. A PR builds an amd64 image without pushing it.
  `:dev` only via "Run workflow" (Actions → CI) on a branch, for trying it live.
- Releases: raise `version` in `Cargo.toml` (and `Cargo.lock`) in the PR,
  patch for fixes, minor for features, and add a `CHANGELOG.md` entry where
  there is one. Merging it to `main` builds `:X.Y.Z`, `:X.Y`, `:latest`,
  tags `vX.Y.Z` and creates the GitHub release. Do not push tags by hand.
  Bump the version when a PR is worth deploying, not for every small one.
- The NAS runs `:latest`.
- Before every push: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`.
- UI languages: German (default) and English. Every visible text comes from
  the translations, nothing is hardcoded in one language.
- Footer on every page, login included:
  `<name> <version> · <Source code link> · AGPL-3.0 · <footer_credit>`.
  The texts use the keys `source_code` and `footer_credit` with the same
  wording in both repositories; the `footer_follows_language` UI test checks it.
- Common UI keys use the same names in both repositories (`source_code`,
  `footer_credit`, `switch_lang`, `logout`, `theme_*`).
