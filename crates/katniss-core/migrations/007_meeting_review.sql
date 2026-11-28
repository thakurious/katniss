-- A6 review: what the person adds after a meeting (who was there, a description, both searchable) and whether
-- they have been through the notes and the tasks proposed from them.
ALTER TABLE meetings ADD COLUMN description TEXT;
ALTER TABLE meetings ADD COLUMN reviewed_at INTEGER;
