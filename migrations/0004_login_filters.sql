-- Built-in login for the web UI and keyword filter rules.

-- Browser sessions of the web UI (cookie value stored as SHA-256).
CREATE TABLE ui_sessions (
    token_hash   TEXT    PRIMARY KEY,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    user_agent   TEXT
);

-- Keyword filters. mode 'block' drops matching articles, 'keep' drops all
-- articles of the feed(s) that match none of its keep rules.
CREATE TABLE filter_rules (
    id         INTEGER PRIMARY KEY,
    feed_id    INTEGER REFERENCES feeds(id) ON DELETE CASCADE,  -- NULL = all feeds
    mode       TEXT    NOT NULL DEFAULT 'block' CHECK (mode IN ('block', 'keep')),
    field      TEXT    NOT NULL DEFAULT 'text' CHECK (field IN ('title', 'text', 'url')),
    terms      TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

-- Rule that removed an article (status 'acked', ack_reason 'manual', read).
ALTER TABLE articles ADD COLUMN filtered_by INTEGER REFERENCES filter_rules(id) ON DELETE SET NULL;
CREATE INDEX idx_articles_filtered ON articles (filtered_by) WHERE filtered_by IS NOT NULL;
