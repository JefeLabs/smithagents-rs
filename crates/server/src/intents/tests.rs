use super::polish::PassFailure;
use super::*;

#[test]
fn a_pass_failure_is_logged_as_its_own_error() {
    let env = PassFailure::AgentEnv(
        "the agent's environment could not be put together: GH_TOKEN (its command printed \
             nothing). See Settings, Secrets."
            .into(),
    );
    assert_eq!(env.logged(), AGENT_ENV_CLASS);
    // Another error of the agent service is logged as what it is, never
    // by the environment's class.
    let other = PassFailure::Service(ServiceError::Git(GitError::NotInstalled));
    assert_eq!(other.logged(), "git failed: git_not_installed");
    assert_eq!(
        other.user_message(1, AgentProgram::ClaudeCode),
        "polish pass 1 could not start; retry"
    );
}

#[test]
fn a_refused_pass_is_logged_by_class() {
    let refused = PassFailure::Harness(HarnessError::Refused("made-up-marker".into()));
    assert_eq!(refused.logged(), "the program refused its sign-in");
    assert!(!refused.logged().contains("made-up-marker"));
    // The person's message is fixed, with none of the program's words.
    let message = refused.user_message(1, AgentProgram::ClaudeCode);
    assert_eq!(message, "polish pass 1 failed in Claude Code; retry");
    assert!(!message.contains("made-up-marker"));
}

#[test]
fn a_held_pass_is_logged_by_class() {
    // The sentence holds the hold's time and the program's name.
    let sentence = crate::program_hold::hold_sentence(
        AgentProgram::ClaudeCode,
        smithagents_core::program::HoldReason::Failing,
    );
    let held = PassFailure::Held(sentence.clone());
    assert_eq!(held.logged(), "the program is held");
    for word in sentence.split_whitespace() {
        assert!(
            !held.logged().contains(word) || "the program is held".contains(word),
            "{word} is in the logged class"
        );
    }
    // The person's message is the sentence.
    assert_eq!(
        held.user_message(1, AgentProgram::ClaudeCode),
        format!("polish pass 1 could not start: {sentence}")
    );
}

#[test]
fn a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence() {
    // The sentence of a flag's file that is gone names that file.
    let sentence = "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, \
                        which the daemon was given with --claude-bin. Install it there, then Check again in \
                        Settings, Agent defaults.";
    let refused = PassFailure::Harness(HarnessError::ProgramUnavailable {
        program: AgentProgram::ClaudeCode,
        sentence: sentence.into(),
    });
    assert_eq!(
        refused.user_message(2, AgentProgram::ClaudeCode),
        format!("polish pass 2 could not start: {sentence}")
    );
    assert_eq!(refused.logged(), "Claude Code cannot run here");
    assert!(!refused.logged().contains("/path/to") && !refused.logged().contains("--claude-bin"));
}
