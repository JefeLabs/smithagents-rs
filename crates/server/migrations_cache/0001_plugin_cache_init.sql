CREATE TABLE resource_sync (
    plugin_id TEXT NOT NULL,
    resource TEXT NOT NULL,
    cursor TEXT,
    last_run_at TEXT,
    last_ok_at TEXT,
    last_error TEXT,
    next_due_at TEXT,
    failures INTEGER NOT NULL DEFAULT 0,
    listing_id TEXT,
    listing_from_start INTEGER NOT NULL DEFAULT 0,
    schema TEXT,
    config_epoch INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (plugin_id, resource)
);

CREATE TABLE resource_items (
    plugin_id TEXT NOT NULL,
    resource TEXT NOT NULL,
    item_id TEXT NOT NULL,
    title TEXT NOT NULL,
    url TEXT,
    source_updated_at TEXT,
    version TEXT,
    fields_json TEXT NOT NULL,
    synced_at TEXT NOT NULL,
    run_id TEXT NOT NULL,
    PRIMARY KEY (plugin_id, resource, item_id)
);

CREATE INDEX resource_items_list
    ON resource_items (plugin_id, resource, source_updated_at DESC, item_id);
CREATE INDEX resource_items_title
    ON resource_items (plugin_id, resource, title COLLATE NOCASE, item_id);
CREATE INDEX resource_items_run
    ON resource_items (plugin_id, resource, run_id, item_id);

CREATE TABLE resource_item_values (
    plugin_id TEXT NOT NULL,
    resource  TEXT NOT NULL,
    item_id   TEXT NOT NULL,
    field     TEXT NOT NULL,
    ord       INTEGER NOT NULL DEFAULT 0,
    num       REAL,
    text      TEXT,
    text_fold TEXT,
    PRIMARY KEY (plugin_id, resource, item_id, field, ord)
);

CREATE INDEX resource_item_values_num
    ON resource_item_values (plugin_id, resource, field, num, item_id);
CREATE INDEX resource_item_values_text
    ON resource_item_values (plugin_id, resource, field, text, item_id);
CREATE INDEX resource_item_values_fold
    ON resource_item_values (plugin_id, resource, field, text_fold, item_id);

CREATE VIRTUAL TABLE resource_items_fts USING fts5(
    title,
    content = 'resource_items',
    content_rowid = 'rowid',
    tokenize = 'trigram'
);

CREATE TRIGGER resource_items_fts_ai AFTER INSERT ON resource_items BEGIN
    INSERT INTO resource_items_fts(rowid, title) VALUES (new.rowid, new.title);
END;

CREATE TRIGGER resource_items_fts_ad AFTER DELETE ON resource_items BEGIN
    INSERT INTO resource_items_fts(resource_items_fts, rowid, title)
    VALUES ('delete', old.rowid, old.title);
END;

CREATE TRIGGER resource_items_fts_au AFTER UPDATE OF title ON resource_items BEGIN
    INSERT INTO resource_items_fts(resource_items_fts, rowid, title)
    VALUES ('delete', old.rowid, old.title);
    INSERT INTO resource_items_fts(rowid, title) VALUES (new.rowid, new.title);
END;
