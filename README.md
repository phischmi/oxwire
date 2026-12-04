<img src="static/logo.svg" alt="" width="72" align="right">

# oxwire

Selbst gehosteter RSS/Atom-Aggregator mit **MCP-Schnittstelle** für KI-geschriebene Nachrichten-Digests.

oxwire sammelt Artikel aus deinen Feeds und stellt sie über einen MCP-Server bereit. Die Zusammenfassung
schreibt ein KI-Assistent (z. B. Claude) in geplanten Läufen: Er holt die neuen Artikel, gliedert sie nach
deinen festen Themen und fasst gleiche Meldungen aus verschiedenen Feeds zusammen. Den fertigen Digest gibt er
strukturiert an oxwire zurück. oxwire gestaltet ihn mit den Bildern und Quellen der Artikel und stellt ihn in
der Weboberfläche, als Atom-Feed und als Feed „oxwire Digest“ in deiner Reader-App bereit.

- Ein Binary / ein Container: Web-UI, Feed-Poller und MCP-Server teilen sich eine SQLite-DB
- Artikel auch selbst lesen: in der Weboberfläche (mit Vorschaubildern) oder in Reader-Apps wie Capy Reader
  über die Google-Reader-API. Was du gelesen hast, lässt der Digest auf Wunsch weg.
- Digest als Karten mit Bildern: Schlagzeile, ein paar Sätze, Quellen. Im Chat kommt nur ein kurzer Hinweis mit Link
- Eigene Anmeldung (Passwort, Sitzungen), Filterregeln, Tastenkürzel, Feed-Suche per Website-Adresse
- Oberfläche auf Deutsch oder Englisch
- Rust (tokio, axum, sqlx, feed-rs, rmcp), UI serverseitig mit askama + htmx, kein JS-Build
- Statisches Binary (TLS über rustls/ring) in einem `scratch`-Image: ~13 MB entpackt, ~5 MB Download, läuft als Nicht-Root

---

## Inhalt

