CREATE TABLE schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT
);
CREATE VIEW app_settings AS
SELECT substr(key, 9) AS key, value, updated_at
FROM schema_meta
WHERE key GLOB 'setting/*';
