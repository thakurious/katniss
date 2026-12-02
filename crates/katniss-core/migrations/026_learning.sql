-- Her learning (D73, docs/LEARNING.md): a ledger of what the person did with her work (corrections, undos, previews declined or
-- edited, mishearings fixed, ...), the lessons distilled from it, which lessons rode on which turn, and the one-call-a-day cap of
-- the consolidation. Only events the person caused are written (`origin`), always redacted and short; nothing here is a window title,
-- a clipboard entry or a secret.
CREATE TABLE learn_events(
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  -- correction | undo | declined | edited | accepted | heard_fix | todo_verdict | jira_fix | suggestion | pattern
  kind TEXT NOT NULL,
  -- The op or part of her it is about ('' when none): 'jira_create_issue', 'slack_post_message', 'todo_extraction', ...
  capability TEXT NOT NULL DEFAULT '',
  -- What it was about, as an id: 'pending:12', 'turn:431', 'todo:88'.
  subject TEXT NOT NULL DEFAULT '',
  -- The word of the outcome that a cluster is counted by: 'priority=Low', 'Sagar->Sasha', 'dismissed'.
  outcome TEXT NOT NULL DEFAULT '',
  -- Ids and classes, JSON ({"turn": 431, "project": "p1"}); never titles or text.
  context TEXT NOT NULL DEFAULT '{}',
  -- A few redacted words that say what happened (at most 500 characters).
  detail TEXT NOT NULL DEFAULT '',
  -- 'person' is the only value that counts; anything else is refused when it is written.
  origin TEXT NOT NULL DEFAULT 'person',
  -- One event per thing that happened: running a collector twice writes nothing new.
  dedupe TEXT NOT NULL UNIQUE
);
CREATE INDEX learn_events_kind ON learn_events(kind, capability, at);
CREATE INDEX learn_events_at ON learn_events(at);

CREATE TABLE lessons(
  id INTEGER PRIMARY KEY,
  -- alias | default | style | workflow | example | extraction | arming | code
  kind TEXT NOT NULL,
  text TEXT NOT NULL,
  -- global | project:<id> | person:<id> | capability:<op>
  scope TEXT NOT NULL DEFAULT 'global',
  -- candidate (not used on a turn) | active | retired (kept, not used)
  state TEXT NOT NULL,
  -- low | medium | high (from the kind; high is never active until the person turns it on)
  risk TEXT NOT NULL,
  -- taught (the person said it) | observed (counted locally) | consolidated (the daily call)
  source TEXT NOT NULL,
  -- JSON array of learn_events ids.
  evidence TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  last_confirmed INTEGER,
  last_used INTEGER,
  uses INTEGER NOT NULL DEFAULT 0,
  -- Corrections, undos, declines and edits on turns that carried this lesson.
  corrections_since INTEGER NOT NULL DEFAULT 0,
  retired_reason TEXT,
  -- The state before it was retired (so a forget can be undone).
  prior_state TEXT,
  -- The text before the last edit (one step of undo).
  previous TEXT,
  -- JSON: a workflow's drafted skill ({name, description, steps}), an arming proposal's capability.
  payload TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX lessons_state ON lessons(state, scope);

CREATE TABLE lesson_uses(
  turn INTEGER NOT NULL,
  lesson INTEGER NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
  at INTEGER NOT NULL,
  PRIMARY KEY(turn, lesson)
);

-- The consolidation's cap: one row a day, written before the call; a day with a row is never called twice.
CREATE TABLE learn_runs(
  day TEXT PRIMARY KEY,
  at INTEGER NOT NULL,
  calls INTEGER NOT NULL DEFAULT 0,
  candidates INTEGER NOT NULL DEFAULT 0,
  error TEXT
);

-- What a preview was when it was made, kept when the person edits it before sending: the edit is the best correction there is.
ALTER TABLE pending_actions ADD COLUMN payload_original TEXT;
