<img src="static/logo.svg" alt="" width="72" align="right">

# oxwire

A self-hosted RSS/Atom aggregator that lets an AI assistant write your news digest.

**Written in Rust and super lightweight:** one static binary with SQLite inside, about 20 MB of RAM and a
container image of about 5 MB (compressed). There is no database server, no runtime and no JavaScript
build. Images for amd64 and arm64 run comfortably on a NAS, a small home server or a Raspberry Pi.

oxwire collects articles from your feeds and has Claude turn them into a digest at the times you choose:
either oxwire calls the Claude API itself, or Claude fetches the articles through oxwire's MCP server in
a scheduled task. Claude sorts new articles into your topics, merges reports about the same story and
sends back a structured digest. oxwire lays it out as cards with pictures and sources and publishes it
in its web UI, as an Atom feed and as a feed in your reader app.

![Demo: feeds arrive, Claude writes the digest over MCP, oxwire lays it out with pictures and sources](docs/demo.gif)

- **Digest with pictures:** headlines, a short TL;DR of each story, source links. Pictures come from the
  articles, or from the article page if the feed has none.
- **Steerable:** fixed topics, free-text preferences ("more local news, sports only for big events"),
  a thumbs up or down on each story ("more / less like this") and a memory of recent digests, so
  stories are not repeated.
- **Nothing piles up:** optionally, a digest you have not read is merged into the next one, with its
  stories updated (*Settings → Merge an unread digest into the next one*).
- **Push notifications:** the browser or the installed web app (Android, iOS 16.4+, desktop) tells
  you when a new digest is ready. No third-party account needed.
- **Reliable batches:** articles are only marked done after the digest was stored; anything that arrives
  in between waits for the next run.
- **Read it yourself:** a web UI with keyboard shortcuts, or any reader app that speaks the Google Reader
  API (Capy Reader, Reeder, NetNewsWire, …). Full text for teaser-only feeds, keyword filters, automatic
  removal of boxes a feed repeats in every entry (ads, "follow us" bars), feed
  discovery from a website address, OPML import/export. UI in English and German.
- **Statistics:** which feed published how many articles in the last days, weeks or months.

<table>
  <tr>
    <td width="40%"><img src="docs/screenshots/digest.png" alt="A digest: stories grouped by topic, with pictures and source links"></td>
    <td width="40%"><img src="docs/screenshots/articles.png" alt="Article list with previews and read, star and original actions"></td>
    <td width="20%"><img src="docs/screenshots/digest-mobile-dark.png" alt="The digest on a phone in dark mode"></td>
  </tr>
  <tr>
    <td align="center">Digest</td>
    <td align="center">Reading</td>
    <td align="center">Mobile, dark mode</td>
  </tr>
</table>

## How it works

```
feeds ──poller──▶ SQLite ◀── web UI, reader apps
                    ▲
                    │ MCP (OAuth), or oxwire calls the Claude API itself
                    ▼
   assistant: get_topics → get_pending_articles → write digest → ack_batch(digest)
                    │
                    └──▶ digest in the web UI, Atom feed and reader feed "oxwire Digest"
```

| Tool | Purpose |
|---|---|
| `get_topics` | Your topics and digest preferences |
| `get_pending_articles` | The oldest pending articles as a batch with their text, plus recent digest headlines, the last digest if it is to be merged, and your story ratings. Changes no article. |
| `ack_batch` | Stores and publishes the digest, marks exactly that batch as done, returns the digest's URL |
| `search_articles` | Full-text search for questions between digests |

A digest is structured; oxwire does the layout:

```json
{
  "title": "Budget deal in parliament, rates on hold",
  "intro": "One to three sentences of overview (optional).",
  "sections": [
    { "topic": "Politics",
      "items": [
        { "headline": "Coalition agrees on next year's budget",
          "text": "TL;DR in two or three sentences. **Bold** is allowed.",
          "article_ids": [812, 799] } ] } ]
}
```

The assistant gets up to 4,000 characters of each article's text (*Settings → Article text*), shared out
so that a batch stays below about 60,000 characters. For feeds that only ship a teaser, switch on *Load
full articles* – without it, the digest cannot say more than the teaser does.

With *Merge an unread digest into the next one*, `get_pending_articles` also returns the last digest if
you have not opened it, in the web UI or a reader app. Stories with news are rewritten (the assistant
names the old ones in `from_previous`), oxwire takes over the others unchanged, and the old digest is
marked as read. Stories whose articles are all older than three days are left out.

As long as fewer than 10 articles are pending (*Settings → Minimum for a digest*), no digest is written:
`get_pending_articles` returns no batch, and the scheduled API run is skipped. The articles wait for the
next digest. To get one anyway, use *Create now* or ask the assistant for it.

