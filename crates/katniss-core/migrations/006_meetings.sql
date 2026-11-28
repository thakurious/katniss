-- A6: what a meeting needs besides the columns of 001. `failed_step` is the step that failed (retryable),
-- `progress` is 0..1 inside the running step, `audio_deleted_at` is set when the recording was removed.
ALTER TABLE meetings ADD COLUMN failed_step TEXT;
ALTER TABLE meetings ADD COLUMN progress REAL;
ALTER TABLE meetings ADD COLUMN audio_deleted_at INTEGER;
ALTER TABLE meetings ADD COLUMN updated_at INTEGER;
CREATE INDEX meetings_started ON meetings(started_at);
CREATE INDEX segments_meeting ON segments(meeting_id, start_ms);
