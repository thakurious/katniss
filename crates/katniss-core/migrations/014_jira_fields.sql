-- A12.2b: everything Jira holds on a task, kept as the last snapshot read (edits are sent to Jira and read back).
ALTER TABLE jira_issues ADD COLUMN status_id TEXT;
ALTER TABLE jira_issues ADD COLUMN sprint_id INTEGER;
ALTER TABLE jira_issues ADD COLUMN sprint_name TEXT;
ALTER TABLE jira_issues ADD COLUMN sprint_state TEXT;
ALTER TABLE jira_issues ADD COLUMN sprint_start INTEGER;
ALTER TABLE jira_issues ADD COLUMN sprint_end INTEGER;
ALTER TABLE jira_issues ADD COLUMN story_points REAL;
ALTER TABLE jira_issues ADD COLUMN remaining_secs INTEGER;
ALTER TABLE jira_issues ADD COLUMN labels TEXT;
ALTER TABLE jira_issues ADD COLUMN priority TEXT;
ALTER TABLE jira_issues ADD COLUMN description TEXT;
ALTER TABLE jira_issues ADD COLUMN assignee TEXT;
ALTER TABLE jira_issues ADD COLUMN reporter TEXT;
ALTER TABLE jira_issues ADD COLUMN parent_key TEXT;
ALTER TABLE jira_issues ADD COLUMN parent_summary TEXT;
ALTER TABLE jira_issues ADD COLUMN components TEXT;
ALTER TABLE jira_issues ADD COLUMN fix_versions TEXT;
-- 1 when the sync (not the person) closed or dropped the todo, so it may reopen it when Jira does.
ALTER TABLE jira_issues ADD COLUMN closed_by_sync INTEGER NOT NULL DEFAULT 0;
CREATE INDEX jira_sprint ON jira_issues(sprint_name);
