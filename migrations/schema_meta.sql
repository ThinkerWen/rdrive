CREATE TABLE schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    version INTEGER,
    updated_at TEXT,
    applied_at TEXT
);
CREATE UNIQUE INDEX schema_version_idx ON schema_meta(version);
CREATE VIEW app_settings AS
SELECT substr(key, 9) AS key, value, updated_at
FROM schema_meta
WHERE key GLOB 'setting/*';
