-- Several things at once (PLAN A18, D51). Tasks go on after a turn ends and survive a restart; quiet rules say when
-- she may speak unasked; news is what a task has to say, kept until it is heard (muted news is kept, not dropped).
-- Local only, redacted, never in the vault or the index.
CREATE TABLE assistant_tasks(
  id INTEGER PRIMARY KEY,
  -- watch_t3_run | watch_pr | watch_slack_reply | watch_jira | remind | draft
  kind TEXT NOT NULL,
  -- JSON {kind, id, name}: what it is about, with its spoken name ("the auth thread").
  subject TEXT NOT NULL DEFAULT '{}',
  -- JSON {conversation, turn}: where it was asked for.
  origin TEXT NOT NULL DEFAULT '{}',
  -- proposed (an armed action not yet confirmed) | active | needs_you | done | failed | cancelled | expired
  state TEXT NOT NULL DEFAULT 'active',
  -- JSON: what ends it (a status reached, a reply arrived, a time).
  condition TEXT NOT NULL DEFAULT '{}',
  -- JSON {mode: say|ask|armed, action?, fingerprint?, armed_at?}: what happens when the condition holds.
  then_do TEXT NOT NULL DEFAULT '{"mode":"ask"}',
  -- The last line said about it.
  said TEXT,
  -- The last event seen, and the ids of the events already seen (a JSON list, the newest 50): idempotence.
  last_event TEXT,
  seen TEXT NOT NULL DEFAULT '[]',
  -- A draft's lines (JSON list of strings).
  body TEXT NOT NULL DEFAULT '[]',
  -- The stream working on it now (a conversation), if any.
  stream INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  expires_at INTEGER,
  -- Snoozed: no news before this time.
  snoozed_until INTEGER
);
CREATE INDEX assistant_tasks_state ON assistant_tasks(state);

CREATE TABLE assistant_quiet(
  id INTEGER PRIMARY KEY,
  -- all | needs_you | none (NULL: this row only mutes)
  level TEXT,
  -- A kind of task (watch_t3_run, …) or a subject's words that are muted.
  mute_kind TEXT,
  mute_subject TEXT,
  until_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  ended_at INTEGER
);

CREATE TABLE assistant_news(
  id INTEGER PRIMARY KEY,
  task INTEGER REFERENCES assistant_tasks(id) ON DELETE CASCADE,
  -- needs_you | failed | done | info
  priority TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT '',
  subject TEXT NOT NULL DEFAULT '',
  -- The sentence to say, and the offer after it ("Want a PR?").
  said TEXT NOT NULL,
  offer TEXT,
  -- What the event was (dedupe: one announcement per event).
  event TEXT UNIQUE,
  -- waiting | said | island (shown, not said: a call, Do Not Disturb) | muted (a quiet rule) | dropped
  state TEXT NOT NULL DEFAULT 'waiting',
  created_at INTEGER NOT NULL,
  said_at INTEGER
);
CREATE INDEX assistant_news_state ON assistant_news(state);
