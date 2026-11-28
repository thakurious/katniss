-- D22: time on todos. One row per stretch of work: a running timer has `ended_at` NULL (at most one at a time),
-- a finished timer has both ends, a typed entry has only `seconds`. `day` is the local day the work belongs to
-- (a timer's start day); `note` is what was done. `source` is `timer`, `manual` or later `jira` (`external_id` is the
-- Jira worklog id, so the same entry is never sent or fetched twice). `auto_stopped` says why a timer ended without
-- a click (`idle` or `sleep`), so the entry can be shown as "stopped at 14:10, you were away".
CREATE TABLE time_entries(
  id INTEGER PRIMARY KEY,
  todo_id INTEGER NOT NULL REFERENCES todos ON DELETE CASCADE,
  day TEXT NOT NULL,
  started_at INTEGER,
  ended_at INTEGER,
  seconds INTEGER NOT NULL DEFAULT 0,
  note TEXT,
  source TEXT NOT NULL DEFAULT 'manual',
  external_id TEXT,
  auto_stopped TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX time_entries_day ON time_entries(day);
CREATE INDEX time_entries_todo ON time_entries(todo_id);
CREATE UNIQUE INDEX time_one_running ON time_entries(source) WHERE source='timer' AND ended_at IS NULL;
CREATE UNIQUE INDEX time_external ON time_entries(source, external_id) WHERE external_id IS NOT NULL;
