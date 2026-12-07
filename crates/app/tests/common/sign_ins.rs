//! The daemon's sign-ins overview for the tests of the app's sign-ins state,
//! built as the daemon sends it. Every value is made up.

use serde_json::json;
use smithagents_core::sign_ins::SignInsOverview;

/// An overview with no row, checked every `mins` minutes.
pub fn overview(mins: u32) -> SignInsOverview {
    SignInsOverview {
        interval_mins: Some(mins),
        sign_ins: vec![],
    }
}

/// The label, the folder and the account of [`one_row`]: what no log and no
/// `Debug` print may hold.
pub const PRIVATE_VALUES: [&str; 4] = [
    "Max (personal)",
    "owner@example.com",
    "Example Org",
    "/path/to/home",
];

/// An overview with Claude Code's row, signed in under the program's own
/// folder, with a label, a folder and an account.
pub fn one_row() -> SignInsOverview {
    serde_json::from_value(json!({
        "interval_mins": 15,
        "sign_ins": [{
            "id": "agents:claude_code",
            "kind": "agents",
            "program": "claude_code",
            "plugin_id": null,
            "name": "Claude Code",
            "state": "signed_in",
            "checking": false,
            "message": null,
            "checked_at": null,
            "sign_in": null,
            "sign_out": null,
            "agents": {
                "choice": "own_folder",
                "variables": [],
                "folder": "/path/to/home/claude-config",
                "label": "Max (personal)",
                "assigned_on": null,
                "auth_method": null,
                "account": {
                    "email": "owner@example.com",
                    "organization": "Example Org",
                    "subscription": "max"
                },
                "ends_at": null,
                "ends_by": null,
                "last_turn": null,
                "hold": null
            }
        }]
    }))
    .unwrap_or_else(|e| panic!("the overview is not the daemon's: {e}"))
}
