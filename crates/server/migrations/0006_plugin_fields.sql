ALTER TABLE resource_sync ADD COLUMN schema TEXT;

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
CREATE INDEX resource_item_values_num  ON resource_item_values (plugin_id, resource, field, num, item_id);
CREATE INDEX resource_item_values_text ON resource_item_values (plugin_id, resource, field, text, item_id);
CREATE INDEX resource_item_values_fold ON resource_item_values (plugin_id, resource, field, text_fold, item_id);
CREATE INDEX resource_items_title ON resource_items (plugin_id, resource, title COLLATE NOCASE, item_id);
