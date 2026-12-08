-- "More / less like this" on single stories of a digest. Topic and headline
-- are copied, so the feedback outlives the digest and can be handed to the
-- assistant as examples.
CREATE TABLE story_feedback (
    id          INTEGER PRIMARY KEY,
    digest_id   INTEGER NOT NULL,
    section_idx INTEGER NOT NULL,
    item_idx    INTEGER NOT NULL,
    topic       TEXT NOT NULL,
    headline    TEXT NOT NULL,
    -- 1 = more like this, -1 = less like this
    vote        INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    UNIQUE (digest_id, section_idx, item_idx)
);
CREATE INDEX story_feedback_created ON story_feedback (created_at);
