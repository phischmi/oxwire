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

- Branches and images: `main` → `:main`, `claude/*` → `:dev`, tag `vX.Y.Z`
  → `:X.Y.Z`, `:X.Y`, `:latest`. No other long-lived branches.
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
