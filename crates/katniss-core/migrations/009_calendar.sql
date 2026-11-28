-- A6.10: Google Calendar events for today and tomorrow (read-only), polled every 10 minutes. A meeting that starts
-- inside one takes its title; the guests' display names are offered, never saved, when the person adds names.
CREATE TABLE calendar_events(
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  start_at INTEGER NOT NULL,
  end_at INTEGER NOT NULL,
  attendees TEXT,           -- JSON [{name, email, self, response}]
  link TEXT,
  updated_at INTEGER NOT NULL
);
CREATE INDEX calendar_events_start ON calendar_events(start_at);
