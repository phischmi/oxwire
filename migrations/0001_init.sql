-- oxwire initial schema. All timestamps are unix seconds (UTC).

CREATE TABLE topics (
    id          INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    description TEXT    NOT NULL DEFAULT '',
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
);

CREATE TABLE feeds (
    id               INTEGER PRIMARY KEY,
    url              TEXT    NOT NULL UNIQUE,
    title            TEXT    NOT NULL DEFAULT '',   -- title as delivered by the feed
    custom_title     TEXT,                          -- user override
    site_url         TEXT,
    default_topic_id INTEGER REFERENCES topics(id) ON DELETE SET NULL,
    enabled          INTEGER NOT NULL DEFAULT 1,
    etag             TEXT,
    last_modified    TEXT,
    last_fetched_at  INTEGER,
    last_success_at  INTEGER,
    error_count      INTEGER NOT NULL DEFAULT 0,
    last_error       TEXT,
    created_at       INTEGER NOT NULL
);

CREATE TABLE articles (
    id             INTEGER PRIMARY KEY,
    feed_id        INTEGER NOT NULL REFERENCES feeds(id) ON DELETE CASCADE,
    dedup_key      TEXT    NOT NULL,
    guid           TEXT,
    url            TEXT,
    title          TEXT    NOT NULL DEFAULT '',
    summary        TEXT    NOT NULL DEFAULT '',
    author         TEXT,
    published_at   INTEGER,
    first_seen_at  INTEGER NOT NULL,
    status         TEXT    NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'acked')),
    acked_at       INTEGER,
    ack_reason     TEXT CHECK (ack_reason IN ('batch', 'auto_expired', 'initial_import', 'manual')),
    acked_batch_id TEXT,
    UNIQUE (feed_id, dedup_key)
);
CREATE INDEX idx_articles_pending   ON articles (status, first_seen_at, id);
CREATE INDEX idx_articles_published ON articles (published_at);
CREATE INDEX idx_articles_seen      ON articles (first_seen_at);

CREATE VIRTUAL TABLE articles_fts USING fts5 (
    title, summary,
    content = 'articles', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER articles_fts_ai AFTER INSERT ON articles BEGIN
    INSERT INTO articles_fts (rowid, title, summary) VALUES (new.id, new.title, new.summary);
END;
CREATE TRIGGER articles_fts_ad AFTER DELETE ON articles BEGIN
    INSERT INTO articles_fts (articles_fts, rowid, title, summary) VALUES ('delete', old.id, old.title, old.summary);
END;
CREATE TRIGGER articles_fts_au AFTER UPDATE OF title, summary ON articles BEGIN
    INSERT INTO articles_fts (articles_fts, rowid, title, summary) VALUES ('delete', old.id, old.title, old.summary);
    INSERT INTO articles_fts (rowid, title, summary) VALUES (new.id, new.title, new.summary);
END;

CREATE TABLE digests (
    id            INTEGER PRIMARY KEY,
    created_at    INTEGER NOT NULL,
    batch_id      TEXT,
    source        TEXT    NOT NULL DEFAULT 'mcp',   -- 'mcp' | later e.g. 'internal:gemini'
    article_count INTEGER NOT NULL DEFAULT 0,
    content       TEXT    NOT NULL
);
CREATE INDEX idx_digests_created ON digests (created_at);

CREATE TABLE batches (
    id            TEXT    PRIMARY KEY,
    created_at    INTEGER NOT NULL,
    article_count INTEGER NOT NULL,
    acked_at      INTEGER,
    acked_count   INTEGER,
    digest_id     INTEGER REFERENCES digests(id) ON DELETE SET NULL
);
CREATE INDEX idx_batches_acked ON batches (acked_at);

CREATE TABLE batch_articles (
    batch_id   TEXT    NOT NULL REFERENCES batches(id)  ON DELETE CASCADE,
    article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
    PRIMARY KEY (batch_id, article_id)
) WITHOUT ROWID;
CREATE INDEX idx_batch_articles_article ON batch_articles (article_id);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE oauth_clients (
    client_id          TEXT    PRIMARY KEY,
    client_name        TEXT,
    redirect_uris      TEXT    NOT NULL,          -- JSON array
    kind               TEXT    NOT NULL,          -- 'dcr' | 'cimd'
    client_secret_hash TEXT,
    created_at         INTEGER NOT NULL
);

CREATE TABLE oauth_codes (
    code_hash      TEXT    PRIMARY KEY,
    client_id      TEXT    NOT NULL,
    redirect_uri   TEXT    NOT NULL,
    code_challenge TEXT    NOT NULL,
    scope          TEXT,
    expires_at     INTEGER NOT NULL
);

CREATE TABLE oauth_tokens (
    token_hash   TEXT    PRIMARY KEY,
    kind         TEXT    NOT NULL CHECK (kind IN ('access', 'refresh')),
    client_id    TEXT    NOT NULL,
    scope        TEXT,
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    rotated_at   INTEGER,
    revoked_at   INTEGER
);
CREATE INDEX idx_oauth_tokens_client ON oauth_tokens (client_id);
