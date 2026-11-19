-- Rows a v1 database might hold; used by db::tests::fixture_database_keeps_its_rows.
INSERT INTO meta(key, value) VALUES('schema_version', '1');
INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/owner/thing', 'thing', 1795000000);
INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload)
  VALUES(1795000000, '2026-11-18', 'commit', 'git', 'abc123', 1, '{}'),
        (1795000100, '2026-11-18', 'session', 'claude', 'uuid-1', 1, '{}');
INSERT INTO chunks(entity_type, entity_id, project_id, ts, title, text)
  VALUES('session', 'claude:uuid-1', 1, 1795000100, 'Speech spike', 'tested hinglish transcription');
INSERT INTO jobs(kind, key, payload, lane, state, next_at, created_at, updated_at)
  VALUES('summarize-session', 'summarize-session:claude:uuid-1:10', '{}', 'llm', 'queued', 0, 1, 1);
