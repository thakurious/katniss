-- Initial schema (PLAN A1.2). Times are Unix seconds unless a column says otherwise.
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE projects(id INTEGER PRIMARY KEY, key TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
  excluded INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
CREATE TABLE repos(path TEXT PRIMARY KEY, common_dir TEXT NOT NULL, project_id INTEGER REFERENCES projects,
  last_seen INTEGER);
CREATE TABLE watermarks(source TEXT, scope TEXT, value TEXT, updated_at INTEGER, PRIMARY KEY(source, scope));
CREATE TABLE features(id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL REFERENCES projects, slug TEXT NOT NULL,
  title TEXT, status TEXT /* active|merged|stale|abandoned */, summary TEXT, branches TEXT, first_ts INTEGER,
  last_ts INTEGER, note_path TEXT, UNIQUE(project_id, slug));
CREATE TABLE events(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, day TEXT NOT NULL, kind TEXT NOT NULL,
  source TEXT NOT NULL, source_ref TEXT NOT NULL, project_id INTEGER REFERENCES projects,
  feature_id INTEGER REFERENCES features, payload TEXT NOT NULL, UNIQUE(source, source_ref));
  -- kinds: commit, push, branch_create, pr_open, pr_update, pr_merge, pr_close, pr_review, pr_comment,
  -- session, meeting, todo, screenshot, terminal_fail, day_close
CREATE INDEX events_day ON events(day);
CREATE INDEX events_project_ts ON events(project_id, ts);
CREATE TABLE commits(sha TEXT PRIMARY KEY, patch_id TEXT, project_id INTEGER, repo_path TEXT, author_email TEXT,
  ts INTEGER, subject TEXT, body TEXT, files INTEGER, insertions INTEGER, deletions INTEGER, branches TEXT,
  coauthors TEXT, by_agent INTEGER NOT NULL DEFAULT 0, superseded_by TEXT);
CREATE INDEX commits_patch ON commits(patch_id);
CREATE TABLE prs(id TEXT PRIMARY KEY /* host/owner/repo#n */, project_id INTEGER, number INTEGER, title TEXT,
  body TEXT, state TEXT, author TEXT, branch TEXT, base TEXT, created_at INTEGER, merged_at INTEGER,
  closed_at INTEGER, url TEXT, additions INTEGER, deletions INTEGER, review_state TEXT, updated_at INTEGER);
CREATE TABLE sessions(id TEXT PRIMARY KEY /* tool:native-id */, tool TEXT, account TEXT, cwd TEXT,
  project_id INTEGER, branch TEXT, title TEXT, started_at INTEGER, last_at INTEGER, turns INTEGER,
  tokens INTEGER, transcript_ref TEXT, settled INTEGER NOT NULL DEFAULT 0, summary TEXT /* JSON */,
  summarized_turns INTEGER NOT NULL DEFAULT 0, feature_id INTEGER);
CREATE TABLE meetings(id TEXT PRIMARY KEY, title TEXT, started_at INTEGER, ended_at INTEGER,
  calendar_event_id TEXT, attendees TEXT, platform TEXT, state TEXT, audio_dir TEXT, language TEXT,
  notes TEXT /* JSON */, note_path TEXT, error TEXT);
CREATE TABLE segments(id INTEGER PRIMARY KEY, meeting_id TEXT REFERENCES meetings ON DELETE CASCADE,
  track TEXT /* me|them */, start_ms INTEGER, end_ms INTEGER, speaker TEXT, raw TEXT, clean TEXT);
CREATE TABLE speakers(id INTEGER PRIMARY KEY, name TEXT, voiceprint BLOB, samples INTEGER, updated_at INTEGER);
CREATE TABLE people(id INTEGER PRIMARY KEY, name TEXT, emails TEXT, handles TEXT, note_path TEXT);
CREATE TABLE todos(id INTEGER PRIMARY KEY, text TEXT NOT NULL, owner TEXT /* me|<person> */,
  status TEXT /* open|waiting|done|dropped */, due TEXT, project_id INTEGER, source_kind TEXT, source_id TEXT,
  source_ms INTEGER, created_at INTEGER, updated_at INTEGER, done_at INTEGER, dedupe_of INTEGER,
  snoozed_until INTEGER);
CREATE TABLE chunks(id INTEGER PRIMARY KEY, entity_type TEXT, entity_id TEXT, project_id INTEGER, ts INTEGER,
  title TEXT, text TEXT, hash TEXT, embed_model TEXT);
CREATE VIRTUAL TABLE chunks_fts USING fts5(title, text, content='chunks', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2');
-- Keep the external-content FTS table in step with `chunks`.
CREATE TRIGGER chunks_ai AFTER INSERT ON chunks BEGIN
  INSERT INTO chunks_fts(rowid, title, text) VALUES (new.id, new.title, new.text);
END;
CREATE TRIGGER chunks_ad AFTER DELETE ON chunks BEGIN
  INSERT INTO chunks_fts(chunks_fts, rowid, title, text) VALUES ('delete', old.id, old.title, old.text);
END;
CREATE TRIGGER chunks_au AFTER UPDATE ON chunks BEGIN
  INSERT INTO chunks_fts(chunks_fts, rowid, title, text) VALUES ('delete', old.id, old.title, old.text);
  INSERT INTO chunks_fts(rowid, title, text) VALUES (new.id, new.title, new.text);
END;
CREATE TABLE chunk_vecs(chunk_id INTEGER PRIMARY KEY REFERENCES chunks ON DELETE CASCADE, vec BLOB);
CREATE TABLE days(day TEXT PRIMARY KEY, state TEXT, draft_at INTEGER, closed_at INTEGER, amended_at INTEGER,
  daybook_hash TEXT, standup TEXT);
-- §1.4. `lane` is llm|cpu|io; `needs` is {"network","ac_or_battery_pct","idle","katniss-panel"}.
CREATE TABLE jobs(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, key TEXT UNIQUE NOT NULL, payload TEXT NOT NULL,
  lane TEXT NOT NULL, state TEXT NOT NULL /* queued|running|done|failed|dead|cancelled */,
  priority INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0, next_at INTEGER NOT NULL,
  needs TEXT NOT NULL DEFAULT '{}', created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, error TEXT);
CREATE INDEX jobs_ready ON jobs(state, lane, next_at);
CREATE TABLE llm_usage(id INTEGER PRIMARY KEY, ts INTEGER, purpose TEXT, model TEXT, input INTEGER,
  output INTEGER, provider TEXT /* claude|litellm */, duration_ms INTEGER, utilization REAL, ok INTEGER);
CREATE TABLE inbox(id INTEGER PRIMARY KEY, kind TEXT, key TEXT UNIQUE, title TEXT, body TEXT, actions TEXT,
  state TEXT /* open|done|dismissed */, created_at INTEGER, resolved_at INTEGER);
CREATE TABLE window_spans(id INTEGER PRIMARY KEY, start INTEGER, end INTEGER, app TEXT, project_id INTEGER,
  idle INTEGER NOT NULL DEFAULT 0);
CREATE TABLE glossary(term TEXT PRIMARY KEY, kind TEXT /* person|project|product|jargon */, aliases TEXT);
CREATE TABLE vault_files(katniss_id TEXT PRIMARY KEY, path TEXT, region_hashes TEXT, written_at INTEGER);
CREATE TABLE canvas_layout(project_id INTEGER, node_id TEXT, x INTEGER, y INTEGER, PRIMARY KEY(project_id,node_id));
