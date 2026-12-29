# Changelog

## 0.10.0

- Digest stories are shorter again: a TL;DR of usually two or three sentences, four at most.
- New setting *Minimum for a digest* (default 10, 0 = no minimum, `OXWIRE_MIN_ARTICLES`): while fewer
  articles are pending, no digest is written, neither via MCP nor at the scheduled times. The articles
  wait for the next digest and do not expire meanwhile; the dashboard does not warn. *Create now*
  ignores the minimum.
- If your scheduled task's prompt describes the length of the texts, change it to the new example in the
  README.

## 0.9.0

- New page *Statistics*: how many articles each feed published in the last 7, 30 or 90 days (or a year, if
  *Retention* is long enough), with the average per day, the share and the latest article, plus a chart
  over time.
- Going back from an article to the unread list keeps the article there, greyed out and marked as read,
  instead of dropping it or still showing it as unread. The list opens at that article, also after moving
  on to other articles, and keeps its filters.

## 0.8.0

- Digest stories contain the essential information of their articles and may be longer. The AI now gets
  the article text (new setting *Article text*, 4,000 characters per article, less in large batches)
  instead of only the teaser. For feeds that only ship teasers, *Load full articles* has to be on.
- New option *Merge an unread digest into the next one* (off by default): stories of an unread digest
  move into the next one, updated where there is news, and the old digest is marked as read. Stories
  older than three days are left out.
- Opening a digest in the web UI marks it as read, in reader apps too.
- If your scheduled task's prompt asks for "two to four sentences", change it to the new example in the
  README.

## 0.7.7

- Login page: the app name sits next to the logo, in the font of the top bar name, as in easy-rustic.

## 0.7.6

- The login page looks like easy-rustic's: no top bar, the card centred on the page with the app logo above the title.

## 0.7.5

- Finer app icon: soft light-to-shade gradients on every surface and fading highlights, same shapes, colours and shadow. Light and dark themes as before.

## 0.7.4

- New app icon that matches easy-rustic, dial-in and dished: a horn sending out waves, in light and dark versions, instead of the gradient tile.
- The logo in the top bar follows the app's theme switch, not only the system theme.

## 0.7.3

- The web UI falls back to English when neither a cookie nor the browser asks for a supported language
  (before: German).
- New `CHANGELOG.md`; GitHub release notes are taken from it.

## 0.7.2

