-- The phone (PLAN A33, D67). Tokens are never stored, only SHA-256(token); pairing codes likewise.
CREATE TABLE phone_devices(
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  -- app | shortcut | watch (each answers on its own listener and has its own verdict scope)
  kind TEXT NOT NULL DEFAULT 'app',
  -- The Tailscale login that paired it, and the address it paired from.
  login TEXT NOT NULL DEFAULT '',
  ip TEXT NOT NULL DEFAULT '',
  token_hash TEXT NOT NULL,
  -- The token before the last rotation lives until prev_until (a dropped reply can't lock the phone out).
  prev_hash TEXT,
  prev_until INTEGER,
  token_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  last_seen INTEGER,
  last_ip TEXT NOT NULL DEFAULT '',
  -- The Web Push subscription (step 3): a secret, never logged.
  push TEXT,
  -- This phone's own choices (notify.*, away_only, quiet, push_detail), JSON.
  settings TEXT NOT NULL DEFAULT '{}',
  revoked_at INTEGER,
  -- A token that ends (the watch's, 90 days; A33.11b): NULL for a phone, which is removed, not expired.
  expires_at INTEGER
);
CREATE UNIQUE INDEX phone_devices_token ON phone_devices(token_hash);

-- One row per code the laptop made: open (waiting for a phone), claimed (a phone sent it; the laptop is asked), approved
-- (a device exists), declined, dead (five wrong tries or replaced), expired is read from expires_at.
CREATE TABLE phone_codes(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  code_hash TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  tries INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'open',
  pair_name TEXT,
  login TEXT,
  ip TEXT,
  device_id TEXT
);

-- Every phone call: who, what, how it ended. No payloads beyond the op's name and the words of its outcome.
CREATE TABLE phone_audit(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  at INTEGER NOT NULL,
  device TEXT NOT NULL,
  op TEXT NOT NULL,
  class TEXT NOT NULL,
  outcome TEXT NOT NULL,
  words TEXT NOT NULL DEFAULT ''
);
CREATE INDEX phone_audit_at ON phone_audit(at);
