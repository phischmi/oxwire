# Sibling repositories

[oxwire](https://github.com/phischmi/oxwire),
[easy-rustic](https://github.com/phischmi/easy-rustic),
[dial-in](https://github.com/phischmi/dial-in) and
[dished](https://github.com/phischmi/dished) are built the same way
(Rust, axum, askama, htmx, Docker image on GHCR) and should feel like one
family. Keep them consistent.

## Shared files

These are kept identical in all sibling repositories, except for lines between
`# >>> project-specific` and `# <<< project-specific`:

- `.github/workflows/ci.yml`, `.github/dependabot.yml`
- `Dockerfile` (the builder stage), `.dockerignore`, `rustfmt.toml`
- this `CLAUDE.md`

**When you change one of these files, make the same change in the sibling
repositories and open the PRs together.**

## Shared conventions

- Language: English leads. Code, comments, docs, `CHANGELOG.md`, commit
  messages, PR titles and descriptions are in English. Where docs or the
  changelog name a UI label, they use the English one.
- UI languages: English and German. Every visible text comes from the
  translations, nothing is hardcoded in one language.
- Translations: one complete `Tr` table per language (`en.rs`, `de.rs` next
  to `tr.rs`), so a missing text is a compile error. Plain texts are
  `&'static str`, texts with numbers or names are functions. A new language
  is a copy of `en.rs` plus a variant in `Lang`.
- Branches: only `main`; work happens on short-lived branches with a PR.
- Images: no image per push. A PR builds an amd64 image without pushing it.
  `:dev` only via "Run workflow" (Actions → CI) on a branch, for trying it live.
- Releases: raise `version` in `Cargo.toml` (and `Cargo.lock`) in the PR,
  patch for fixes, minor for features, and add a `## X.Y.Z` section to
  `CHANGELOG.md`. Merging it to `main` builds `:X.Y.Z`, `:X.Y`, `:latest`,
  tags `vX.Y.Z` and creates the GitHub release with that section as its
  notes; CI fails if the section is missing. Do not push tags by hand.
  Bump the version when a PR is worth deploying, not for every small one.
- The NAS runs `:latest`.
- Before every push: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`.
- Footer on every page, login included:
  `<name> <version> · <Source code link> · AGPL-3.0 · <footer_credit>`.
  The texts use the keys `source_code` and `footer_credit` with the same
  wording in all repositories; the `footer_follows_language` UI test checks it.
- Common UI keys use the same names in all repositories (`source_code`,
  `footer_credit`, `switch_lang`, `logout`, `theme_*`).
