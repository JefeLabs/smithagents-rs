-- A person's overrides of a plugin's vocabulary, as JSON (the wire's VocabularyOverrides).
-- Kept in the state database, like the plugin's settings: the cache database may be dropped.
CREATE TABLE plugin_vocabulary (
    plugin_id      TEXT PRIMARY KEY NOT NULL,
    overrides_json TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
