//! JSON Schema helpers for external types (`DateTime<Utc>`, `NaiveDate`) when the
//! `schema` feature is enabled.

use schemars::{json_schema, Schema, SchemaGenerator};

pub(crate) fn date_time(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "string",
        "format": "date-time"
    })
}

pub(crate) fn opt_date_time(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["string", "null"],
        "format": "date-time"
    })
}

pub(crate) fn opt_u32(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["integer", "null"],
        "format": "uint32",
        "minimum": 0
    })
}

pub(crate) fn opt_string(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["string", "null"]
    })
}

pub(crate) fn opt_date(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["string", "null"],
        "format": "date"
    })
}
