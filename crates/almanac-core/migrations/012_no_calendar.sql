-- D23: Google Calendar is not part of Almanac (the meeting recorder names a call itself). The events table, the
-- meeting column that pointed at an event and the polling job go; nothing in them was ever filled on this machine.
DROP TABLE IF EXISTS calendar_events;
ALTER TABLE meetings DROP COLUMN calendar_event_id;
DELETE FROM jobs WHERE kind='calendar_sync';
