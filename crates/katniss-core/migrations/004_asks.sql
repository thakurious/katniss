-- A5: every Ask kept, so Katniss can list earlier questions and answers (redacted before it is stored).
CREATE TABLE asks(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, question TEXT NOT NULL, answer TEXT NOT NULL,
  citations TEXT NOT NULL DEFAULT '[]', mode TEXT);
CREATE INDEX asks_ts ON asks(ts);
