-- The director (PLAN A22, D56): one session a day in which the model directs; topics are its tabs; her memory.

-- A session: one model process's conversation for a day, saved so a restart resumes it (`--resume`, spike S4).
CREATE TABLE assistant_sessions(
  id INTEGER PRIMARY KEY,
  -- The day it belongs to (`general.day_starts_at`).
  day TEXT NOT NULL,
  -- Its own conversation row: the tag her tool calls carry (never a tab).
  conversation INTEGER NOT NULL,
  -- The model process's session id.
  claude_session TEXT NOT NULL,
  started_at INTEGER NOT NULL,
  ended_at INTEGER,
  -- day | compacted | failed
  ended_why TEXT,
  -- What she wrote to carry over when it was compacted (redacted); the next session starts from it.
  carry TEXT,
  -- The last request's context size, and the requests made in it.
  context_tokens INTEGER NOT NULL DEFAULT 0,
  requests INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX assistant_sessions_day ON assistant_sessions(day);

-- A topic: a named thread of the day's conversation, shown as a tab; its turns are its conversation's turns.
CREATE TABLE assistant_topics(
  conversation INTEGER PRIMARY KEY REFERENCES assistant_conversations(id) ON DELETE CASCADE,
  day TEXT NOT NULL,
  title TEXT NOT NULL,
  opened_at INTEGER NOT NULL,
  closed_at INTEGER
);
CREATE INDEX assistant_topics_day ON assistant_topics(day);

-- What she was told to remember (A22.7): corrections become aliases, "always …" preferences, and facts. Shown and
-- editable in Settings; given whole in her prompt; kept until forgotten.
CREATE TABLE assistant_memory(
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL CHECK(kind IN ('alias', 'preference', 'fact')),
  text TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
