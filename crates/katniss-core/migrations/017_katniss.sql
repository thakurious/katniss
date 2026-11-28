-- D47: Almanac is Katniss. The vault's note identity column takes the new name (the frontmatter key becomes
-- `katniss_id`; notes written before still carry `almanac_id` and are read by either).
ALTER TABLE vault_files RENAME COLUMN almanac_id TO katniss_id;
