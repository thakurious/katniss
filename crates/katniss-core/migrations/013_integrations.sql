-- A12: Jira, Slack and Gmail (D19, D24). Nothing here is filled until the human enables an integration and
-- picks what it may read.

-- What the human chose to read: Slack conversations (`channel`, `person`), Gmail labels (`label`).
CREATE TABLE selections(
  integration TEXT NOT NULL, kind TEXT NOT NULL, ref TEXT NOT NULL, label TEXT, extra TEXT,
  created_at INTEGER NOT NULL, PRIMARY KEY(integration, kind, ref));

-- Where each source was read up to: a Slack conversation's newest `ts`, a Gmail label's newest mail, Jira's last sync.
CREATE TABLE sync_marks(
  integration TEXT NOT NULL, ref TEXT NOT NULL, mark TEXT, ok_at INTEGER, error TEXT,
  PRIMARY KEY(integration, ref));

-- Every write to an outside service waits here, as exactly the text that will be sent, until the human presses ↵.
-- `created_by` is `katniss-panel`, `katniss` (a rule) or `agent:<name>` (through Katniss's MCP, later): an agent can only
-- ever create a pending action, never send one.
CREATE TABLE pending_actions(
  id INTEGER PRIMARY KEY, integration TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, preview TEXT NOT NULL,
  payload TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'pending', error TEXT, created_by TEXT NOT NULL DEFAULT 'katniss-panel',
  todo_id INTEGER, dedupe TEXT UNIQUE, created_at INTEGER NOT NULL, resolved_at INTEGER, result TEXT);
CREATE INDEX pending_state ON pending_actions(state);

-- The Jira issues the selection finds, kept for the todos, the Daybook and (A8) the tools.
CREATE TABLE jira_issues(
  key TEXT PRIMARY KEY, summary TEXT NOT NULL, status TEXT, status_category TEXT, issue_type TEXT, project TEXT,
  assignee_me INTEGER NOT NULL DEFAULT 0, in_queue INTEGER NOT NULL DEFAULT 0, due TEXT, estimate_secs INTEGER,
  spent_secs INTEGER, url TEXT, updated_ts INTEGER, seen_at INTEGER NOT NULL, todo_id INTEGER);

CREATE TABLE slack_messages(
  channel_id TEXT NOT NULL, ts TEXT NOT NULL, ts_s INTEGER NOT NULL, thread_ts TEXT, channel_name TEXT,
  channel_kind TEXT, user_id TEXT, user_name TEXT, text TEXT NOT NULL, permalink TEXT, mine INTEGER NOT NULL DEFAULT 0,
  mentions_me INTEGER NOT NULL DEFAULT 0, reply_count INTEGER, verdict TEXT, classified_at INTEGER,
  created_at INTEGER NOT NULL, PRIMARY KEY(channel_id, ts));
CREATE INDEX slack_day ON slack_messages(ts_s);

CREATE TABLE gmail_messages(
  id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, ts INTEGER NOT NULL, from_addr TEXT, from_name TEXT, to_addrs TEXT,
  subject TEXT, snippet TEXT, body TEXT, labels TEXT, sent INTEGER NOT NULL DEFAULT 0, bulk INTEGER NOT NULL DEFAULT 0,
  verdict TEXT, reason TEXT, asks_me INTEGER, notified_at INTEGER, classified_at INTEGER, url TEXT,
  created_at INTEGER NOT NULL);
CREATE INDEX gmail_ts ON gmail_messages(ts);
CREATE INDEX gmail_thread ON gmail_messages(thread_id);

-- A day's Slack or Email paragraph written by the model, with the hash of the rows it was written from.
CREATE TABLE digests(
  day TEXT NOT NULL, kind TEXT NOT NULL, input_hash TEXT NOT NULL, body TEXT NOT NULL, created_at INTEGER NOT NULL,
  PRIMARY KEY(day, kind));
