-- Making Katniss sound like a person (stage 0 of docs/research/making-katniss-sound-human): every line she says, or
-- meant to say, with its slot, the situation and its timings, so repetition and silence are measured numbers
-- (`assistant_stats`). Kept with the conversation (`assistant.keep_days`), redacted, never in the vault or the index.
CREATE TABLE assistant_lines(
  id INTEGER PRIMARY KEY,
  conversation INTEGER NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
  turn INTEGER NOT NULL,
  at INTEGER NOT NULL,
  -- earcon | ack | step | host | partial | still | reply | question | confirm | error
  slot TEXT NOT NULL,
  text TEXT NOT NULL,
  -- Its first three words, lowercased, without punctuation (the repetition numbers compare these).
  opening TEXT NOT NULL DEFAULT '',
  -- JSON: what the daemon knew when it chose the line (follow-up, retry, terse, expected wait, …).
  situation TEXT NOT NULL DEFAULT '{}',
  -- The mood it was said in (stage 2's closed set), when one was given.
  mood TEXT,
  -- Milliseconds from the turn's key-up (or, typed, from the request): queued, first sound, end.
  queued_ms INTEGER,
  start_ms INTEGER,
  end_ms INTEGER,
  -- said | dropped (the queue's rules skipped it) | stopped (cut by barge-in or Stop) | silent (no voice: a call, no
  -- voice files)
  outcome TEXT NOT NULL,
  -- How much of it was heard before it stopped, in characters (all of it when said).
  played_chars INTEGER
);
CREATE INDEX assistant_lines_turn ON assistant_lines(conversation, turn);
-- A turn's timings as JSON: key-up time, when the reply text was known, when the turn ended, model requests, model
-- time and tokens.
ALTER TABLE assistant_turns ADD COLUMN timing TEXT NOT NULL DEFAULT '{}';
