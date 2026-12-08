-- Web Push subscriptions: one row per browser/device that turned on
-- notifications for new digests.
CREATE TABLE push_subscriptions (
    id          INTEGER PRIMARY KEY,
    endpoint    TEXT NOT NULL UNIQUE,
    p256dh      TEXT NOT NULL,
    auth        TEXT NOT NULL,
    -- UI language when subscribed; used for the notification text.
    lang        TEXT NOT NULL,
    -- Device description from the user agent, e.g. "Chrome · Android".
    label       TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    last_ok_at  INTEGER,
    last_error  TEXT,
    fail_count  INTEGER NOT NULL DEFAULT 0
);
