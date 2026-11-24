-- A6 review: when the person saved who was there and a note (the review is complete once that is done and every
-- proposed task has been added or discarded).
ALTER TABLE meetings ADD COLUMN details_at INTEGER;
-- Meetings the person already filled in (names or a note) count as saved, and as reviewed when no proposed task waits.
UPDATE meetings SET details_at = COALESCE(updated_at, 0)
  WHERE (attendees IS NOT NULL AND attendees NOT IN ('[]', '')) OR (description IS NOT NULL AND trim(description) <> '');
UPDATE meetings SET reviewed_at = COALESCE(updated_at, 0)
  WHERE state = 'done' AND details_at IS NOT NULL AND reviewed_at IS NULL
    AND NOT EXISTS (SELECT 1 FROM todos t WHERE t.source_kind = 'meeting' AND t.source_id LIKE meetings.id || ':%' AND t.status = 'suggested');