Articles that stay pending for too long (3 days by default) although a digest was possible are acknowledged automatically, so an outage
does not pile up forever.

## Requirements

**Docker** on a machine that is always on (amd64 or arm64), and one of two ways to Claude:

- **Claude API** ([setup](#digests-via-an-api)): an API key from the Claude Console. oxwire
  writes the digests itself at fixed times. A machine in your home network is enough; no public
  address is needed. Billed per token, separately from a Claude subscription: roughly US$0.10 per
  digest with Claude Sonnet 5.5. Instead of Claude, any **OpenAI-compatible API** works the same
  way: OpenAI, or a local model through Ollama or LM Studio.
- **MCP** ([setup](#connect-claude-over-mcp)): a Claude plan with custom connectors and scheduled
  tasks, and **a public HTTPS address**. Claude connects to oxwire from Anthropic's servers, not from
  your network, so `https://<your-host>/mcp` must be reachable from the internet: through a reverse
  proxy with a certificate (Traefik, Caddy, nginx, …) or a tunnel such as Cloudflare Tunnel. Any
  other MCP client works too, but then you start the digest runs yourself.

Both can be used side by side, for example the API for the digests and MCP for questions about your
articles. The web UI has its own sign-in, the MCP endpoint uses OAuth, and the reader API has its own
password.

## Setup

1. Copy `docker-compose.yml` and `.env.example` (as `.env`), set `OXWIRE_HOST` and start:
   ```bash
   docker compose up -d
   ```
   The compose file is set up for Traefik. All other options are documented in `.env.example`.

   <details>
   <summary>Without Traefik (Caddy, nginx, Cloudflare Tunnel, …)</summary>

   Publish the port on localhost and point your proxy or tunnel at `http://127.0.0.1:8080`:

   ```yaml
   services:
     oxwire:
       image: ghcr.io/phischmi/oxwire:latest
       restart: unless-stopped
       environment:
         OXWIRE_PUBLIC_URL: https://news.example.com   # the address you open in the browser
       ports:
         - "127.0.0.1:8080:8080"
       volumes:
         - oxwire-data:/data
   volumes:
     oxwire-data:
   ```

   With Caddy, for example: `news.example.com { reverse_proxy 127.0.0.1:8080 }`. Further options can
   go into `environment` or an `env_file`, see `.env.example`.
   </details>
2. Open `https://<OXWIRE_HOST>` and set a password using the setup code from the log
   (`docker compose logs oxwire | grep -i setup`).
3. Add topics with clear descriptions (the assistant sorts by them) and your feeds – a website address
   is enough. Stories that fit no topic go to a catch-all topic ("Other", renamable).
4. Optional: under *Settings*, write your digest preferences and enable the reader API for apps.

Update with `docker compose pull && docker compose up -d`; database migrations run on start.

To try a change before it is released, set the image to `ghcr.io/phischmi/oxwire:dev` and run the
same commands. `:dev` is built from the latest push to a development branch (amd64 only) and can be
broken or contain database migrations that a release does not have yet; switch back to your usual
tag afterwards.
Forgot the password? `docker compose exec oxwire /oxwire reset-password`.

## Digests via an API

1. Create an API key in the [Claude Console](https://platform.claude.com/) and add it to `.env`:
   ```
   OXWIRE_ANTHROPIC_API_KEY=sk-ant-…
   ```
   Then recreate the container (`docker compose up -d`; a restart alone does not read `.env` again).
   The key stays in the environment; it is never stored in the database or shown in the web UI.
2. Under *Settings → Digest via API*, switch it on and enter the times, for example `07:00, 18:00`
   (in `OXWIRE_TIMEZONE`). Choose the model and the language of the digest.

At each time, oxwire takes the pending articles, sends them to Claude with your topics, preferences,
your story ratings and the last digests, and publishes the answer like a digest from MCP. If nothing is
pending, no request is made. A time that was missed (machine off) is caught up within an hour. The
dashboard shows the next run, the result of the last one and the estimated cost of the month, and
*Create now* starts a run at once.

| Model | Rough cost per digest¹ |
|---|---|
| Claude Sonnet 5.5 (default) | US$0.10 |
| Claude Opus 5.5 | US$0.20 |
| Claude Haiku 5.5 | under 1 cent |

¹ 150 articles with teasers, about 30,000 input and 4,000 output tokens, at list prices. Article texts
add up to about 20,000 input tokens.

**OpenAI-compatible APIs.** Set `OXWIRE_OPENAI_API_KEY` for OpenAI, or `OXWIRE_OPENAI_BASE_URL` for
another server, e.g. `http://ollama:11434/v1` for Ollama (no key needed) or
`https://openrouter.ai/api/v1` with a key. Under *Settings → Digest via API*, enter the model name
as the server knows it (`gpt-5-mini`, `llama3.3`, …); with both APIs configured, you choose which
one writes. oxwire asks for a strict JSON answer; for these models the dashboard shows tokens, not
cost. Local models need a large context window: 150 articles are about 30,000 tokens (up to 50,000
with article texts), while Ollama
uses a much smaller window by default. Raise it on the Ollama server (`OLLAMA_CONTEXT_LENGTH=65536`)
or lower the batch limit under *Settings*, otherwise articles are cut off. Small models also sort and
merge noticeably worse than Claude.

## Connect Claude over MCP

1. In Claude, add a custom connector with the URL `https://<OXWIRE_HOST>/mcp` and OAuth
   (no client ID needed). Approve the request on oxwire's consent page.
2. Create a scheduled task, e.g. three times a day, with the connector enabled. Example prompt:

> Create my news digest with the oxwire connector.
>
> 1. Call `get_topics`.
> 2. Call `get_pending_articles`. If `batch_id` is null, just answer "No digest: too few new articles".
> 3. Assign each article to exactly one topic by its content; `default_topic` is only a hint.
>    Merge reports about the same event from different feeds into one story with all their article ids,
>    the most relevant first. Do not repeat stories from `recent_digests` unless there is real news.
> 4. Write in English: a title naming the two or three main stories, a short overview, and for each story
>    a headline and a TL;DR of usually two or three short, factual sentences.
>    If there is an `unread_digest`, update its stories via `from_previous`. Most important story first within each topic.
> 5. Call `ack_batch` with the `batch_id` and the digest. If it is rejected, fix it and call it again.
> 6. Reply with one sentence and the `digest_url`.
> 7. If `remaining_after_batch` is greater than 0, repeat steps 2–6.

For Claude Code or other clients, either allow loopback redirects (`OXWIRE_OAUTH_ALLOW_LOOPBACK=true`) or
set a static token (`OXWIRE_MCP_TOKEN`):

```bash
claude mcp add --transport http oxwire https://<OXWIRE_HOST>/mcp --header "Authorization: Bearer <token>"
```

## Reader apps

Under *Settings → Reader apps*, pick a user name and generate a password. In the app, add a
**FreshRSS** / Google Reader account with `https://<OXWIRE_HOST>` (or `…/api/greader.php`). Feeds,
read and starred state sync both ways; a feed's default topic shows up as a folder. Digests arrive as
the feed "oxwire Digest".

## Push notifications

Under *Settings → Push notifications*, choose *Turn on for this device* and allow notifications.
Each new digest then arrives as a notification on that device; tapping it opens the digest. Several
digests from one run come as a single notification.

- **HTTPS** is required (`OXWIRE_PUBLIC_URL` with `https://`), as for any web app feature of this kind.
- **iPhone / iPad** (iOS 16.4 or later): first add oxwire to the home screen (Safari → *Share* →
  *Add to Home Screen*), open it from there and turn notifications on in its settings.
- **Android:** works in Chrome, Firefox and Samsung Internet, installed as an app or not.

oxwire signs the messages with its own key (VAPID, created on first use and kept in the database) and
encrypts them for each device, so the browser's push service (Google, Mozilla, Apple, Microsoft) only
passes on ciphertext. oxwire needs outbound HTTPS to that service. A device the push service no longer
knows is removed automatically; the settings show every device with its last delivery or error.

## Development

```bash
cargo test
OXWIRE_DATA_DIR=./data OXWIRE_LOG_FORMAT=pretty OXWIRE_UI_AUTH=proxy cargo run   # http://localhost:8080
```

UI texts live in `src/web/i18n/en.rs` and `de.rs`, one complete table (`Tr`) per language. Plain texts are
strings; texts with numbers or names are small functions, so each language handles plurals and word order its
own way. Rust code uses `lang.tr().key` or `(lang.tr().key)(&value)`, templates `{{ t.key }}`. A missing
text is a compile error. To add a language, copy `en.rs`, translate it and add a variant to `Lang` in
`src/web/i18n/mod.rs`.

CI runs `cargo fmt --check`, `cargo clippy -D warnings` and `cargo test` on every pull request and on main. A
merged version bump in `Cargo.toml` releases the container image (`:X.Y.Z`, `:X.Y`, `:latest`). Technical details
live next to the code: module docs in `src/`, configuration in `.env.example`, deployment in
`docker-compose.yml` and `Dockerfile`.

CI, branches, the Docker build and the files kept identical with the sibling repository are described in
[`CLAUDE.md`](CLAUDE.md).

## License

[GNU AGPL v3.0 or later](LICENSE). You can use, change and share oxwire freely. If you run a modified
version as a service for others, you have to offer them its source code.
