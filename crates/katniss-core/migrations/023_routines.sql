-- Routines (PLAN A26, D62): what she keeps doing on her own, by the card the person agreed. Local only, redacted,
-- never in the vault or the index.
CREATE TABLE routines(
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  -- draft | checking | live | paused | removed
  state TEXT NOT NULL DEFAULT 'draft',
  -- The card's current version and its JSON (PLAN A26.3).
  version INTEGER NOT NULL DEFAULT 1,
  card TEXT NOT NULL,
  -- The last check: the version it was run on, whether it passed, and what it found (JSON {ok, verified, problems}).
  checked_version INTEGER,
  check_ok INTEGER,
  check_result TEXT,
  -- The version the person started (their standing yes, D62 (2)).
  started_version INTEGER,
  -- Why it is paused or holding ("the day's limit", "failed three times"), and until when it holds (NULL: until resumed).
  note TEXT,
  hold_until INTEGER,
  -- Where its source was read up to (created_at of the newest row seen), and when its schedule last fired.
  cursor_at INTEGER,
  fired_at INTEGER,
  -- When its last digest was made.
  digest_at INTEGER,
  -- Live runs that failed in a row (three: it stops and says so).
  failures INTEGER NOT NULL DEFAULT 0,
  -- The tab it was drafted in.
  conversation INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  removed_at INTEGER
);
CREATE INDEX routines_state ON routines(state);

CREATE TABLE routine_versions(
  routine INTEGER NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  card TEXT NOT NULL,
  -- What changed, in words.
  why TEXT,
  at INTEGER NOT NULL,
  PRIMARY KEY(routine, version)
);

-- One model process each: live, check or rehearsal.
CREATE TABLE routine_runs(
  id INTEGER PRIMARY KEY,
  routine INTEGER NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  -- live | check | rehearsal
  mode TEXT NOT NULL,
  -- JSON: what started it ({kind: schedule, at} | {kind: source, items: n} | {kind: answer} | {kind: now}).
  trigger TEXT NOT NULL DEFAULT '{}',
  -- running | done | failed
  state TEXT NOT NULL DEFAULT 'running',
  -- The items it was given (JSON list of keys), so a failed run's items are given again.
  items TEXT NOT NULL DEFAULT '[]',
  requests INTEGER NOT NULL DEFAULT 0,
  summary TEXT,
  error TEXT,
  started_at INTEGER NOT NULL,
  ended_at INTEGER
);
CREATE INDEX routine_runs_routine ON routine_runs(routine, started_at);

-- Its log: what it saw, did, asked and why (PLAN A26.5). Questions and drafts wait here for the person.
CREATE TABLE routine_events(
  id INTEGER PRIMARY KEY,
  routine INTEGER NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
  run INTEGER,
  -- acted | drafted | handed | passed | note | asked | started | paused | resumed | stopped | error | check
  kind TEXT NOT NULL,
  -- tell (said now: they asked to hear it) | needs_you | worth_knowing | routine
  level TEXT NOT NULL DEFAULT 'routine',
  title TEXT NOT NULL,
  -- JSON {why, rule, about, detail, question, choices, would, context, action}
  detail TEXT NOT NULL DEFAULT '{}',
  -- A question or a draft: open | answered | sent | dropped. Others: NULL.
  state TEXT,
  answer TEXT,
  -- The answer reached a run.
  answer_used INTEGER NOT NULL DEFAULT 0,
  -- In a digest already.
  digested INTEGER NOT NULL DEFAULT 0,
  rehearsal INTEGER NOT NULL DEFAULT 0,
  at INTEGER NOT NULL
);
CREATE INDEX routine_events_routine ON routine_events(routine, at);
CREATE INDEX routine_events_open ON routine_events(state);

-- The source rows a routine has been given (idempotence: a row is never given to a live run twice once it succeeded).
CREATE TABLE routine_seen(
  routine INTEGER NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  -- given | done
  state TEXT NOT NULL DEFAULT 'given',
  tries INTEGER NOT NULL DEFAULT 0,
  at INTEGER NOT NULL,
  PRIMARY KEY(routine, key)
);
