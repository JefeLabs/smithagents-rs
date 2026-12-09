//! The texts and rules behind the agent bar's Deliver: what a delivery says, which compare
//! pages may open, and which agents can deliver.

mod common;

use common::ui::agent;
use smithagents_app::deliver_vm::{
    can_deliver, compare_page, delivered_text, delivery_vm, DeliveryVm,
};
use smithagents_core::agent::{Agent, AgentState, DeliverAnswer, Delivery, Isolation};

const BRANCH: &str = "agent/mercury-1a2b3c4d";
/// The origin's address as the daemon stores it.
const REMOTE: &str = "https://example.invalid/octo/alpha.git";

fn container_agent(state: AgentState) -> Agent {
    Agent {
        isolation: Isolation::Container,
        state,
        ..agent("Mercury")
    }
}

fn worktree_agent(state: AgentState) -> Agent {
    Agent {
        isolation: Isolation::Worktree,
        state,
        ..agent("Venus")
    }
}

fn container_agent_delivered(commit: String, branch: &str) -> Agent {
    let at = "2026-11-24T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    Agent {
        delivery: Some(Delivery {
            commit,
            branch: branch.into(),
            remote: REMOTE.into(),
            at,
        }),
        ..container_agent(AgentState::Idle)
    }
}

fn deliver_answer(compare_url: Option<&str>, uncommitted: bool) -> DeliverAnswer {
    DeliverAnswer {
        agent: container_agent(AgentState::Idle),
        branch: BRANCH.into(),
        base: "main".into(),
        commit: "1a2b3c4d".repeat(5),
        remote: REMOTE.into(),
        compare_url: compare_url.map(str::to_owned),
        uncommitted,
    }
}

#[test]
fn the_design_s_texts_after_a_delivery() {
    assert_eq!(
        delivered_text(&"1a2b3c4d".repeat(5), BRANCH),
        "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d."
    );
    let answer = deliver_answer(
        Some("https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1"),
        true,
    );
    assert_eq!(
        delivery_vm(&answer.agent, Some(&answer)),
        Some(DeliveryVm {
            line: "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.".into(),
            compare: Some(
                "https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1"
                    .into()
            ),
            uncommitted: true
        })
    );
}

#[test]
fn an_address_the_bar_may_not_open_is_never_offered_with_a_delivery() {
    for refused in ["file:///etc/passwd", "javascript:alert(1)", "not a url", ""] {
        let answer = deliver_answer(Some(refused), false);
        let vm = delivery_vm(&answer.agent, Some(&answer))
            .unwrap_or_else(|| panic!("a delivery shows its line: {refused}"));
        assert_eq!(vm.compare, None, "{refused:?}");
        assert!(vm.line.starts_with("Delivered 1a2b3c4 "), "{refused:?}");
    }
}

#[test]
fn a_delivery_prints_neither_its_address_nor_its_branch() {
    let vm = DeliveryVm {
        line: "Delivered 1a2b3c4 to origin as agent/secret-branch.".into(),
        compare: Some("https://example.invalid/octo/private-repo/compare/x".into()),
        uncommitted: true,
    };
    let printed = format!("{vm:?}");
    assert!(!printed.contains("private-repo"), "{printed}");
    assert!(!printed.contains("secret-branch"), "{printed}");
    assert!(!printed.contains("example.invalid"), "{printed}");
    assert!(
        printed.contains("uncommitted: true"),
        "it still says something: {printed}"
    );
}

#[test]
fn only_an_http_or_https_compare_page_is_offered() {
    assert_eq!(
        compare_page(Some("http://example.invalid/c")),
        Some("http://example.invalid/c".into())
    );
    assert_eq!(
        compare_page(Some("https://example.invalid/c?expand=1")),
        Some("https://example.invalid/c?expand=1".into())
    );
    for refused in ["file:///etc/passwd", "javascript:alert(1)", "not a url", ""] {
        assert_eq!(compare_page(Some(refused)), None, "{refused}");
    }
    assert_eq!(compare_page(None), None);
}

#[test]
fn a_stored_delivery_shows_its_line_without_link_or_note() {
    let agent = container_agent_delivered("1a2b3c4d".repeat(5), BRANCH);
    assert_eq!(
        delivery_vm(&agent, None),
        Some(DeliveryVm {
            line: "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.".into(),
            compare: None,
            uncommitted: false
        })
    );
    assert_eq!(
        delivery_vm(&container_agent(AgentState::Idle), None),
        None,
        "nothing delivered, nothing shown"
    );
}

#[test]
fn deliver_is_for_an_idle_or_done_container_agent() {
    for (state, offered) in [
        (AgentState::Idle, true),
        (AgentState::Done, true),
        (AgentState::Working, false),
        (AgentState::Waiting, false),
        (AgentState::Dead, false),
    ] {
        assert_eq!(can_deliver(&container_agent(state)), offered, "{state:?}");
    }
    assert!(!can_deliver(&worktree_agent(AgentState::Idle)));
}
