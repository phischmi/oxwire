-- Recurring blocks (ads, "follow us" bars, donation appeals) that a feed
-- appends to every entry are detected and removed (see src/boilerplate.rs).

-- Per feed: switch (on by default) and the fingerprints currently treated
-- as recurring (space-separated).
ALTER TABLE feeds ADD COLUMN strip_boilerplate INTEGER NOT NULL DEFAULT 1;
ALTER TABLE feeds ADD COLUMN boilerplate_hashes TEXT;

-- Per article: fingerprints of the blocks of the content as it arrived
-- (NULL = not analysed yet) and the blocks that were removed.
ALTER TABLE articles ADD COLUMN block_hashes TEXT;
ALTER TABLE articles ADD COLUMN boilerplate_html TEXT;
CREATE INDEX idx_articles_block_hashes_todo ON articles (id) WHERE block_hashes IS NULL;
