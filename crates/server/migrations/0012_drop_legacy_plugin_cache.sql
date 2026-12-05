DROP TABLE IF EXISTS resource_items_fts;
DROP TABLE IF EXISTS resource_item_values;
DROP TABLE IF EXISTS resource_items;
DROP TABLE IF EXISTS resource_sync;

ALTER TABLE plugin_config ADD COLUMN config_epoch INTEGER NOT NULL DEFAULT 0;
