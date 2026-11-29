-- Her console (PLAN A21.3, D55): a turn keeps what it showed, as blocks built from that turn's tool results (redacted,
-- capped), so a tab reopened from history draws the same card without a model call.
ALTER TABLE assistant_turns ADD COLUMN show TEXT NOT NULL DEFAULT '[]';
