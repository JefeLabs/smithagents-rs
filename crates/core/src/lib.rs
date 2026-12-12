pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The wire protocol between the daemon and its clients. The daemon reports
/// it in `GET /v1/health`, and a client refuses a daemon that reports another
/// number, even one of the same [`VERSION`]: every build carries the same
/// version, and a daemon outlives the app that started it, so the version
/// alone cannot tell a daemon built from other code.
///
/// Raise it by one, by hand, with any change after which a peer built before
/// the change and a peer built after it no longer understand each other: a
/// route or event type the other side relies on, a new variant of an enum on
/// the wire, a field that is no longer optional, a changed meaning. A field
/// the older side can ignore or default does not need it.
///
/// 6: the agent's environment (`[agent_env]` of `secrets.toml` in the
/// secrets overview and the check request). 7: an intent's origin in two
/// kinds (a feedback submission or a plugin record), and an agent started
/// from a local branch (`base` on `POST /v1/agents`). Two branches each
/// raised 5 to 6, so git merged the line as one edit and left 6: when two
/// branches meet, the number is one more than the higher of theirs.
/// 8: plugin actions: their routes, a plugin's actions in its status and
/// the catalog, and the event action_run_updated. 8 also covers what the
/// plan "mise when it is missing" changed while the number was 7: the
/// answer of the install route (`InstallAnswer`) and `GET …/install`.
/// 9: agent programs: a program's status and its check (GET /v1/programs,
/// POST /v1/programs/check), the event programs_updated, an agent's and an
/// intent's program (program on POST /v1/agents, PUT /v1/intents/{id}/program).
/// 10: monitors and alerts: their routes, the catalog's monitors and the
/// events alert_raised, alert_recovered and monitor_updated.
/// 11: sign-ins: GET /v1/sign-ins, POST /v1/sign-ins/check, PUT
/// /v1/sign-ins/settings and the event sign_ins_updated.
/// 12: agent isolation: the agent defaults' isolation; an agent's isolation
/// and delivery; container_engine in the programs status; container_git in
/// the secrets overview; Deliver and its answer; the close's body; isolation
/// on a new agent.
/// 13: sign-in assignment, on top of 12's container agent: PUT
/// /v1/sign-ins/agents/{program}, POST /v1/sign-ins/agents/{program}/sign-out,
/// and a program hold's reasons account_on_hold, organization, signed_out,
/// other_sign_in and gone.
/// 14: a plugin's vocabulary overrides (GET and PUT
/// /v1/plugins/{id}/vocabulary) and a record's links to agents and intents
/// (GET /v1/plugins/{id}/resources/{kind}/links); a resource's `fields` now
/// change at a change of the daemon's overrides, after which a client reads
/// the status route again.
/// 15: agent sandboxes: the agent defaults' sandbox (its default, Strands
/// Box's settings, the secrets' routes); an agent's sandbox; sandboxes in the
/// programs status; sandbox on a new agent; an agent's sandbox records (GET
/// /v1/agents/{id}/sandbox-records and …/{record}).
/// 16: the agent image's build: POST /v1/container-image/build and the error image_building.
/// 17: hosts through plugins: the role clone_url; a plugin's category host and
/// git_hosts in its status; git_hosts in a secret's status; a repository's host
/// (GET /v1/repos/hosts); an agent's pull request, drafted (with whether its
/// action offers a draft) and started (GET and POST
/// /v1/agents/{id}/pull-request); a clone from a host (POST /v1/repos: the
/// choice clone and clone_from); Deliver's compare_url from the holding plugin's
/// compare page.
/// 18: a message's mode: mode (ask, plan or agent) on the message and chat
/// bodies and on a chat message; modes in the programs status; and the
/// refusals 400 mode_unsupported and 409 mode_unavailable. An older daemon
/// would run Ask and Plan as Agent.
pub const PROTOCOL: u32 = 18;

include!(concat!(env!("OUT_DIR"), "/wire_schema_hash.rs"));

#[cfg(feature = "schema")]
pub(crate) mod schema_helpers;

pub mod action;
pub mod agent;
pub mod daemon;
pub mod event;
pub mod feedback;
pub mod hosts;
pub mod icon;
pub mod ids;
pub mod intent;
pub mod limits;
pub mod monitor;
pub mod overrides;
pub mod palette;
pub mod plugin;
pub mod program;
pub mod sandbox;
pub mod secrets;
pub mod sign_ins;
/// The one rule for the characters a plugin's text may not show
/// ([`text::hidden`]) and the line such a text is shown as ([`text::line`]),
/// from the plugin contract, so the daemon and the app clean by one rule.
pub use smithagents_plugin_protocol::text;
