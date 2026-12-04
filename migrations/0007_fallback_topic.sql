-- The catch-all topic can be renamed now (settings key "fallback_topic",
-- default "Other"). Existing installations keep the name used so far.
INSERT OR IGNORE INTO settings (key, value)
SELECT 'fallback_topic', 'Sonstiges'
WHERE EXISTS (SELECT 1 FROM feeds) OR EXISTS (SELECT 1 FROM topics) OR EXISTS (SELECT 1 FROM digests);
