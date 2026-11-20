-- A2: collector bookkeeping and what the session collectors keep for A3 (summaries).
CREATE TABLE collector_runs(source TEXT PRIMARY KEY, last_run_at INTEGER, last_ok_at INTEGER, last_error TEXT,
  runs INTEGER NOT NULL DEFAULT 0, records INTEGER NOT NULL DEFAULT 0, errors INTEGER NOT NULL DEFAULT 0,
  last_records INTEGER, last_errors INTEGER, last_ms INTEGER, note TEXT, last_samples TEXT);
-- `partial` = the source can't be read completely (Cursor's binary tree); `meta` = JSON digest (entrypoint,
-- models, files edited, flagged commands, PR links, T3 thread, subagents).
ALTER TABLE sessions ADD COLUMN partial INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN meta TEXT;
-- Redacted prompts and answers, capped in length. `uid` is the source record id, so re-reading is a no-op.
CREATE TABLE session_turns(session_id TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE, uid TEXT NOT NULL,
  ts INTEGER, role TEXT NOT NULL /* user|assistant */, final INTEGER NOT NULL DEFAULT 0, text TEXT NOT NULL,
  PRIMARY KEY(session_id, uid));
CREATE INDEX session_turns_ts ON session_turns(session_id, ts);
-- Rewrites keep the author time, so "which copy is newest" needs the committer time.
ALTER TABLE commits ADD COLUMN committed_at INTEGER;
