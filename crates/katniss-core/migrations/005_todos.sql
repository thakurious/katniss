-- A7: our own tracker (D19 amendment). `jira` is an alias, never the identity; `source_label` is the words
-- the Katniss row shows ("from Weekly sync"). Status adds `suggested` (offered from a session's follow-ups,
-- waiting for the human's yes) next to open|waiting|done|dropped.
ALTER TABLE todos ADD COLUMN jira TEXT;
ALTER TABLE todos ADD COLUMN notes TEXT;
ALTER TABLE todos ADD COLUMN source_label TEXT;
CREATE INDEX todos_status ON todos(status, due);
CREATE UNIQUE INDEX todos_source ON todos(source_kind, source_id) WHERE source_id IS NOT NULL AND source_kind IN ('session','meeting','jira','slack','gmail');
