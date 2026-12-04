-- Preview images taken from the article page (og:image) for entries whose
-- feed ships none. NULL = not looked up yet, 1 = found, 2 = none found or
-- failed, 3 = rejected (the same picture on every page, e.g. a site logo).
ALTER TABLE articles ADD COLUMN image_lookup INTEGER;

CREATE INDEX idx_articles_image_todo ON articles (first_seen_at)
    WHERE image_url IS NULL AND image_lookup IS NULL;
