CREATE TABLE devices (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    app_version TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    last_seen_at TEXT,
    created_at TEXT NOT NULL,
    profiles TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(profiles) AND json_type(profiles) = 'array'),
    credential_hash TEXT,
    credential_created_at TEXT,
    credential_revoked_at TEXT
);
CREATE INDEX devices_owner_idx ON devices(owner_id, status);
CREATE UNIQUE INDEX devices_credential_hash
    ON devices(credential_hash)
    WHERE credential_hash IS NOT NULL;
CREATE VIEW sync_profiles AS
SELECT
    j.value ->> '$.id' AS id,
    d.id AS device_id,
    j.value ->> '$.owner_id' AS owner_id,
    j.value ->> '$.name' AS name,
    j.value ->> '$.scope_type' AS scope_type,
    j.value ->> '$.scope_id' AS scope_id,
    j.value ->> '$.direction' AS direction,
    j.value ->> '$.delete_policy' AS delete_policy,
    j.value ->> '$.conflict_policy' AS conflict_policy,
    j.value ->> '$.enabled' AS enabled,
    j.value ->> '$.created_at' AS created_at
FROM devices d, json_each(d.profiles) j;
CREATE TRIGGER unique_profile BEFORE UPDATE OF profiles, owner_id ON devices
WHEN EXISTS (
    SELECT 1
    FROM json_each(NEW.profiles) j
    WHERE j.value ->> '$.owner_id' IS NOT NEW.owner_id
       OR j.value ->> '$.id' IS NULL
)
OR EXISTS (
    SELECT 1
    FROM json_each(NEW.profiles)
    GROUP BY value ->> '$.id'
    HAVING COUNT(*) > 1
)
OR EXISTS (
    SELECT id
    FROM sync_profiles
    WHERE device_id <> NEW.id
      AND id IN (SELECT value ->> '$.id' FROM json_each(NEW.profiles))
)
BEGIN
    SELECT RAISE(ABORT, 'invalid sync profile');
END;