1. [So funktioniert's](#so-funktionierts)
2. [Installation auf dem NAS](#installation-auf-dem-nas)
3. [Lesen: Weboberfläche und Reader-Apps](#lesen-weboberfläche-und-reader-apps)
4. [Konfiguration](#konfiguration)
5. [Traefik](#traefik)
6. [MCP-Connector in claude.ai einbinden](#mcp-connector-in-claudeai-einbinden)
7. [Geplante Digest-Läufe](#geplante-digest-läufe)
8. [Absicherung](#absicherung)
9. [Entwicklung](#entwicklung)
10. [Architektur & Erweiterung](#architektur--erweiterung)

---

## So funktioniert's

```
Feeds ──(Poller, alle 30 Min, ETag/Last-Modified)──▶ SQLite ◀── Web-UI (Lesen, Feeds, Themen, Archiv)
                                                      ▲    ◀── Reader-Apps (Google-Reader-API)
                                                      │  MCP (Streamable HTTP, OAuth)
                                                      ▼
                                        Claude (geplanter Lauf, 3× täglich)
                                        get_topics → get_pending_articles
                                        → Digest strukturieren → ack_batch(digest)
                                        → kurzer Hinweis mit Link im Chat
```

**Batch-/Quittungs-Logik**

| Schritt | Verhalten |
|---|---|
| `get_pending_articles(limit?)` | Erzeugt einen Batch aus den ältesten offenen Artikeln (max. 150, einstellbar) und liefert eine `batch_id`. **Verändert keinen Artikelstatus.** Mehrfache Aufrufe ohne Quittung verbrauchen nichts. |
| `ack_batch(batch_id, digest)` | Speichert und veröffentlicht den Digest und markiert **genau die Artikel dieses Batches** als quittiert. Artikel, die zwischendurch neu kamen, bleiben offen. Ist der Digest unbrauchbar (keine Meldung), wird nichts quittiert. |
| erneutes `ack_batch` | Idempotent: Antwort `already_acknowledged`, nichts ändert sich. |
| unbekannter Batch | Antwort `unknown_batch` (kein Fehler). Die Artikel bleiben offen. |
| Auto-Quittierung | Artikel, die länger als X Tage (Standard 3) offen sind, werden automatisch quittiert. So staut sich nach Ausfällen nichts unbegrenzt. |
| neuer Feed | Einträge, die älter als X Tage sind, werden beim Erstimport direkt quittiert. Ein neuer Feed flutet also nicht den nächsten Digest. |

Nicht quittierte Batches verfallen nach 7 Tagen. Quittierte Artikel werden nach 90 Tagen gelöscht (einstellbar).

**Themen:** Du pflegst eine feste Themenliste (Name + Beschreibung). Ein Feed kann optional ein
*Standardthema* haben, das ist aber nur ein Hinweis für die KI. Die Zuordnung passiert pro Artikel.
„Sonstiges“ ist immer vorhanden.

---

## Installation auf dem NAS

### 1. Image

GitHub baut das Image automatisch (`.github/workflows/ci.yml`) und legt es in der GitHub Container
Registry ab, aber nur, wenn vorher alle Tests grün sind:

| Auslöser | Tags in `ghcr.io/phischmi/oxwire` |
|---|---|
| Release-Tag `vX.Y.Z` (muss zur Version in `Cargo.toml` passen) | `X.Y.Z`, `X.Y`, `latest` |
| Push auf `main` | `main`, `sha-<commit>` |
| Pull Request | nur Testbuild, nichts wird gepusht |

`docker-compose.yml` nutzt `:latest`, das NAS bekommt also nur Releases. Ein Release legst du an, indem du
die Version in `Cargo.toml` erhöhst, auf `main` mergst und auf GitHub ein Release mit dem Tag `vX.Y.Z`
erstellst (oder `git tag v0.2.0 && git push origin v0.2.0`). Zum Zurückrollen in der Compose-Datei eine
feste Version eintragen, z. B. `:0.1.0`.

Beim ersten Push ist das Paket auf GitHub eventuell privat. Dann einmal unter *Profil → Packages → oxwire →
Package settings* auf **Public** stellen, oder auf dem NAS `docker login ghcr.io` mit einem Token mit
`read:packages` ausführen.

**Selbst bauen** geht weiterhin, z. B. auf dem Mac: Das Dockerfile kompiliert nativ auf dem Build-Rechner
und cross-compiliert mit `cargo-zigbuild` auf `x86_64-unknown-linux-musl`, ohne QEMU-Emulation.

```bash
docker buildx build --platform linux/amd64 -t oxwire:latest --load .
docker save oxwire:latest | gzip | ssh nas 'gunzip | docker load'
```

Dafür in `docker-compose.yml` `image: oxwire:latest` eintragen (siehe Kommentar dort).

### 2. Starten

```bash
cp .env.example .env    # OXWIRE_HOST eintragen
docker compose up -d
docker compose logs -f oxwire
```

Daten liegen im Volume `oxwire-data` (`/data/oxwire.db`, SQLite im WAL-Modus). Für einen Bind-Mount, etwa
unter `/volume1/docker/oxwire/data`, die Hinweise in `docker-compose.yml` beachten: Der Container läuft als
UID 65532. Entweder gehört das Verzeichnis dieser UID, oder du setzt `user:` auf deinen NAS-Benutzer.

### 3. Einrichten

1. `https://<OXWIRE_HOST>/` öffnen. Beim ersten Aufruf fragt oxwire nach dem **Einrichtungscode** und einem
   Passwort für die Weboberfläche. Den Code schreibt oxwire beim Start ins Log:
   `docker compose logs oxwire | grep setup`. So kann niemand sonst eine frische Instanz übernehmen.
2. **Themen** anlegen, mit aussagekräftigen Beschreibungen. Die KI ordnet anhand dieser Beschreibungen zu.
3. **Feeds** hinzufügen (eine Website-Adresse reicht, oxwire sucht den Feed selbst) oder eine OPML-Datei importieren. OPML-Ordner, die einem Thema entsprechen, werden
   als Standardthema übernommen. Optional können fehlende Themen angelegt werden.
4. [MCP-Connector](#mcp-connector-in-claudeai-einbinden) einbinden und [geplanten Lauf](#geplante-digest-läufe) anlegen.

### Anmeldung

oxwire schützt die Weboberfläche und die OAuth-Freigabeseite selbst: ein Passwort (Argon2id), angemeldete
Browser bleiben 90 Tage nach der letzten Nutzung angemeldet (Cookie `HttpOnly`, `SameSite=Lax`, bei https
`Secure`). Nach 10 Fehlversuchen in 15 Minuten ist eine Pause fällig. Unter *Einstellungen → Anmeldung*
änderst du das Passwort (meldet andere Browser ab) oder meldest alle anderen Browser ab.

- **Passwort vergessen:** `docker compose exec oxwire /oxwire reset-password` löscht Passwort und Sitzungen.
  Beim nächsten Aufruf geht es wieder über den Einrichtungscode aus dem Log.
- **Lieber Basic-Auth am Proxy?** `OXWIRE_UI_AUTH=proxy` schaltet die eigene Anmeldung ab. Dann muss der
  Proxy die Oberfläche schützen (siehe [Traefik](#traefik)).
- MCP, Reader-API, Atom-Feed, `/healthz` und `/static/` haben ihre eigene bzw. keine Anmeldung und sind davon
  nicht betroffen.

**Umstieg von Basic-Auth (bis 0.2.x):** Image aktualisieren, Einrichtungscode aus dem Log holen, Passwort
festlegen. Danach in der Compose-Datei beim Router `oxwire-ui` die Basic-Auth-Middleware entfernen
(nur noch `crowdsec@file`) und `docker compose up -d` ausführen. Bis dahin fragt der Browser eben zweimal.

### Update

```bash
docker compose pull && docker compose up -d
```

Migrationen laufen beim Start automatisch.

---

## Lesen: Weboberfläche und Reader-Apps

**In der Weboberfläche** (Menü *Lesen*) gibt es die Ansichten *Ungelesen*, *Alle* und *Gemerkt*, filterbar nach
Feed, Thema und Digest-Status, plus Volltextsuche. Jeder Artikel zeigt sein Vorschaubild (aus `media:thumbnail`,
Bild-Enclosures oder dem ersten Bild im Text). Ein Klick öffnet die Leseansicht mit dem Volltext aus dem Feed
und markiert den Artikel als gelesen. Das Feed-HTML wird beim Abruf bereinigt (keine Skripte, Styles,
Formulare oder Event-Handler; Links öffnen ohne Referrer in einem neuen Tab).

**Gelesen-Status und Digest:** Standardmäßig bekommt die KI nur Artikel, die du noch *nicht* gelesen hast.
Markierst du einen Artikel wieder als ungelesen, kommt er zurück, solange er noch nicht quittiert ist.
Abschalten lässt sich das unter *Einstellungen → Abruf & Digest* (oder `OXWIRE_DIGEST_SKIP_READ=false`).
Umgekehrt markiert oxwire standardmäßig alles als gelesen, was ein quittierter Digest abgedeckt hat. In
Reader-Apps bleibt dann nur übrig, was noch nicht im Digest war. Auch das ist abschaltbar
(*Einstellungen → Abruf & Digest* oder `OXWIRE_DIGEST_MARKS_READ=false`); auto-quittierte und manuell
quittierte Artikel bleiben in jedem Fall ungelesen. Gemerkte Artikel werden von der Aufbewahrungsfrist
nicht gelöscht.

**Vollständige Artikel:** Viele Feeds liefern nur eine Vorschau. Mit *Einstellungen → Abruf & Digest →
Vollständige Artikel laden* (oder `OXWIRE_FULL_TEXT=true`) ruft oxwire bei neuen Artikeln die Artikelseite ab
und übernimmt den eigentlichen Text mit dem Readability-Verfahren, wie die Leseansicht in Firefox. Der Text
erscheint in der Leseansicht und in Reader-Apps. Pro Feed lässt sich das unter *Feeds → Feed bearbeiten*
abweichend auf *An* oder *Aus* stellen. Einzelheiten:
- Feeds, die schon den ganzen Text mitliefern, werden nicht zusätzlich abgerufen.
- Verarbeitet werden nur Artikel der letzten 3 Tage, höchstens 40 pro Minute. Ein neu importierter Feed
  löst also keine Abrufwelle aus.
- Bei Bezahlschranken, Cookie-Bannern, Videoseiten oder Seiten, die nur per JavaScript laden, bleibt die
  Vorschau. oxwire prüft dazu, ob der extrahierte Text länger ist und zum Titel des Artikels passt.
  Manche Seiten sperren automatische Abrufe ganz (z. B. zeit.de).
- In der Leseansicht holt **Vollständigen Artikel laden** den Text auch für einzelne Artikel nach, unabhängig
  von der Einstellung.
- Liefert ein Feed gar keine Vorschau, übernimmt der Artikel eine aus dem Text. So hat auch der Digest etwas
  zum Arbeiten. Ansonsten bekommt die KI weiter die kurze Vorschau aus dem Feed.

**Filterregeln:** Unter *Feeds → Filterregeln* blendest du Artikel nach Stichwörtern aus, für alle Feeds oder
einen bestimmten. *Ausblenden, wenn* entfernt Treffer; *Nur behalten, wenn* lässt von einem Feed nur Treffer
übrig. Geprüft wird der Titel, Titel und Teaser oder die Link-Adresse. Stichwörter trennst du mit Kommas, sie
treffen ganze Wörter ohne Rücksicht auf Groß-/Kleinschreibung; ein `*` am Anfang oder Ende erlaubt längere
Wörter (`fußball*` trifft auch „Fußballspiel“). Gefilterte Artikel kommen in keinen Digest, gelten als gelesen
(auch in Reader-Apps), werden nicht als Volltext geladen und tragen in *Alle* das Abzeichen „gefiltert“. Neue
Regeln wirken auf Wunsch auch auf vorhandene offene und ungelesene Artikel; die Trefferzahl steht in der Liste.

**Tastenkürzel:** `?` zeigt die Übersicht. In Listen: `j`/`k` blättern, `o` oder Enter öffnen, `v` Original im
neuen Tab, `m` gelesen/ungelesen, `s` merken, `n` ältere laden, `Shift+A` alle als gelesen. In der Leseansicht:
`j`/`k` älterer/neuerer Artikel, `n` nächster ungelesener, `u` oder Esc zurück, `f` vollständigen Artikel laden.
Überall: `g` und dann `h`/`a`/`s`/`f`/`d` springt zu Übersicht, Artikeln, Gemerkten, Feeds und Digests; `/` sucht.

**Reader-Apps:** oxwire spricht die Google-Reader-API im Dialekt von FreshRSS/Miniflux. Apps wie
**Capy Reader**, Reeder, NetNewsWire, FeedMe oder ReadYou nutzen oxwire dann als Sync-Server: Feeds,
Artikel, Gelesen- und Gemerkt-Status laufen in beide Richtungen; Feeds lassen sich auch in der App
hinzufügen (auch per Website-Adresse), umbenennen oder löschen. Das Standardthema eines Feeds erscheint in der App als Ordner.

1. In oxwire unter *Einstellungen → Reader-Apps* einen Benutzernamen wählen und **Aktivieren und Passwort
   erzeugen** klicken. Das Passwort wird nur einmal angezeigt; ein neues Passwort meldet alle Apps ab.
2. In Capy Reader ein Konto vom Typ **FreshRSS** (oder „Google Reader API“) anlegen:
   - URL: `https://<OXWIRE_HOST>` (Apps, die eine FreshRSS-Adresse erwarten:
     `https://<OXWIRE_HOST>/api/greader.php`, beides funktioniert)
   - Benutzername und Passwort aus Schritt 1
3. Falls dein Proxy Basic-Auth vorschaltet: `/accounts/ClientLogin`, `/reader/api/0/…` und
   `/api/greader.php/…` müssen **ohne Basic-Auth** durchgehen (Router `oxwire-reader` in der Compose-Datei);
   oxwire prüft die Anmeldung selbst.

Unterstützt: `ClientLogin`, `token`, `user-info`, `subscription/list|edit|quickadd|export`, `tag/list`,
`unread-count`, `stream/items/ids`, `stream/items/contents`, `stream/contents`, `edit-tag`,
`mark-all-as-read`. Nicht unterstützt: Labels an einzelnen Artikeln sowie `rename-tag`/`disable-tag`
(Themen pflegst du in oxwire, weil sie auch den Digest steuern).

**Auf dem Handy:** oxwire bringt ein Web-App-Manifest und App-Icons mit. Über *Zum Home-Bildschirm*
(iOS: Teilen-Menü, Android: Browsermenü) liegt es wie eine App auf dem Homescreen und öffnet ohne
Browserleiste.

**Sprache:** Der Umschalter oben rechts (DE/EN) gilt pro Browser und wird in einem Cookie gespeichert.
Ohne Cookie richtet sich oxwire nach der Browsersprache. Die Sprache des Digests bestimmt dein Prompt.

---

## Konfiguration

Alle Einstellungen laufen über Umgebungsvariablen (siehe `.env.example`). Die Werte mit ✎ sind Startwerte:
Was du in der UI unter *Einstellungen* änderst, wird in der DB gespeichert und hat Vorrang.

| Variable | Standard | Bedeutung |
|---|---|---|
| `OXWIRE_HOST` | – | Hostname (nur in Compose, für Traefik-Regeln und `OXWIRE_PUBLIC_URL`) |
| `OXWIRE_PUBLIC_URL` | `http://localhost:8080` | Öffentliche Basis-URL ohne Pfad. **Muss für OAuth exakt stimmen** (`https://…`). |
| `OXWIRE_UI_AUTH` | `password` | `password`: eigene Anmeldung; `proxy`: der Reverse-Proxy schützt die Oberfläche |
| `OXWIRE_BIND` | `0.0.0.0:8080` | Listen-Adresse |
| `OXWIRE_DATA_DIR` | `/data` | Datenverzeichnis (`oxwire.db`) |
| `OXWIRE_DATABASE_URL` | `sqlite:///data/oxwire.db` | Alternative DB-URL |
| ✎ `OXWIRE_POLL_INTERVAL_MIN` | `30` | Poll-Intervall pro Feed (fehlerhafte Feeds: exponentielles Backoff bis 24 h) |
| ✎ `OXWIRE_BATCH_LIMIT` | `150` | Max. Artikel pro Batch |
| ✎ `OXWIRE_AUTO_ACK_DAYS` | `3` | Auto-Quittierung nach X Tagen |
| ✎ `OXWIRE_TEASER_CHARS` | `500` | Teaser-Länge pro Artikel für die KI |
| ✎ `OXWIRE_RETENTION_DAYS` | `90` | Quittierte Artikel danach löschen (gemerkte bleiben) |
| ✎ `OXWIRE_STALE_ACK_HOURS` | `10` | Ab wann das Dashboard vor fehlender Quittierung warnt |
| ✎ `OXWIRE_DIGEST_SKIP_READ` | `true` | Gelesene Artikel (UI oder Reader-App) nicht an die KI geben |
| ✎ `OXWIRE_DIGEST_MARKS_READ` | `true` | Artikel eines quittierten Digests als gelesen markieren |
| ✎ `OXWIRE_FULL_TEXT` | `false` | Bei Feeds mit Vorschau den vollständigen Artikel von der Webseite laden |
| `OXWIRE_FULL_TEXT_ALLOW_PRIVATE` | `false` | Volltext auch von Adressen im lokalen Netz laden (nur für eigene, interne Seiten) |
| `OXWIRE_FEED_TIMEOUT_SECS` | `20` | HTTP-Timeout pro Feed |
| `OXWIRE_FETCH_CONCURRENCY` | `4` | Parallele Feed-Abrufe |
| `OXWIRE_MCP_TOKEN` | – | Optionales statisches Bearer-Token für `/mcp` (≥ 32 Zeichen) |
| `OXWIRE_DIGEST_FEED_TOKEN` | – | Aktiviert den Atom-Feed `/feed/<token>/digests.atom` (≥ 16 Zeichen) |
| `OXWIRE_OAUTH_REDIRECT_URIS` | claude.ai + claude.com Callback | Erlaubte OAuth-Redirect-URIs (exakt) |
| `OXWIRE_OAUTH_ALLOW_LOOPBACK` | `false` | Loopback-Redirects erlauben (Claude Code, MCP Inspector) |
| `OXWIRE_ACCESS_TOKEN_TTL_SECS` | `3600` | Gültigkeit Access-Token |
| `OXWIRE_REFRESH_TOKEN_TTL_DAYS` | `180` | Gültigkeit Refresh-Token (verlängert sich bei jeder Nutzung) |
| `OXWIRE_TIMEZONE` | `Europe/Berlin` | Zeitzone der UI |
| `OXWIRE_LOG_FORMAT` | `json` | `json` oder `pretty` |
| `RUST_LOG` | `info` | Log-Level, z. B. `info,oxwire=debug` |

Healthcheck: `GET /healthz` (prüft die DB). Im Image läuft `oxwire healthcheck` als Docker-`HEALTHCHECK`.

---

## Traefik

`docker-compose.yml` legt fünf Router auf denselben Host:

| Router | Pfade | Middlewares | Zweck |
|---|---|---|---|
| `oxwire-mcp` | `/mcp`, `/.well-known/oauth-*`, `/oauth/token`, `/oauth/register` | `crowdsec` | Wird von Claudes Backend aufgerufen, **kein Basic-Auth**. oxwire prüft das Bearer-Token selbst. |
| `oxwire-feed` | `/feed/…` | `crowdsec` | Atom-Feed für Feed-Reader (Geheimnis im Pfad) |
| `oxwire-reader` | `/accounts/ClientLogin`, `/reader/api/0/…`, `/api/greader.php/…` | `crowdsec` | Google-Reader-API für Reader-Apps; eigene Anmeldung |
| `oxwire-static` | `/static/…` | `crowdsec` | CSS, JS, Icons und Manifest (nichts Geheimes); ohne Basic-Auth, weil Homescreen-Icons oft ohne Zugangsdaten geladen werden |
| `oxwire-ui` | alles andere, inkl. `/oauth/authorize` | `crowdsec` | Web-UI und OAuth-Freigabeseite; Anmeldung über oxwire |

Mit `OXWIRE_UI_AUTH=proxy` hängst du an `oxwire-ui` zusätzlich deine Basic-Auth-Middleware. Die getrennten
Router sorgen dann dafür, dass Claude, Reader-Apps und Homescreen-Icons ohne Basic-Auth durchkommen.

Anpassen:
- Das Suffix der Middlewares (`@file` / `@docker`) an deinen Provider anpassen.
- Netzwerk `proxy` und Entrypoint `websecure` an dein Setup anpassen. Wildcard-Zertifikate greifen über `tls=true`;
  bei Bedarf `tls.certresolver` ergänzen.
- Optional kannst du den MCP-Router per `ipallowlist` auf Anthropics Egress-Netz `160.79.104.0/21` beschränken
  (auskommentiert in der Compose-Datei). Das bricht aber, wenn Anthropic die Adressen ändert, und sperrt Claude Code.
- Claude erreicht Connectoren nur über **Port 443**.

---

## MCP-Connector in claude.ai einbinden

Voraussetzung: oxwire ist unter `https://<OXWIRE_HOST>` öffentlich erreichbar, und `OXWIRE_PUBLIC_URL` stimmt exakt.

1. In claude.ai: **Einstellungen → Connectors → Eigenen Connector hinzufügen** (je nach Plan heißt der
   Menüpunkt leicht anders).
2. Name: `oxwire`, URL: **`https://<OXWIRE_HOST>/mcp`**
3. Authentifizierung: **Anmeldung (OAuth)**. Unter *OAuth-Client* die Voreinstellung lassen: „Claudes
   veröffentlichte Identität verwenden“ (Client-ID-Metadata-Dokument). „Automatisch registrieren“ (DCR)
   funktioniert ebenfalls. Client-ID oder Secret brauchst du nicht.
4. Auf **Verbinden** klicken. Es öffnet sich `https://<OXWIRE_HOST>/oauth/authorize`. Falls du im Browser
   noch nicht bei oxwire angemeldet bist, kommt erst die Anmeldung, danach die Freigabeseite → **Erlauben**.
5. Fertig. Unter *Einstellungen → MCP-Connector* in der oxwire-UI erscheint der Client und lässt sich dort
   jederzeit trennen.

Claude erneuert das Access-Token (1 h) automatisch mit dem Refresh-Token. Das Refresh-Token gilt 180 Tage und
verlängert sich bei jeder Nutzung. Geplante Läufe brauchen also keine erneute Anmeldung, solange sie mindestens
alle 180 Tage laufen.

**Claude Code / andere Clients:** Entweder `OXWIRE_OAUTH_ALLOW_LOOPBACK=true` setzen und per OAuth verbinden.
Oder ein statisches Token nutzen:

```bash
claude mcp add --transport http oxwire https://<OXWIRE_HOST>/mcp --header "Authorization: Bearer $OXWIRE_MCP_TOKEN"
```

### Die Tools

| Tool | Parameter | Rückgabe |
|---|---|---|
| `get_topics` | – | Themen mit Beschreibung, plus „Sonstiges“ |
| `get_pending_articles` | `limit?` (1–500) | `batch_id`, `batch_size`, `total_pending`, `remaining_after_batch`, `articles[]` (id, feed, default_topic, title, summary, url, image_url?, published_at), `topics[]`, `next_step` |
| `ack_batch` | `batch_id`, `digest` (siehe unten) | `status` (`acknowledged` / `already_acknowledged` / `unknown_batch`), `acked_now`, `already_acked`, `still_pending`, `digest_archived`, `digest_url`, `warnings[]`, `message` |
| `search_articles` | `query`, `days?` (14), `limit?` (20) | Volltexttreffer (SQLite FTS5) inkl. Status |

**Der Digest** ist strukturiert. Die KI liefert den Inhalt, oxwire die Gestaltung:

```json
{
  "title": "Haushaltseinigung in Berlin, Zinspause bei der EZB",
  "intro": "Ein bis drei Sätze Überblick (optional).",
  "sections": [
    { "topic": "Politik",
      "items": [
        { "headline": "Koalition einigt sich auf Haushalt 2027",
          "text": "Zwei bis vier Sätze. **Fett** und Absätze sind erlaubt.",
          "article_ids": [812, 799] } ] } ]
}
```

oxwire sortiert die Abschnitte wie deine Themenliste („Sonstiges“ zuletzt) und legt doppelte Themen zusammen.
Jede Meldung bekommt das Bild des ersten Quellartikels, der eines hat (jedes Bild nur einmal). Alle Artikel
erscheinen als Quellen. Unbekannte IDs werden ignoriert und in `warnings` genannt. Fehlt eine Überschrift,
nimmt oxwire den Titel des ersten Artikels. Gespeichert wird ein Schnappschuss: Der Digest bleibt vollständig,
auch wenn die Artikel nach der Aufbewahrungsfrist gelöscht sind.

Der Digest erscheint an drei Stellen:
- **Weboberfläche** (`/digests/<id>`): Karten mit Bild, die erste Meldung groß. Die Überschrift öffnet den
  Artikel in oxwire, die Quellen-Chips das Original.
- **Reader-App:** Feed „oxwire Digest“ über die Google-Reader-API, jeder Digest ein ungelesener Eintrag.
  Dieser Feed wird nie abgerufen und taucht nicht in der Feedliste, im OPML-Export, in der Suche oder in
  Batches auf. Löschst du einen Digest im Archiv, verschwindet auch sein Eintrag.
- **Atom-Feed** (mit `OXWIRE_DIGEST_FEED_TOKEN`).

Die Server-Instructions und die Tool-Beschreibungen erklären dem Assistenten den Ablauf. Die Antworten
enthalten Text und `structuredContent`.

---

## Geplante Digest-Läufe

Lege in Claude eine geplante Aufgabe an (z. B. 6:30, 12:30, 18:30 Uhr) und aktiviere dafür den
oxwire-Connector. Beispiel-Prompt:

> Erstelle meinen Nachrichten-Digest mit dem oxwire-Connector.
>
> 1. Rufe `get_topics` auf.
> 2. Rufe `get_pending_articles` auf. Ist `batch_id` null, gibt es nichts Neues: Antworte nur „Keine neuen Artikel“ und beende den Lauf.
> 3. Ordne jeden Artikel anhand seines Inhalts genau einem Thema zu. `default_topic` ist nur ein Hinweis. Was nirgends passt, kommt unter „Sonstiges“.
> 4. Fasse Meldungen zum selben Ereignis aus verschiedenen Feeds zu einer Meldung zusammen und gib alle ihre Artikel-IDs an, die wichtigste zuerst.
> 5. Schreibe auf Deutsch: einen Titel aus den zwei, drei wichtigsten Meldungen, einen Überblick in ein bis drei Sätzen und pro Meldung eine eigene Schlagzeile und zwei bis vier sachliche Sätze. Innerhalb eines Themas die wichtigste Meldung zuerst. Keine Links, keine Markdown-Überschriften.
> 6. Rufe `ack_batch` mit der `batch_id` und dem Digest (`title`, `intro`, `sections`) auf. Wird der Digest abgelehnt, korrigiere ihn und rufe `ack_batch` erneut auf.
> 7. Antworte mir nur mit einem Satz, dass der Digest da ist, und dem Link aus `digest_url`.
> 8. Ist `remaining_after_batch` größer als 0, wiederhole die Schritte 2–7.

Das **Dashboard** zeigt groß den Zeitpunkt der letzten Quittierung. Liegt sie länger als 10 Stunden zurück,
obwohl Artikel offen sind, wird die Karte gelb, ab 20 Stunden rot. Ein still ausgefallener Lauf fällt dir so
schnell auf. Zusätzlich siehst du dort, wann die KI zuletzt `get_pending_articles` aufgerufen hat. So erkennst
du, ob ein Lauf zwar ankommt, aber nicht quittiert.

**Atom-Feed:** Mit `OXWIRE_DIGEST_FEED_TOKEN` gibt es die letzten 30 Digests als Feed unter
`https://<OXWIRE_HOST>/feed/<token>/digests.atom`. Für Capy & Co. brauchst du ihn nicht: Dort erscheint der
Feed „oxwire Digest“ von selbst.

Digests aus älteren Versionen (Markdown) werden weiter wie bisher angezeigt.

---

## Absicherung

Bei Custom-Connectoren unterstützt claude.ai standardmäßig OAuth (DCR oder Client-ID-Metadata-Dokumente) oder
gar keine Auth. Statische Header sind nur als Beta für einzelne Organisationen verfügbar, und Tokens in der URL
sind ausdrücklich unerwünscht. oxwire bringt deshalb einen minimalen **OAuth-2.1-Server für genau einen Nutzer** mit:

- Discovery nach RFC 9728 (`/.well-known/oauth-protected-resource/mcp`) und RFC 8414. `401` mit `WWW-Authenticate: Bearer resource_metadata=…`
- Client-Registrierung per DCR (RFC 7591) oder Client-ID-Metadata-Dokument. Erlaubt sind **nur** die konfigurierten Redirect-URIs (claude.ai).
- Authorization Code + **PKCE S256** (Pflicht), Codes sind einmalig und 5 Minuten gültig
- Die **Freigabeseite liegt hinter der Anmeldung** der Weboberfläche (oder deines Proxys bei `OXWIRE_UI_AUTH=proxy`). Zusätzlich schützen ein einmaliges CSRF-Nonce, `X-Frame-Options: DENY` und eine strikte CSP.
- Tokens sind zufällig (256 Bit) und werden nur als SHA-256-Hash gespeichert. Refresh-Tokens rotieren, ein altes Refresh-Token bleibt 2 Minuten gültig (für parallele Refreshes).
- Trennen in der UI widerruft sofort alle Tokens eines Clients.
- Anmeldung der Weboberfläche: Passwort als Argon2id-Hash, Sitzungs-Cookies mit 256 Bit Zufall (gespeichert als SHA-256), `HttpOnly`, `SameSite=Lax`, bei https `Secure`. Fehlversuche werden gebremst und nach 10 in 15 Minuten gesperrt. Eine frische Instanz lässt sich nur mit dem Einrichtungscode aus dem Log in Besitz nehmen. Weiterleitungen nach dem Login gehen nur auf lokale Pfade.
- Die UI ist zusätzlich gegen Cross-Site-POSTs geschützt (`Sec-Fetch-Site`/`Origin`-Prüfung).
- Der MCP-Transport prüft den `Host`-Header (Schutz gegen DNS-Rebinding).
- Reader-API: Das Passwort wird von oxwire erzeugt (144 Bit) und nur als Hash gespeichert, ebenso die
  Sitzungstokens der Apps. Ein neues Passwort oder *Deaktivieren* meldet alle Apps sofort ab. Die API kann
  Feeds und Gelesen-Status ändern, aber keine Themen, Einstellungen, Digests oder OAuth-Clients.
- Vollständige Artikel: Die Links stammen aus fremden Feeds. oxwire ruft deshalb keine Adressen im lokalen Netz
  ab (private, Loopback- und Link-Local-Adressen, auch nach Weiterleitungen oder per DNS). Seiten sind auf
  5 MB begrenzt, das Ergebnis wird wie Feed-HTML bereinigt.
- Vorschaubilder und Bilder im Artikeltext lädt der Browser direkt von den Nachrichtenseiten
  (`referrerpolicy=no-referrer`); die CSP erlaubt dafür `img-src https:`.

---

## Entwicklung

CI (GitHub Actions) prüft jeden Push und Pull Request mit `cargo fmt --check`, `cargo clippy -D warnings`
und `cargo test`. Dependabot schlägt wöchentlich gesammelte Updates für Crates und Actions vor.

```bash
cargo test                      # alle Tests
OXWIRE_DATA_DIR=./data OXWIRE_LOG_FORMAT=pretty OXWIRE_MCP_TOKEN=$(openssl rand -hex 32) cargo run
# UI: http://localhost:8080
```

MCP lokal ausprobieren, z. B. mit dem MCP Inspector (`npx @modelcontextprotocol/inspector`), Transport
„Streamable HTTP“, URL `http://localhost:8080/mcp`, Header `Authorization: Bearer <OXWIRE_MCP_TOKEN>`.

Tests:
- `tests/batch_ack.rs`: Batch-/Ack-Logik (neue Artikel während eines offenen Batches, doppeltes Ack, unbekannter Batch, sich überschneidende Batches, Auto-Ack, Housekeeping, Provider-Hook)
- `tests/mcp_oauth.rs`: End-to-End-OAuth-Flow wie bei claude.ai und anschließende MCP-Toolaufrufe, Refresh-Rotation, Widerruf
- `tests/opml.rs`: OPML-Import (verschachtelte Ordner, Kategorien, Duplikate, ungültige URLs) und Export-Roundtrip
- `tests/poller.rs`: Abruf gegen einen lokalen Mock-Server (ETag/304, Dedup, Fehlerzähler, Backoff), Volltextsuche
- `tests/ui.rs`: Alle Seiten, Escaping, CSRF, htmx-Verhalten, Settings, Atom-Feed, Sprachwahl, Lesen/Markieren
- `tests/fulltext.rs`: Vollständige Artikel gegen eine Mock-Seite (Schalter und Feed-Einstellung, Bezahlschranke, Fehler, kein Abruf ins lokale Netz, Knopf in der Leseansicht)
- `tests/login.rs`: Einrichtung mit Code, Anmelden/Abmelden, Rücksprung, offene Maschinen-Endpunkte, htmx, Passwortwechsel, Reset
- `tests/filters.rs`: Filterregeln (vorhandene und neue Artikel, ganze Wörter, Digest, Trefferzahl, Nur-behalten pro Feed)
- `tests/digest.rs`: Strukturierter Digest (Reihenfolge, Zusammenlegen, Bilder, unbekannte IDs, Ablehnung ohne Quittung), Digest-Feed für Reader-Apps, Kartenansicht
- `tests/discover.rs`: Feed per Website-Adresse (verlinkter Feed, Auswahl bei mehreren, übliche Pfade, kein Feed)
- `tests/greader.rs`: Google-Reader-API wie bei einem App-Sync (Login, Abos, Zähler, IDs mit Paging, Inhalte, Gelesen/Gemerkt, Ordner, Abos verwalten)

---

## Architektur & Erweiterung

```
src/
├── main.rs          serve | healthcheck | reset-password, Graceful Shutdown
├── config.rs        Env-Variablen
├── db/              SQL-Zugriff (feeds, articles + FTS5, topics, digests, settings, oauth, filters, ui_sessions)
├── poller/          Scheduler-Loop, HTTP (ETag/Last-Modified/Limits), Parsing + Dedup
├── fulltext.rs      Vollständige Artikel: Seitenabruf (ohne lokales Netz) + Readability
├── digest/          DigestService (Batch/Ack/Auto-Ack/Housekeeping), doc.rs (Digest-Struktur + Darstellung), provider.rs
├── mcp.rs           rmcp-Server mit den vier Tools (zustandslos)
├── auth/            Bearer-Middleware, OAuth-Server, Anmeldung der Weboberfläche (login.rs)
├── discover.rs      Feed zu einer Website-Adresse finden
├── greader.rs       Google-Reader-API für Reader-Apps
├── opml.rs          Import/Export
└── web/             Router, Seiten, Sprachen (i18n.rs, tr.rs), Atom-Feed, Markdown-Rendering
migrations/          SQLite-Schema
templates/, static/  askama-Templates, CSS, htmx, Logo/Icons, Manifest (eingebettet ins Binary)
```

**Deduplizierung:** pro Feed über die GUID. Fehlt sie, über den normalisierten Link (ohne `utm_*` und
Fragment, http = https, ohne abschließenden Slash). Gleiche Meldungen aus *verschiedenen* Feeds bleiben bewusst
getrennt; die fasst die KI zusammen.

**Später – interner LLM-Fallback:** Die gesamte Batch-Logik steckt in `DigestService`. Ein interner Provider
implementiert `digest::provider::DigestProvider` (`generate(topics, articles) -> DigestInput`).
`provider::run_provider` erledigt den Rest: Batch erzeugen, generieren, quittieren mit `source = "internal:…"`.
Ein Scheduler könnte ihn z. B. starten, wenn die letzte Quittierung länger als X Stunden zurückliegt.
Volltext-Extraktion (für Feeds, die nur Teaser liefern) und Embeddings lassen sich als weitere Schritte im
Poller bzw. als zusätzliche Tabellen ergänzen, ohne die Batch-Logik zu berühren.
