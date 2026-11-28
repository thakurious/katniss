-- A17.3: conversations with Katniss, the voice assistant. Kept redacted for `assistant.keep_days` (7) so the person can
-- see what they asked (D36), then deleted; never written to the vault or the index.
CREATE TABLE assistant_conversations(
  id INTEGER PRIMARY KEY,
  started_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  -- voice | typed | cli: where the first turn came from.
  source TEXT NOT NULL,
  -- 1: a try-out, where nothing is changed or sent.
  dry_run INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE assistant_turns(
  id INTEGER PRIMARY KEY,
  conversation INTEGER NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
  -- 1, 2, … within the conversation.
  n INTEGER NOT NULL,
  at INTEGER NOT NULL,
  source TEXT NOT NULL,
  -- What was heard or typed, and what the cleanup made of it (A17.4).
  heard TEXT NOT NULL,
  understood TEXT NOT NULL,
  -- JSON array of {text, tool?} in order.
  steps TEXT NOT NULL DEFAULT '[]',
  -- Her reply: the spoken part and the screen part.
  say TEXT,
  screen TEXT,
  -- The last state: working | asking | confirm | done | error.
  state TEXT NOT NULL,
  -- JSON: the question's choices, the preview, what was done and its undo, the error.
  detail TEXT NOT NULL DEFAULT '{}',
  model_turns INTEGER,
  ms INTEGER,
  UNIQUE(conversation, n)
);
CREATE INDEX assistant_turns_at ON assistant_turns(at);