- The footer follows the selected language completely ("mit ❤️ und 🤖 programmiert" / "coded with ❤️ and
  🤖").
- Releases are built when a version bump is merged; there are no `:main` images any more. `:dev` is built
  on demand from a branch.

## 0.7.1

- *Remove recurring blocks* is a checkbox next to *Feed active*, with its explanation and the number of
  recognised blocks.
- The feed form uses two columns (address and name, default topic and full articles); one on a phone.
- The footer is centred and stays at the bottom of the window, even on short pages.

## 0.7.0 (recurring blocks)

- Boxes a feed repeats in many entries (affiliate ads, "follow us" bars, donation appeals) are removed
  automatically: a block is dropped once it appears in at least 3 and a quarter of the feed's last 50
  articles. Numbers, case and whitespace don't count, and the detection follows changes of the site.
- The digest teaser is cleaned too, and removal happens before the keyword filters.
- Older articles are cleaned once a block is recognised; articles from before this version are analysed
  in the background.
- Full articles loaded from the website lose the same blocks.
- Removed blocks are kept and shown collapsed at the bottom of the reading view.
- Per-feed switch, on by default, with the number of recognised blocks.

## 0.6.3

- The language button shows the current language (DE/EN), like the theme button shows the current theme.

## 0.6.2

- The top bar reads theme, language, sign out on every page; the language switch has a globe icon.
- Sign out is in the top bar; *Sign out all others* stays in the settings. No sign-out button with
  `OXWIRE_UI_AUTH=proxy`.

## 0.6.1

- UI texts live in `locales/de.yml` and `locales/en.yml` (rust-i18n), with real singular and plural forms.
- The keyboard shortcut help uses the same files.
- `cargo test` fails if a text is missing, unused or has different placeholders per language.

## 0.6.0 (digests via API, story ratings, push)

- oxwire can write digests itself at set times through the Claude API (`OXWIRE_ANTHROPIC_API_KEY`) or an
  OpenAI-compatible server (`OXWIRE_OPENAI_API_KEY`, `OXWIRE_OPENAI_BASE_URL`), configured under
  *Settings → Digest via API*. Same checks and layout as MCP digests; no request when nothing is pending;
  missed runs are caught up within an hour; retries, fallback model, cost estimate on the dashboard.
- Every story has a thumbs up and down. Ratings of the last 60 days go with the next digest run (MCP and
  API) and can be managed under *Settings → Your feedback*.
- Push notifications when a new digest is ready (Web Push with its own VAPID key, HTTPS required), with a
  device list and a test notification.
- `get_pending_articles` returns the story ratings as `feedback`; MCP and API share the writing rules.

## 0.5.4

- The MCP hint in the settings no longer mentions basic auth in front of the consent page.

## 0.5.3

- On Android the installed app's navigation bar follows the phone's light/dark setting.
- The web app manifest is no longer cached for a week, so app updates are picked up.

## 0.5.2

- Theme modes *System* (default, follows the device live), *Light* and *Dark*.
- The installed app on Android runs edge to edge in the page colour; a theme picked by hand also sets the
  colour of the browser and system bar.

## 0.5.1

- Licensed under the GNU AGPL v3.0 or later; every page links to the source code in its footer.
- README with screenshots and a short summary.

## 0.5.0 (pictures, digest memory, preferences)

- Missing pictures are taken from the article page (`og:image`, `twitter:image`); site logos are discarded.
- `get_pending_articles` includes the headlines of the last three days (`recent_digests`).
- Digest preferences under *Settings → Digest preferences* go with `get_topics` and `get_pending_articles`.
- The catch-all topic can be renamed (new installations: "Other").
- README, code comments and all texts the assistant sees are in English; the UI stays English and German.
- Fewer database round trips; the unused built-in digest provider is removed.

## 0.4.0 (digests with pictures)

- **Breaking:** `ack_batch` takes a structured `digest` (topics → stories with headline, text and article
  ids) instead of `digest_text`. Update the prompt of scheduled runs.
- oxwire lays out the digest: cards with pictures and sources in the web UI, the Atom feed and an
  "oxwire Digest" feed for reader apps. `ack_batch` returns `digest_url`.
- A digest is stored as a snapshot and stays complete after its articles expire; an unusable digest is
  rejected and nothing is acknowledged.

## 0.3.0 (sign-in, filters)

- Built-in sign-in for the web UI and the OAuth consent page (password, sessions, setup code from the log,
  `oxwire reset-password`); `OXWIRE_UI_AUTH=proxy` keeps authentication at the proxy.
- Filter rules: hide articles by keyword or keep only matching ones, for all feeds or per feed.
- Keyboard shortcuts (`?` lists them) and feed discovery from a website address.
- Atom 0.3 feeds and feeds with empty podcast fields are read.

## 0.2.0 (full articles)

- For teaser-only feeds oxwire can load the whole article from the website (globally or per feed, or for a
  single article from the reading view). Paywalls and cookie walls keep the teaser.
- Fetching refuses addresses in the local network, also after redirects and via DNS, unless
  `OXWIRE_FULL_TEXT_ALLOW_PRIVATE=true`.

## 0.1.0

- First release: self-hosted RSS/Atom aggregator with an MCP server (`get_topics`, `get_pending_articles`,
  `ack_batch`, `search_articles`), OAuth 2.1 for claude.ai, a web UI (English/German, dark mode), the
  Google Reader API for reader apps and an Atom feed of digests. One binary, SQLite, image `FROM scratch`.
