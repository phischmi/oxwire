-- Structured digests (topics → stories → source articles), rendered by oxwire.
-- `structure` holds the resolved snapshot as JSON; `content` keeps a Markdown
-- rendition. Digests written before this migration only have `content`.
ALTER TABLE digests ADD COLUMN structure TEXT;

-- 'rss' = polled feed, 'digest' = oxwire's own feed of digests for reader apps.
ALTER TABLE feeds ADD COLUMN kind TEXT NOT NULL DEFAULT 'rss';
