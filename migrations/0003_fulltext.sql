-- Full articles for feeds that only ship teasers.

-- Per-feed override: NULL = follow the global setting, 0 = never, 1 = on.
ALTER TABLE feeds ADD COLUMN full_text INTEGER;

-- NULL = not processed yet, 1 = replaced with the extracted article,
-- 2 = feed content kept (already complete, or the page had no more text),
-- 3 = fetching or extracting failed.
ALTER TABLE articles ADD COLUMN fulltext_state INTEGER;
ALTER TABLE articles ADD COLUMN fulltext_at INTEGER;

CREATE INDEX idx_articles_fulltext_todo ON articles (first_seen_at) WHERE fulltext_state IS NULL;
