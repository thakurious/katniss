-- A6.5: who spoke in a meeting. One row per voice found on the other side of the call (`idx` 0 is the one who spoke
-- most): its voice embedding (f32 little-endian), how long it spoke, and the name the person gave it (or a
-- remembered voice recognised). `speakers` (voiceprints of named people) is filled when the person names a voice.
CREATE TABLE meeting_speakers(
  meeting_id TEXT NOT NULL REFERENCES meetings ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  name TEXT,
  seconds REAL NOT NULL,
  embedding BLOB,
  PRIMARY KEY(meeting_id, idx)
);
CREATE UNIQUE INDEX IF NOT EXISTS speakers_name ON speakers(lower(name)) WHERE name IS NOT NULL;
