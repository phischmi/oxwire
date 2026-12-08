-- Digest runs through the Claude API (see src/llm). One row per run, also
-- for runs that found nothing to do or failed, so the dashboard can show
-- the last result and the token usage of the month.
CREATE TABLE api_runs (
    id            INTEGER PRIMARY KEY,
    started_at    INTEGER NOT NULL,
    finished_at   INTEGER,
    -- 'schedule' or 'manual'
    trigger       TEXT NOT NULL,
    model         TEXT NOT NULL,
    -- 'running', 'ok', 'empty' (nothing pending) or 'error'
    status        TEXT NOT NULL,
    digests       INTEGER NOT NULL DEFAULT 0,
    -- Id of the last digest the run published.
    digest_id     INTEGER,
    input_tokens  INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    error         TEXT
);
CREATE INDEX api_runs_started ON api_runs (started_at);
