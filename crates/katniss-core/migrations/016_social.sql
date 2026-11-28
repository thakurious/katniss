-- A15 social publishing (D26, D27; LinkedIn only for now, D26 amendment 2). A post is written here, previewed as a
-- pending action (A12) and sent only after the person's ↵; each platform it goes to is a target with its own state, so
-- an interrupted upload or send resumes instead of repeating. The platform is a column everywhere, so X comes later as
-- a new target, not a new table.

-- D27: posts made from Katniss's own data use only projects marked public (picked in the social onboarding).
ALTER TABLE projects ADD COLUMN public INTEGER NOT NULL DEFAULT 0;

-- Who each profile posts as (filled from the platform after sign-in; the tokens themselves live in the keyring).
CREATE TABLE social_accounts(
  platform TEXT NOT NULL,             -- linkedin
  profile TEXT NOT NULL,              -- dev
  account_id TEXT,                    -- urn:li:person:…
  name TEXT,
  token_expires_at INTEGER,
  status TEXT NOT NULL DEFAULT 'connected',  -- connected | expired | refused
  error TEXT,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY(platform, profile)
);

CREATE TABLE posts(
  id INTEGER PRIMARY KEY,
  profile TEXT NOT NULL,
  created_by TEXT NOT NULL,           -- human | cli | agent:<name>
  mode TEXT NOT NULL,                 -- as_written | polish | prompt | feature
  brief TEXT,                         -- what the person typed (the prompt, or their own text)
  source_ref TEXT,                    -- feature:<id> for "About a feature"
  persona_version TEXT,
  state TEXT NOT NULL,                -- waiting | sending | posted | partial | failed | unknown | discarded | deleted
  action_id INTEGER,                  -- the pending action that holds the preview
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX posts_state ON posts(state, updated_at);

-- One text per platform: the model's draft (AI modes) and what is shown and sent.
CREATE TABLE post_texts(
  post_id INTEGER NOT NULL REFERENCES posts ON DELETE CASCADE,
  platform TEXT NOT NULL,
  draft TEXT,
  final TEXT NOT NULL,
  checks TEXT NOT NULL DEFAULT '[]',  -- JSON [{level: block|warn, code, message}]
  PRIMARY KEY(post_id, platform)
);

-- The files the person picked, as they were when previewed (checked again by sha256 before upload).
CREATE TABLE post_media(
  post_id INTEGER NOT NULL REFERENCES posts ON DELETE CASCADE,
  ord INTEGER NOT NULL,
  path TEXT NOT NULL,
  sha256 TEXT NOT NULL,
  bytes INTEGER NOT NULL,
  kind TEXT NOT NULL,                 -- image | video
  mime TEXT NOT NULL,
  width INTEGER,
  height INTEGER,
  duration_ms INTEGER,
  alt TEXT,
  PRIMARY KEY(post_id, ord)
);

-- queued → uploading → media_ready → sending → posted | failed | unknown (and deleted after a delete).
CREATE TABLE post_targets(
  post_id INTEGER NOT NULL REFERENCES posts ON DELETE CASCADE,
  platform TEXT NOT NULL,
  visibility TEXT NOT NULL DEFAULT 'PUBLIC',  -- LinkedIn: PUBLIC | CONNECTIONS
  state TEXT NOT NULL,
  remote_media TEXT NOT NULL DEFAULT '{}',    -- JSON {"<ord>": "<urn>"}: uploaded once, reused on a resume
  remote_id TEXT,
  url TEXT,
  generation INTEGER NOT NULL DEFAULT 0,      -- bumped by Retry / Send again: the publish job's key carries it
  sending_at INTEGER,
  posted_at INTEGER,
  error TEXT,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY(post_id, platform)
);

-- Every saved persona, by hash, so a post records which version wrote it (A15.3).
CREATE TABLE persona_versions(
  profile TEXT NOT NULL,
  hash TEXT NOT NULL,
  persona TEXT NOT NULL,
  rules TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY(profile, hash)
);
