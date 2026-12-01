-- Web Push (PLAN A33.7): what was pushed to which phone, so an item is never pushed twice, a restart included. The key is the
-- item's own id (the one `GET /v1/item/<id>` takes: q12, p3, n7, ...), or `digest:<n>` for a digest. Nothing of the message is kept.
CREATE TABLE phone_push(
  event TEXT NOT NULL,
  device TEXT NOT NULL,
  kind TEXT NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY(event, device)
);
CREATE INDEX phone_push_at ON phone_push(at);
