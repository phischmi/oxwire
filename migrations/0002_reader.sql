-- Reading in the UI and syncing with feed readers (Google Reader API).

-- Sanitised article HTML for the reading view and reader apps.
ALTER TABLE articles ADD COLUMN content_html TEXT;
-- Preview image (media:thumbnail, enclosure or first <img>).
ALTER TABLE articles ADD COLUMN image_url TEXT;
-- Read / starred state (unix seconds, NULL = unread / not starred).
ALTER TABLE articles ADD COLUMN read_at INTEGER;
ALTER TABLE articles ADD COLUMN starred_at INTEGER;

CREATE INDEX idx_articles_unread  ON articles (first_seen_at) WHERE read_at IS NULL;
CREATE INDEX idx_articles_starred ON articles (starred_at)    WHERE starred_at IS NOT NULL;
CREATE INDEX idx_articles_feed    ON articles (feed_id, first_seen_at);

-- Long-lived tokens issued by /accounts/ClientLogin (stored as SHA-256).
CREATE TABLE greader_tokens (
    token_hash   TEXT    PRIMARY KEY,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
);
