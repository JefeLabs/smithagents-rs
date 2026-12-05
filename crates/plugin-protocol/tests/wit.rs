//! The WIT worlds a WebAssembly plugin is built against.

/// The contract-1 part of `plugin.wit`, as contract-1 plugins were built
/// against it (8b11517): the file's first 30 lines, which contract 2 only
/// adds to.
const CONTRACT_1: &str = r#"package smithagents:plugin@1.0.0;

interface types {
  enum log-level { debug, info, warn, error }
  enum http-method { get, head, post, put, patch, delete }
  variant auth {
    bearer(string),
    basic(tuple<string, string>),
    header(tuple<string, string>),
  }
  record http-request { method: http-method, url: string, headers: list<tuple<string, string>>, body: option<list<u8>>, auth: option<auth> }
  record http-response { status: u16, headers: list<tuple<string, string>>, body: list<u8> }
  variant http-error { denied(string), secret-missing(string), timeout, too-large, transport(string) }
  record item { id: string, title: string, url: option<string>, updated-at: option<string>, version: option<string>, fields: string }
  record sync-request { %resource: string, cursor: option<string>, settings: string }
  record sync-page { upserts: list<item>, deletes: list<string>, next-cursor: option<string>, done: bool, snapshot-complete: bool }
  variant plugin-error { auth(string), rate-limited(tuple<u32, string>), settings(string), http(string), other(string) }
}

interface host {
  use types.{http-request as request, http-response, http-error, log-level};
  http-request: func(req: request) -> result<http-response, http-error>;
  log: func(level: log-level, message: string);
}

world plugin {
  import host;
  use types.{sync-request, sync-page, plugin-error};
  export sync: func(req: sync-request) -> result<sync-page, plugin-error>;
}
"#;

#[test]
fn the_contract_1_world_is_unchanged() {
    assert!(include_str!("../../plugin-sdk/wit/plugin.wit").starts_with(CONTRACT_1));
}
