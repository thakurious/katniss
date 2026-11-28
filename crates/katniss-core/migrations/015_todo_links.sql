-- Change with AI: commits and PRs linked to a todo. A link is made only by a change the person confirmed (↵ on the
-- exact proposal); the commit or PR itself stays in its own table, and a forgotten one leaves the link pointing at nothing.
CREATE TABLE todo_links(
  todo_id INTEGER NOT NULL REFERENCES todos ON DELETE CASCADE,
  kind TEXT NOT NULL,      -- commit | pr
  ref TEXT NOT NULL,       -- the full sha | host/owner/repo#n (prs.id)
  created_at INTEGER NOT NULL,
  PRIMARY KEY(todo_id, kind, ref)
);
