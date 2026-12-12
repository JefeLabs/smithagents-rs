//! The rules of a program's hold. Pure: no clock, no store, no tasks, no
//! logging. Every function takes `now`, so the design's table is tested with
//! explicit instants; `ProgramService` owns the state, the store and the timer.

use std::fmt;

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::limits::PlanStatus;
use smithagents_core::program::HoldReason;

use crate::engine::container::is_engine_failure;
use crate::harness::{HarnessEvent, KeySource, Refusal, SignInReading};
use crate::limits::rules::believed_reset_at;
use crate::sign_ins::turn::{TurnEnded, TurnRefusal, TurnSignal};

/// The first back-off, in minutes.
pub const BACKOFF_FIRST_MINS: u32 = 15;
/// The longest back-off, in minutes: four hours.
pub const BACKOFF_MAX_MINS: u32 = 240;
/// How many runs in a row that fail before they began hold a program.
pub const FAILS_TO_HOLD: u8 = 2;

/// 15, 30, 60, 120, 240, 240, …: twice the last, at most four hours.
pub fn next_backoff(last_mins: u32) -> u32 {
    last_mins.saturating_mul(2).min(BACKOFF_MAX_MINS)
}

fn minutes(mins: u32) -> TimeDelta {
    TimeDelta::minutes(i64::from(mins))
}

/// How a run of a program ended, as the hold reads it (Decision 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// The run did its work (or printed text or used a tool before it failed).
    Answered,
    /// Failed with a `rejected` plan reading; `resets_at` as the program wrote it.
    Limit { resets_at: Option<DateTime<Utc>> },
    /// The program refused its sign-in.
    Refused,
    /// Failed before it began.
    BeforeBegan,
    /// Ended without the program's fault (a stop, a timeout, a missing folder,
    /// a program that would not start, an option of the turn's it refused
    /// before the run began).
    NotCounted,
}

/// What one run's events say, kept as they pass: whether its stream started,
/// the strongest refusal reading, a `rejected` plan reading, whether the run
/// began (non-blank assistant text, a tool use, or a result without an
/// error), whether the program refused one of the turn's own options, and
/// the sign-in readings the run carried. Nothing of the events' text is
/// kept. One watch gives the hold its [`RunEnd`] and the agents' source its
/// [`TurnSignal`].
#[derive(Debug, Default)]
pub struct RunWatch {
    streaming: bool,
    /// The strongest category of refusal seen: one that says more (an
    /// account on hold) is not replaced by one that says less.
    refusal: Option<TurnRefusal>,
    /// A refusal reading said the program has no sign-in at all
    /// ([`Refusal::NotSignedIn`]), which `refusal` keeps as a plain refusal.
    no_sign_in: bool,
    /// A refusal reading of any other kind was seen.
    other_refusal: bool,
    key_source: Option<KeySource>,
    /// A `result` line had an `api_error_status` member.
    status_key: bool,
    credential_expires_at: Option<DateTime<Utc>>,
    /// The newest `rejected` reading's `resets_at`, once one was seen.
    rejected: Option<Option<DateTime<Utc>>>,
    began: bool,
    /// A result that is not an error was seen: the program answered.
    answered: bool,
    /// The run is in a container, so a failure that the engine or the image
    /// gave is not the program's.
    in_container: bool,
    /// The run's failure began as the engine's or the image's does.
    engine_failed: bool,
    /// The run is a sandbox tool's.
    sandboxed: bool,
    /// The stream ran to its own end.
    ran_out: bool,
    /// The program refused one of the turn's own options: an option the
    /// daemon gave is no fault of the program's, unless the run began first.
    option_refused: bool,
}

impl RunWatch {
    /// The harness gave the run's stream: the program started.
    pub fn streaming(&mut self) {
        self.streaming = true;
    }

    /// The run is in a container: a failure with a status the engine or the
    /// image gives (125, 126, 127) is then not counted against the program.
    pub fn in_container(&mut self) {
        self.in_container = true;
    }

    /// The run is a sandbox tool's. A sandbox's proxy, its pack or the tool
    /// itself may cause a refusal or a failure before the program began, so
    /// those hold nothing; the account's usage limit is the account's own and
    /// still holds, as do the run's answers.
    pub fn sandboxed(&mut self) {
        self.sandboxed = true;
    }

    /// The run's stream came to its own end: its process exited, and it was
    /// never given up on.
    pub fn ran_out(&mut self) {
        self.ran_out = true;
    }

    /// Whether [`Self::ran_out`] was called.
    #[must_use]
    pub fn has_run_out(&self) -> bool {
        self.ran_out
    }

    /// Where the run's init line said its key came from, once it said so.
    #[must_use]
    pub fn key_source(&self) -> Option<KeySource> {
        self.key_source
    }

    /// Whether every refusal the run showed said it has no sign-in at all
    /// ([`Refusal::NotSignedIn`]): at least one did, and none of another
    /// kind was seen.
    #[must_use]
    pub fn not_signed_in(&self) -> bool {
        self.no_sign_in && !self.other_refusal
    }

    /// Reads one event of the run. A turn's refusal shows in two lines (the
    /// message's and the result's): the watch keeps it once.
    pub fn see(&mut self, event: &HarnessEvent) {
        match event {
            HarnessEvent::AssistantText { text } if !text.trim().is_empty() => self.began = true,
            HarnessEvent::ToolUse { .. } => self.began = true,
            HarnessEvent::TurnCompleted {
                is_error: false, ..
            } => {
                self.began = true;
                self.answered = true;
            }
            HarnessEvent::RateLimit(reading) if reading.status == PlanStatus::Rejected => {
                // A later reading without a time keeps an earlier one's.
                let earlier = self.rejected.flatten();
                self.rejected = Some(reading.resets_at.or(earlier));
            }
            HarnessEvent::Refusal(refusal) => {
                if *refusal == Refusal::NotSignedIn {
                    self.no_sign_in = true;
                } else {
                    self.other_refusal = true;
                }
                let seen = TurnRefusal::from(*refusal);
                if self.refusal.is_none_or(|kept| seen.beats(kept)) {
                    self.refusal = Some(seen);
                }
            }
            HarnessEvent::SignIn(reading) => self.see_sign_in(*reading),
            HarnessEvent::OptionRefused => self.option_refused = true,
            HarnessEvent::Failed { message } if self.in_container && is_engine_failure(message) => {
                self.engine_failed = true;
            }
            _ => {}
        }
    }

    fn see_sign_in(&mut self, reading: SignInReading) {
        match reading {
            SignInReading::KeySource(source) => self.key_source = Some(source),
            SignInReading::ResultCarriesStatus => self.status_key = true,
            SignInReading::CredentialExpiresAt(at) => self.credential_expires_at = Some(at),
        }
    }

    /// What the run read of its sign-in, for the agents' source; `None` when
    /// the run's stream never started (nothing to say). A run that answered
    /// completed, whatever it read after, as for [`Self::failed`].
    pub fn signal(&self) -> Option<TurnSignal> {
        if !self.streaming {
            return None;
        }
        Some(TurnSignal {
            key_source: self.key_source,
            refusal: self.refusal,
            ended: if self.answered {
                TurnEnded::Completed
            } else {
                TurnEnded::Failed {
                    status_key: self.status_key,
                }
            },
            credential_expires_at: self.credential_expires_at,
        })
    }

    /// The run completed without an error result: it answered, whatever it
    /// read on the way (the completion wins over a refusal reading).
    pub fn completed(&self) -> RunEnd {
        RunEnd::Answered
    }

    /// The run failed (an error result, `Failed`, a stream that ended):
    /// readings first, then whether it began, else `BeforeBegan`;
    /// `NotCounted` when its stream never started, or when the program
    /// refused one of the turn's options ([`HarnessEvent::OptionRefused`])
    /// before the run began. A run that saw a result without an error before
    /// it failed (the program answered, then exited badly) answers what
    /// [`Self::completed`] answers, and a run that began before a refused
    /// option reads as any run's.
    pub fn failed(&self) -> RunEnd {
        if !self.streaming {
            return RunEnd::NotCounted;
        }
        if self.answered {
            return self.completed();
        }
        // A refused option is not counted: the daemon gave it, and the
        // runtime's other turns still run.
        if self.option_refused && !self.began {
            return RunEnd::NotCounted;
        }
        if self.sandboxed {
            return self.sandboxed_failed();
        }
        if self.refusal.is_some() {
            return RunEnd::Refused;
        }
        match self.rejected {
            Some(resets_at) => RunEnd::Limit { resets_at },
            None if self.began => RunEnd::Answered,
            // The engine or the image failed before the program began: not
            // the program's fault.
            None if self.engine_failed => RunEnd::NotCounted,
            None => RunEnd::BeforeBegan,
        }
    }

    /// How a failed sandboxed run ends: a usage limit is read first and
    /// counts, a refusal never does (whether or not the program began), and
    /// a run that began counts as any run's while one that never began does
    /// not.
    fn sandboxed_failed(&self) -> RunEnd {
        match (self.rejected, self.refusal) {
            (Some(resets_at), _) => RunEnd::Limit { resets_at },
            (None, Some(_)) => RunEnd::NotCounted,
            (None, None) if self.began => RunEnd::Answered,
            (None, None) => RunEnd::NotCounted,
        }
    }
}

/// What the store keeps of one program's hold.
#[derive(Clone, PartialEq, Eq)]
pub struct HoldRecord {
    pub reason: HoldReason,
    pub since: DateTime<Utc>,
    pub until: Option<DateTime<Utc>>,
    pub backoff_mins: u32,
    pub probing: bool,
    pub under: Option<String>,
}

/// `under` holds a digest of an assignment: it prints as `Some(..)` or
/// `None`, never its text.
impl fmt::Debug for HoldRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let under: &dyn fmt::Debug = if self.under.is_some() {
            &format_args!("Some(..)")
        } else {
            &None::<()>
        };
        f.debug_struct("HoldRecord")
            .field("reason", &self.reason)
            .field("since", &self.since)
            .field("until", &self.until)
            .field("backoff_mins", &self.backoff_mins)
            .field("probing", &self.probing)
            .field("under", under)
            .finish()
    }
}

impl HoldRecord {
    /// Whether the sign-in service set this hold (it keeps an `under`);
    /// E1's own holds have none.
    pub fn owned(&self) -> bool {
        self.under.is_some()
    }
}

/// What a change did to the hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Nothing,
    Held,
    Lifted,
}

/// One program's hold and its count of runs that failed before they began.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HoldState {
    hold: Option<HoldRecord>,
    fails: u8,
}

impl HoldState {
    /// From the stored row: a timed hold whose `until` is not after `now`
    /// loads probing.
    pub fn load(record: Option<HoldRecord>, now: DateTime<Utc>) -> HoldState {
        let mut state = HoldState {
            hold: record,
            fails: 0,
        };
        state.expire(now);
        state
    }

    pub fn hold(&self) -> Option<&HoldRecord> {
        self.hold.as_ref()
    }

    pub fn fails(&self) -> u8 {
        self.fails
    }

    /// Reads the end of a run; `now` is the run's end and the `seen_at` of a
    /// `Limit`.
    pub fn run_ended(&mut self, end: RunEnd, now: DateTime<Utc>) -> Change {
        match self.hold.as_ref().map(|h| h.probing) {
            None => self.ended_while_well(end, now),
            Some(true) => self.ended_while_probing(end, now),
            Some(false) => self.ended_while_held(end),
        }
    }

    fn new_hold(&mut self, reason: HoldReason, until: Option<DateTime<Utc>>, now: DateTime<Utc>) {
        self.hold = Some(HoldRecord {
            reason,
            since: now,
            until,
            backoff_mins: BACKOFF_FIRST_MINS,
            probing: false,
            under: None,
        });
        self.fails = 0;
    }

    fn ended_while_well(&mut self, end: RunEnd, now: DateTime<Utc>) -> Change {
        let first = now + minutes(BACKOFF_FIRST_MINS);
        match end {
            RunEnd::Answered => {
                self.fails = 0;
                Change::Nothing
            }
            RunEnd::Limit { resets_at } => {
                let until = believed_reset_at(resets_at, now).unwrap_or(first);
                self.new_hold(HoldReason::Limit, Some(until), now);
                Change::Held
            }
            RunEnd::Refused => {
                self.new_hold(HoldReason::Refused, None, now);
                Change::Held
            }
            RunEnd::BeforeBegan => {
                self.fails = self.fails.saturating_add(1);
                if self.fails < FAILS_TO_HOLD {
                    return Change::Nothing;
                }
                self.new_hold(HoldReason::Failing, Some(first), now);
                Change::Held
            }
            RunEnd::NotCounted => Change::Nothing,
        }
    }

    fn ended_while_probing(&mut self, end: RunEnd, now: DateTime<Utc>) -> Change {
        let Some(old) = self.hold.take() else {
            return Change::Nothing;
        };
        let doubled = next_backoff(old.backoff_mins);
        let (reason, until, backoff_mins) = match end {
            RunEnd::NotCounted => {
                self.hold = Some(old);
                return Change::Nothing;
            }
            RunEnd::Answered => {
                self.fails = 0;
                return Change::Lifted;
            }
            RunEnd::Limit { resets_at } => match believed_reset_at(resets_at, now) {
                Some(reset) => (HoldReason::Limit, Some(reset), old.backoff_mins),
                None => (HoldReason::Limit, Some(now + minutes(doubled)), doubled),
            },
            RunEnd::Refused => (HoldReason::Refused, None, old.backoff_mins),
            RunEnd::BeforeBegan => (HoldReason::Failing, Some(now + minutes(doubled)), doubled),
        };
        self.hold = Some(HoldRecord {
            reason,
            until,
            backoff_mins,
            probing: false,
            ..old
        });
        self.fails = 0;
        Change::Held
    }

    fn ended_while_held(&mut self, end: RunEnd) -> Change {
        match end {
            RunEnd::Answered => {
                self.fails = 0;
                Change::Nothing
            }
            RunEnd::Refused => match self.hold.as_mut() {
                Some(hold) if refusal_changes(hold) => {
                    hold.reason = HoldReason::Refused;
                    hold.until = None;
                    Change::Held
                }
                _ => Change::Nothing,
            },
            RunEnd::Limit { .. } | RunEnd::BeforeBegan | RunEnd::NotCounted => Change::Nothing,
        }
    }

    /// Turns a timed hold whose `until` is not after `now` into a probing one.
    pub fn expire(&mut self, now: DateTime<Utc>) -> bool {
        match self.hold.as_mut() {
            Some(hold) if !hold.probing && hold.until.is_some_and(|until| until <= now) => {
                hold.probing = true;
                true
            }
            _ => false,
        }
    }

    /// Ends the hold at once and the program probes; false (nothing changed)
    /// when there is no hold, it already probes, or its reason is not lifted
    /// by Try again.
    pub fn try_again(&mut self, now: DateTime<Utc>) -> bool {
        match self.hold.as_mut() {
            Some(hold) if !hold.probing && hold.reason.lifted_by_try_again() => {
                hold.probing = true;
                hold.until = hold.until.map(|_| now);
                true
            }
            _ => false,
        }
    }

    /// From outside (the sign-in service): replaces any hold; first back-off,
    /// not probing. False, and nothing changes, when the reason is one this
    /// build does not know (a newer daemon's word is never written), or when
    /// the program already has the same hold (below): even while it
    /// probes, since a probe is a person's Try again and a second setter's
    /// re-set must not turn it back into a plain hold. "The same hold" means
    /// the same reason, `under` and `until` as stored now, and the first
    /// back-off (`backoff_mins == BACKOFF_FIRST_MINS`; `probing` itself is not
    /// compared). A timed hold that Try again moved to its probe has another
    /// `until`, so a setter's re-set of it is a different hold: it replaces
    /// the probing hold with a fresh one that is not probing.
    pub fn set(
        &mut self,
        reason: HoldReason,
        until: Option<DateTime<Utc>>,
        under: Option<String>,
        now: DateTime<Utc>,
    ) -> bool {
        if reason == HoldReason::Unrecognised {
            return false;
        }
        let same = self.hold.as_ref().is_some_and(|h| {
            h.reason == reason
                && h.until == until
                && h.under == under
                && h.backoff_mins == BACKOFF_FIRST_MINS
        });
        if same {
            return false;
        }
        self.new_hold(reason, until, now);
        if let Some(hold) = self.hold.as_mut() {
            hold.under = under;
        }
        true
    }

    /// Removes the hold; false when there was none.
    pub fn lift(&mut self) -> bool {
        self.fails = 0;
        self.hold.take().is_some()
    }

    /// The earliest `until` of a hold that is not probing.
    pub fn next_wake(&self) -> Option<DateTime<Utc>> {
        self.hold
            .as_ref()
            .filter(|hold| !hold.probing)
            .and_then(|hold| hold.until)
    }
}

/// Whether a refused run changes a hold that stands: every hold but the
/// sign-in service's own sign-in reasons (they are the more specific word) and
/// an untimed `refused`. `limit`, `failing`, a word this build does not know
/// and a timed `refused` become an untimed `refused`.
fn refusal_changes(hold: &HoldRecord) -> bool {
    match hold.reason {
        HoldReason::AccountOnHold
        | HoldReason::Organization
        | HoldReason::SignedOut
        | HoldReason::OtherSignIn
        | HoldReason::Gone => false,
        HoldReason::Refused => hold.until.is_some(),
        HoldReason::Limit | HoldReason::Failing | HoldReason::Unrecognised => true,
    }
}

/// The sentence of a hold, `PROGRAM`'s: the one place it is written. `owned`
/// is whether the sign-in service set the hold (its `under` is `Some`): then
/// `refused` is the sign-in's sentence; a hold E1 set alone keeps E1's, which
/// points at Settings, Agent defaults. The other reasons ignore `owned`.
pub fn hold_sentence(program: AgentProgram, reason: HoldReason, owned: bool) -> String {
    let name = program.name();
    match reason {
        HoldReason::Limit => format!(
            "{name}'s usage limit is reached, so its agents wait. Settings, Agent defaults, says when {name} is tried again, and has Try again."
        ),
        HoldReason::Refused if owned => format!(
            "{name} refused the agents' sign-in, so its agents wait. Sign it in again, then Check now in Sign-ins."
        ),
        HoldReason::Refused => format!(
            "{name} refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults."
        ),
        HoldReason::Failing => format!(
            "{name}'s last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when {name} is tried again, and has Try again."
        ),
        HoldReason::AccountOnHold => format!(
            "the agents' {name} account is on hold, so its agents wait. When it is restored, Check now in Sign-ins."
        ),
        HoldReason::Organization => format!(
            "the agents' {name} sign-in is not allowed by its organization, so its agents wait. Assign another in Sign-ins."
        ),
        HoldReason::SignedOut => format!(
            "{name} is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now."
        ),
        HoldReason::OtherSignIn => format!(
            "{name} runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now."
        ),
        HoldReason::Gone => format!(
            "the sign-in assigned to {name} cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there."
        ),
        HoldReason::Unrecognised => format!("{name} is held, so its agents wait."),
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::limits::{PlanStatus, RateLimitReading};

    use super::*;
    use crate::harness::claude_parser::parse_events;
    use crate::harness::Refusal;

    fn now() -> DateTime<Utc> {
        "2026-12-03T10:00:00Z".parse().unwrap()
    }

    fn m(n: i64) -> TimeDelta {
        TimeDelta::minutes(n)
    }

    fn held_failing(now: DateTime<Utc>) -> HoldState {
        let mut state = HoldState::default();
        state.run_ended(RunEnd::BeforeBegan, now);
        assert_eq!(state.run_ended(RunEnd::BeforeBegan, now), Change::Held);
        state
    }

    #[test]
    fn the_new_reasons_have_the_designs_sentences_and_refused_keeps_e1s() {
        let p = AgentProgram::ClaudeCode;
        assert_eq!(hold_sentence(p, HoldReason::Gone, false),
            "the sign-in assigned to Claude Code cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.");
        assert_eq!(
            hold_sentence(p, HoldReason::SignedOut, false),
            "Claude Code is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now."
        );
        assert_eq!(
            hold_sentence(p, HoldReason::AccountOnHold, false),
            "the agents' Claude Code account is on hold, so its agents wait. When it is restored, Check now in Sign-ins."
        );
        assert_eq!(
            hold_sentence(p, HoldReason::Organization, false),
            "the agents' Claude Code sign-in is not allowed by its organization, so its agents wait. Assign another in Sign-ins."
        );
        assert_eq!(hold_sentence(p, HoldReason::OtherSignIn, false),
            "Claude Code runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now.");
        assert!(hold_sentence(p, HoldReason::Refused, false)
            .contains("press Try again in Settings, Agent defaults"));
    }

    #[test]
    fn an_owned_refused_has_the_designs_sentence_and_e1s_stays_for_a_hold_with_no_under() {
        let p = AgentProgram::ClaudeCode;
        assert_eq!(hold_sentence(p, HoldReason::Refused, true),
            "Claude Code refused the agents' sign-in, so its agents wait. Sign it in again, then Check now in Sign-ins.");
        assert!(hold_sentence(p, HoldReason::Refused, false)
            .contains("press Try again in Settings, Agent defaults"));
        for reason in [
            HoldReason::Limit,
            HoldReason::Failing,
            HoldReason::AccountOnHold,
            HoldReason::Organization,
            HoldReason::SignedOut,
            HoldReason::OtherSignIn,
            HoldReason::Gone,
            HoldReason::Unrecognised,
        ] {
            assert_eq!(
                hold_sentence(p, reason, true),
                hold_sentence(p, reason, false),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn two_runs_in_a_row_that_fail_before_they_began_hold_for_15_minutes() {
        let mut state = HoldState::default();
        assert_eq!(state.run_ended(RunEnd::BeforeBegan, now()), Change::Nothing);
        assert_eq!(state.fails(), 1);
        assert_eq!(state.run_ended(RunEnd::BeforeBegan, now()), Change::Held);
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Failing);
        assert_eq!(hold.until, Some(now() + m(15)));
        assert_eq!(hold.backoff_mins, 15);
        assert!(!hold.probing);
        assert_eq!(state.fails(), 0);
    }

    #[test]
    fn a_run_that_answered_sets_the_count_back_to_0() {
        let mut state = HoldState::default();
        state.run_ended(RunEnd::BeforeBegan, now());
        state.run_ended(RunEnd::Answered, now());
        assert_eq!(state.fails(), 0);
        assert_eq!(state.run_ended(RunEnd::BeforeBegan, now()), Change::Nothing);
        assert!(state.hold().is_none());
    }

    #[test]
    fn an_ending_that_counts_nothing_leaves_the_count_as_it_is() {
        let mut state = HoldState::default();
        state.run_ended(RunEnd::BeforeBegan, now());
        assert_eq!(state.run_ended(RunEnd::NotCounted, now()), Change::Nothing);
        assert_eq!(state.fails(), 1);
        assert_eq!(state.run_ended(RunEnd::BeforeBegan, now()), Change::Held);
    }

    #[test]
    fn one_refused_reading_holds_until_a_person_clears_it() {
        let mut state = HoldState::default();
        assert_eq!(state.run_ended(RunEnd::Refused, now()), Change::Held);
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Refused);
        assert_eq!(hold.until, None);
        assert_eq!(hold.since, now());
        assert_eq!(state.next_wake(), None);
    }

    #[test]
    fn a_limit_reading_with_a_believed_reset_holds_until_it() {
        let mut state = HoldState::default();
        let end = RunEnd::Limit {
            resets_at: Some(now() + TimeDelta::hours(3)),
        };
        assert_eq!(state.run_ended(end, now()), Change::Held);
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Limit);
        assert_eq!(hold.until, Some(now() + TimeDelta::hours(3)));
        assert_eq!(hold.backoff_mins, 15);
        assert_eq!(state.next_wake(), Some(now() + TimeDelta::hours(3)));
    }

    #[test]
    fn a_reset_that_is_not_believed_holds_for_the_back_off() {
        for resets_at in [Some(now() - m(1)), Some(now() + TimeDelta::days(9)), None] {
            let mut state = HoldState::default();
            state.run_ended(RunEnd::Limit { resets_at }, now());
            let hold = state.hold().unwrap();
            assert_eq!(hold.until, Some(now() + m(15)), "{resets_at:?}");
            assert_eq!(hold.backoff_mins, 15);
        }
    }

    #[test]
    fn when_the_hold_ends_the_program_is_probing() {
        let mut state = held_failing(now());
        assert!(!state.expire(now() + m(14)));
        assert!(!state.hold().unwrap().probing);
        assert!(state.expire(now() + m(15)));
        assert!(state.hold().unwrap().probing);
        assert!(!state.expire(now() + m(16)));
        assert_eq!(state.next_wake(), None);
    }

    #[test]
    fn a_probe_that_answers_lifts_the_hold_and_the_next_one_starts_at_15() {
        let mut state = held_failing(now());
        state.expire(now() + m(15));
        assert_eq!(
            state.run_ended(RunEnd::Answered, now() + m(16)),
            Change::Lifted
        );
        assert!(state.hold().is_none());
        state.run_ended(RunEnd::BeforeBegan, now() + m(20));
        state.run_ended(RunEnd::BeforeBegan, now() + m(20));
        assert_eq!(state.hold().unwrap().backoff_mins, 15);
    }

    #[test]
    fn a_failed_probe_holds_again_with_twice_the_back_off() {
        let mut state = held_failing(now());
        let since = state.hold().unwrap().since;
        let mut at = now() + m(15);
        for expected in [30, 60, 120, 240, 240] {
            assert!(state.expire(at));
            assert_eq!(state.run_ended(RunEnd::BeforeBegan, at), Change::Held);
            let hold = state.hold().unwrap();
            assert_eq!(hold.until, Some(at + m(expected)));
            assert_eq!(hold.backoff_mins, u32::try_from(expected).unwrap());
            assert_eq!(hold.reason, HoldReason::Failing);
            assert_eq!(hold.since, since);
            assert!(!hold.probing);
            at += m(expected);
        }
    }

    #[test]
    fn a_probe_that_fails_with_a_reading_holds_again() {
        let mut state = held_failing(now());
        state.expire(now() + m(15));
        let at = now() + m(16);
        assert_eq!(state.run_ended(RunEnd::Refused, at), Change::Held);
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Refused);
        assert_eq!(hold.until, None);
        assert!(!hold.probing);

        let mut state = held_failing(now());
        state.expire(now() + m(15));
        let reset = at + TimeDelta::hours(2);
        let end = RunEnd::Limit {
            resets_at: Some(reset),
        };
        assert_eq!(state.run_ended(end, at), Change::Held);
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Limit);
        assert_eq!(hold.until, Some(reset));
        assert_eq!(hold.backoff_mins, 15);
    }

    #[test]
    fn a_probe_ignores_an_ending_that_counts_nothing() {
        let mut state = held_failing(now());
        state.expire(now() + m(15));
        let before = state.clone();
        assert_eq!(
            state.run_ended(RunEnd::NotCounted, now() + m(16)),
            Change::Nothing
        );
        assert_eq!(state, before);
    }

    #[test]
    fn while_held_only_a_refusal_changes_the_hold() {
        let mut state = held_failing(now());
        let before = state.clone();
        let later = now() + m(1);
        let limit = RunEnd::Limit { resets_at: None };
        for end in [
            limit,
            RunEnd::BeforeBegan,
            RunEnd::Answered,
            RunEnd::NotCounted,
        ] {
            assert_eq!(state.run_ended(end, later), Change::Nothing);
        }
        assert_eq!(state, before);
        assert_eq!(state.run_ended(RunEnd::Refused, later), Change::Held);
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Refused);
        assert_eq!(hold.until, None);
        assert_eq!(hold.since, now());
        assert_eq!(state.run_ended(RunEnd::Refused, later), Change::Nothing);
    }

    #[test]
    fn a_run_that_answered_while_held_sets_the_count_to_0_and_lifts_nothing() {
        let mut state = held_failing(now());
        state.fails = 1;
        assert_eq!(state.run_ended(RunEnd::Answered, now()), Change::Nothing);
        assert_eq!(state.fails(), 0);
        assert!(state.hold().is_some());
    }

    #[test]
    fn try_again_ends_the_hold_at_once_and_the_program_probes() {
        let later = now() + m(5);
        let mut state = held_failing(now());
        assert!(state.try_again(later));
        let hold = state.hold().unwrap();
        assert!(hold.probing);
        assert_eq!(hold.until, Some(later));
        assert_eq!(hold.backoff_mins, 15);

        let mut state = HoldState::default();
        state.run_ended(RunEnd::Refused, now());
        assert!(state.try_again(later));
        let hold = state.hold().unwrap();
        assert!(hold.probing);
        assert_eq!(hold.until, None);

        // The back-off is kept: a failed probe doubles it.
        let mut state = held_failing(now());
        state.try_again(later);
        state.run_ended(RunEnd::BeforeBegan, later);
        assert_eq!(state.hold().unwrap().backoff_mins, 30);
    }

    #[test]
    fn try_again_leaves_a_reason_it_does_not_lift() {
        let mut state = HoldState::default();
        assert!(!state.try_again(now()));
        // A newer daemon's word comes from the store: `set` never makes one.
        let mut state = HoldState::load(Some(a_record_with(HoldReason::Unrecognised)), now());
        let before = state.clone();
        assert!(!state.try_again(now() + m(1)));
        assert_eq!(state, before);
    }

    fn a_record_with(reason: HoldReason) -> HoldRecord {
        HoldRecord {
            reason,
            since: now() - m(30),
            until: None,
            backoff_mins: BACKOFF_FIRST_MINS,
            probing: false,
            under: None,
        }
    }

    fn a_record() -> HoldRecord {
        a_record_with(HoldReason::Refused)
    }

    fn held_limit(now: DateTime<Utc>) -> HoldState {
        let mut state = HoldState::default();
        let end = RunEnd::Limit { resets_at: None };
        assert_eq!(state.run_ended(end, now), Change::Held);
        assert_eq!(state.hold().unwrap().reason, HoldReason::Limit);
        state
    }

    #[test]
    fn setting_the_same_hold_during_a_probe_leaves_it_probing() {
        let mut state = HoldState::default();
        assert!(state.set(HoldReason::Refused, None, Some("turn:abc".into()), now()));
        assert!(state.try_again(now())); // a person's Try again: probing
        assert!(!state.set(HoldReason::Refused, None, Some("turn:abc".into()), now()));
        assert!(state.hold().unwrap().probing);
        // Another `under` is a new hold.
        assert!(state.set(HoldReason::Refused, None, Some("turn:def".into()), now()));
        assert!(!state.hold().unwrap().probing);
    }

    #[test]
    fn a_hold_of_a_word_this_build_does_not_know_is_never_set() {
        let mut state = HoldState::default();
        assert!(!state.set(HoldReason::Unrecognised, None, None, now()));
        assert!(state.hold().is_none());
        // Over a hold that stands, it changes nothing either.
        let mut held = held_limit(now());
        let before = held.clone();
        assert!(!held.set(HoldReason::Unrecognised, None, None, now()));
        assert_eq!(held, before);
    }

    #[test]
    fn a_refused_run_under_another_sign_in_hold_changes_nothing() {
        for reason in [
            HoldReason::Gone,
            HoldReason::SignedOut,
            HoldReason::OtherSignIn,
            HoldReason::AccountOnHold,
            HoldReason::Organization,
        ] {
            let mut state = HoldState::default();
            assert!(state.set(reason, None, Some("check:abc".into()), now()));
            assert_eq!(state.run_ended(RunEnd::Refused, now()), Change::Nothing);
            assert_eq!(state.hold().unwrap().reason, reason);
        }
        // E1's own still becomes `refused`.
        let mut limit = held_limit(now());
        assert_eq!(limit.run_ended(RunEnd::Refused, now()), Change::Held);
        assert_eq!(limit.hold().unwrap().reason, HoldReason::Refused);
        let mut failing = held_failing(now());
        assert_eq!(failing.run_ended(RunEnd::Refused, now()), Change::Held);
        assert_eq!(failing.hold().unwrap().reason, HoldReason::Refused);
        // A newer daemon's word (loaded from a stored record, untimed: `set`
        // refuses it) is E1's too.
        let mut newer = HoldState::load(Some(a_record_with(HoldReason::Unrecognised)), now());
        assert_eq!(newer.run_ended(RunEnd::Refused, now()), Change::Held);
        assert_eq!(newer.hold().unwrap().reason, HoldReason::Refused);
        // An untimed `refused` stays as it is; a timed one becomes untimed.
        let mut refused = HoldState::default();
        refused.run_ended(RunEnd::Refused, now());
        assert_eq!(refused.run_ended(RunEnd::Refused, now()), Change::Nothing);
        let timed = HoldRecord {
            until: Some(now() + m(5)),
            ..a_record()
        };
        let mut timed = HoldState::load(Some(timed), now());
        assert_eq!(timed.run_ended(RunEnd::Refused, now()), Change::Held);
        assert_eq!(timed.hold().unwrap().until, None);
    }

    #[test]
    fn a_hold_prints_its_under_as_some_and_never_its_text() {
        let record = HoldRecord {
            under: Some("check:5ecret-digest".into()),
            ..a_record()
        };
        let shown = format!("{record:?}");
        assert!(
            shown.contains("under: Some(..)") && !shown.contains("5ecret-digest"),
            "{shown}"
        );
        let shown = format!("{:?}", a_record());
        assert!(shown.contains("under: None"), "{shown}");
    }

    #[test]
    fn a_hold_is_owned_when_it_has_an_under() {
        let owned = HoldRecord {
            under: Some("turn:abc".into()),
            ..a_record()
        };
        assert!(owned.owned());
        assert!(!a_record().owned());
    }

    // E1's two parked items. The first passes on `main` already (`..old`): it
    // is a pin of E1's behaviour, not a fix. The second pins E1's Decision 9:
    // a rate-limit answer means the sign-in was accepted.
    #[test]
    fn under_survives_a_probe_re_hold() {
        let mut state = HoldState::default();
        state.set(HoldReason::Refused, None, Some("turn:abc".into()), now());
        state.try_again(now());
        state.run_ended(RunEnd::Refused, now()); // the probe fails: held again
        assert_eq!(state.hold().unwrap().under.as_deref(), Some("turn:abc"));
    }

    #[test]
    fn an_unbelieved_limit_while_probing_holds_limit_again_and_keeps_under() {
        let mut state = HoldState::default();
        state.set(HoldReason::Refused, None, Some("turn:abc".into()), now());
        state.try_again(now());
        state.run_ended(RunEnd::Limit { resets_at: None }, now());
        let hold = state.hold().unwrap();
        assert_eq!(
            (hold.reason, hold.probing, hold.backoff_mins),
            (HoldReason::Limit, false, 30)
        );
        assert_eq!(hold.until, Some(now() + m(30)));
        assert_eq!(hold.under.as_deref(), Some("turn:abc"));
    }

    #[test]
    fn a_hold_loaded_after_its_end_is_probing() {
        let record = |reason, until| HoldRecord {
            reason,
            since: now() - m(30),
            until,
            backoff_mins: 30,
            probing: false,
            under: None,
        };
        let state = HoldState::load(Some(record(HoldReason::Failing, Some(now() - m(1)))), now());
        assert!(state.hold().unwrap().probing);
        assert_eq!(state.fails(), 0);

        let still = record(HoldReason::Limit, Some(now() + m(1)));
        let state = HoldState::load(Some(still.clone()), now());
        assert_eq!(state.hold(), Some(&still));

        let refused = record(HoldReason::Refused, None);
        let state = HoldState::load(Some(refused.clone()), now());
        assert_eq!(state.hold(), Some(&refused));
        assert_eq!(HoldState::load(None, now()), HoldState::default());
    }

    #[test]
    fn set_replaces_the_hold_and_lift_removes_it() {
        let mut state = held_failing(now());
        assert!(state.set(HoldReason::Refused, None, Some("digest".into()), now()));
        let hold = state.hold().unwrap();
        assert_eq!(hold.reason, HoldReason::Refused);
        assert_eq!(hold.under.as_deref(), Some("digest"));
        assert_eq!(hold.backoff_mins, BACKOFF_FIRST_MINS);
        assert!(!hold.probing);
        assert!(!state.set(HoldReason::Refused, None, Some("digest".into()), now()));
        assert!(state.lift());
        assert!(!state.lift());
        assert!(state.hold().is_none());
    }

    #[test]
    fn the_back_off_is_15_doubling_to_4_hours() {
        let got: Vec<u32> = [15, 30, 60, 120, 240, 480]
            .into_iter()
            .map(next_backoff)
            .collect();
        assert_eq!(got, [30, 60, 120, 240, 240, 240]);
    }

    fn watching(events: Vec<HarnessEvent>) -> RunWatch {
        let mut watch = RunWatch::default();
        watch.streaming();
        for event in &events {
            watch.see(event);
        }
        watch
    }

    fn text(words: &str) -> HarnessEvent {
        HarnessEvent::AssistantText { text: words.into() }
    }

    fn engine_failed(code: i32) -> HarnessEvent {
        let sentence = crate::engine::container::exit_sentence(code).unwrap_or_default();
        HarnessEvent::Failed {
            message: format!("claude exited with exit status: {code}. {sentence}"),
        }
    }

    #[test]
    fn a_container_run_the_engine_or_the_image_failed_is_not_the_program_s() {
        let in_container = |events: Vec<HarnessEvent>| {
            let mut watch = RunWatch::default();
            watch.in_container();
            watch.streaming();
            for event in &events {
                watch.see(event);
            }
            watch
        };
        for code in [125, 126, 127] {
            let event = engine_failed(code);
            assert_eq!(
                in_container(vec![event.clone()]).failed(),
                RunEnd::NotCounted,
                "{code}"
            );
            // A run on this computer with the same words is counted: no container, no engine.
            assert_eq!(
                watching(vec![event]).failed(),
                RunEnd::BeforeBegan,
                "{code}"
            );
        }
        // Only what would have been `BeforeBegan` is changed: a program that began, or answered,
        // or was refused, keeps its ending.
        let began = in_container(vec![text("I began"), engine_failed(137)]);
        assert_eq!(began.failed(), RunEnd::Answered);
        let refused = in_container(vec![
            HarnessEvent::Refusal(Refusal::Unauthorized),
            engine_failed(127),
        ]);
        assert_eq!(refused.failed(), RunEnd::Refused);
        // Another status, and a container stopped (137), count.
        assert_eq!(
            in_container(vec![engine_failed(137)]).failed(),
            RunEnd::BeforeBegan
        );
    }

    fn a_sandboxed_watch() -> RunWatch {
        let mut watch = RunWatch::default();
        watch.streaming();
        watch.sandboxed();
        watch
    }

    fn rejected() -> HarnessEvent {
        HarnessEvent::RateLimit(RateLimitReading {
            status: PlanStatus::Rejected,
            window: "five_hour".into(),
            resets_at: None,
            utilization: None,
        })
    }

    #[test]
    fn a_sandboxed_refusal_and_a_sandboxed_run_that_never_began_count_nothing() {
        let mut refused = a_sandboxed_watch();
        refused.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
        assert_eq!(refused.failed(), RunEnd::NotCounted);
        assert_eq!(a_sandboxed_watch().failed(), RunEnd::NotCounted);
        // The control: on the host both count.
        let mut host = RunWatch::default();
        host.streaming();
        host.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
        assert_eq!(host.failed(), RunEnd::Refused);
    }

    #[test]
    fn a_sandboxed_usage_limit_and_answer_count_as_any_run_s() {
        let mut limited = a_sandboxed_watch();
        limited.see(&rejected());
        assert_eq!(limited.failed(), RunEnd::Limit { resets_at: None });
        assert_eq!(a_sandboxed_watch().completed(), RunEnd::Answered);
        let mut ran = a_sandboxed_watch();
        ran.see(&HarnessEvent::AssistantText {
            text: "working".into(),
        });
        assert_eq!(
            ran.failed(),
            RunEnd::Answered,
            "a run that began and failed with no refusal counts as any run's"
        );
    }

    #[test]
    fn a_sandboxed_refusal_after_the_program_began_counts_nothing_and_its_usage_limit_still_holds()
    {
        let mut began = a_sandboxed_watch();
        began.see(&HarnessEvent::AssistantText {
            text: "working".into(),
        });
        began.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
        assert_eq!(began.failed(), RunEnd::NotCounted);
        // The usage limit is read first: beside a refusal, it still holds.
        let mut limited = a_sandboxed_watch();
        limited.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
        limited.see(&rejected());
        assert_eq!(limited.failed(), RunEnd::Limit { resets_at: None });
        // The control: on the host a refusal after the program began is a refusal.
        let mut host = RunWatch::default();
        host.streaming();
        host.see(&HarnessEvent::AssistantText {
            text: "working".into(),
        });
        host.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
        assert_eq!(host.failed(), RunEnd::Refused);
    }

    fn reading(status: PlanStatus, resets_at: Option<DateTime<Utc>>) -> HarnessEvent {
        HarnessEvent::RateLimit(RateLimitReading {
            status,
            window: "five_hour".into(),
            resets_at,
            utilization: None,
        })
    }

    fn result(is_error: bool) -> HarnessEvent {
        HarnessEvent::TurnCompleted {
            session_id: "s1".into(),
            is_error,
            result_text: None,
        }
    }

    #[test]
    fn a_watch_reads_readings_before_whether_the_run_began() {
        let reset = now() + TimeDelta::hours(3);
        let limit = watching(vec![
            text("I began"),
            reading(PlanStatus::Rejected, Some(reset)),
        ]);
        assert_eq!(
            limit.failed(),
            RunEnd::Limit {
                resets_at: Some(reset)
            }
        );

        let refused = watching(vec![
            HarnessEvent::Refusal(Refusal::Unauthorized),
            text("I began"),
        ]);
        assert_eq!(refused.failed(), RunEnd::Refused);

        assert_eq!(watching(vec![text("I began")]).failed(), RunEnd::Answered);
        let tool = HarnessEvent::ToolUse {
            name: "Read".into(),
            summary: String::new(),
        };
        assert_eq!(watching(vec![tool]).failed(), RunEnd::Answered);
        assert_eq!(
            watching(vec![result(false)]).failed(),
            RunEnd::Answered,
            "a result without an error began the run"
        );
        assert_eq!(watching(vec![]).failed(), RunEnd::BeforeBegan);
        assert_eq!(
            watching(vec![result(true)]).failed(),
            RunEnd::BeforeBegan,
            "a result with an error did not"
        );
        assert_eq!(
            watching(vec![text(" \n\t"), HarnessEvent::TextBlockStarted]).failed(),
            RunEnd::BeforeBegan,
            "a blank block does not count as beginning"
        );
    }

    #[test]
    fn a_run_that_answered_and_then_failed_reads_as_a_completed_one() {
        let reset = now() + TimeDelta::hours(3);
        let refused = watching(vec![
            HarnessEvent::Refusal(Refusal::Unauthorized),
            result(false),
        ]);
        assert_eq!(refused.failed(), refused.completed());
        assert_eq!(refused.failed(), RunEnd::Answered);

        let limited = watching(vec![
            reading(PlanStatus::Rejected, Some(reset)),
            result(false),
        ]);
        assert_eq!(limited.failed(), RunEnd::Answered);

        // The answer comes first, the reading after the result.
        let late = watching(vec![
            result(false),
            HarnessEvent::Refusal(Refusal::Unauthorized),
        ]);
        assert_eq!(late.failed(), RunEnd::Answered);

        // An error result is no answer, and a run whose stream never began
        // still counts nothing.
        let errored = watching(vec![
            HarnessEvent::Refusal(Refusal::Unauthorized),
            result(true),
        ]);
        assert_eq!(errored.failed(), RunEnd::Refused);
        let mut unstarted = RunWatch::default();
        unstarted.see(&result(false));
        assert_eq!(unstarted.failed(), RunEnd::NotCounted);
    }

    #[test]
    fn a_watch_ignores_a_reading_that_is_not_rejected() {
        let ok = watching(vec![
            reading(PlanStatus::Allowed, None),
            reading(PlanStatus::AllowedWarning, Some(now())),
        ]);
        assert_eq!(ok.failed(), RunEnd::BeforeBegan);
    }

    #[test]
    fn a_watch_keeps_the_latest_rejected_reset() {
        let first = now() + TimeDelta::hours(1);
        let second = now() + TimeDelta::hours(2);
        let watch = watching(vec![
            reading(PlanStatus::Rejected, Some(first)),
            reading(PlanStatus::Rejected, Some(second)),
        ]);
        assert_eq!(
            watch.failed(),
            RunEnd::Limit {
                resets_at: Some(second)
            }
        );
    }

    #[test]
    fn a_later_rejected_reading_without_a_time_keeps_the_earlier_time() {
        let reset = now() + TimeDelta::hours(1);
        let watch = watching(vec![
            reading(PlanStatus::Rejected, Some(reset)),
            reading(PlanStatus::Rejected, None),
        ]);
        assert_eq!(
            watch.failed(),
            RunEnd::Limit {
                resets_at: Some(reset)
            }
        );
        let only = watching(vec![reading(PlanStatus::Rejected, None)]);
        assert_eq!(only.failed(), RunEnd::Limit { resets_at: None });
    }

    #[test]
    fn one_watch_gives_e1_its_run_end_and_the_service_its_signal() {
        let mut watch = RunWatch::default();
        watch.streaming();
        watch.see(&HarnessEvent::SignIn(SignInReading::KeySource(
            KeySource::ApiKeyHelper,
        )));
        watch.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
        // The more specific category wins, once.
        watch.see(&HarnessEvent::Refusal(Refusal::AccountOnHold));
        watch.see(&HarnessEvent::SignIn(SignInReading::ResultCarriesStatus));
        assert_eq!(watch.failed(), RunEnd::Refused);
        let signal = watch.signal().unwrap();
        assert_eq!(
            (signal.refusal, signal.key_source, signal.ended),
            (
                Some(TurnRefusal::AccountOnHold),
                Some(KeySource::ApiKeyHelper),
                TurnEnded::Failed { status_key: true }
            )
        );
        assert!(RunWatch::default().signal().is_none());
    }

    #[test]
    fn a_watch_knows_whether_its_stream_ran_out() {
        let mut watch = RunWatch::default();
        assert!(!watch.has_run_out());
        watch.ran_out();
        assert!(watch.has_run_out());
    }

    #[test]
    fn the_strongest_refusal_is_kept_whatever_the_order_and_a_tie_keeps_the_first_seen() {
        let signal = |refusals: &[Refusal]| {
            let events = refusals.iter().map(|r| HarnessEvent::Refusal(*r)).collect();
            watching(events).signal().unwrap().refusal
        };
        use Refusal::*;
        assert_eq!(signal(&[]), None);
        assert_eq!(signal(&[Unauthorized]), Some(TurnRefusal::Refused));
        assert_eq!(
            signal(&[AccountOnHold, AuthenticationFailed, NotSignedIn]),
            Some(TurnRefusal::AccountOnHold)
        );
        assert_eq!(
            signal(&[Unauthorized, OrganizationNotAllowed, Unauthorized]),
            Some(TurnRefusal::Organization)
        );
        // Two of equal strength: the first seen stays.
        assert_eq!(
            signal(&[AccountOnHold, OrganizationNotAllowed]),
            Some(TurnRefusal::AccountOnHold)
        );
        assert_eq!(
            signal(&[OrganizationNotAllowed, AccountOnHold]),
            Some(TurnRefusal::Organization)
        );
    }

    #[test]
    fn a_watch_is_not_signed_in_only_when_no_other_refusal_was_seen() {
        let not_signed_in = |refusals: &[Refusal]| {
            let events = refusals.iter().map(|r| HarnessEvent::Refusal(*r)).collect();
            watching(events).not_signed_in()
        };
        use Refusal::*;
        assert!(!not_signed_in(&[]));
        assert!(not_signed_in(&[NotSignedIn]));
        assert!(not_signed_in(&[NotSignedIn, NotSignedIn]));
        for other in [
            AuthenticationFailed,
            AccountOnHold,
            OrganizationNotAllowed,
            Unauthorized,
        ] {
            assert!(!not_signed_in(&[other]), "{other:?}");
            assert!(!not_signed_in(&[NotSignedIn, other]), "{other:?}");
            assert!(!not_signed_in(&[other, NotSignedIn]), "{other:?}");
        }
    }

    #[test]
    fn a_signal_says_whether_the_turn_answered_and_what_it_read() {
        let ends = now() + TimeDelta::days(3);
        let answered = watching(vec![
            HarnessEvent::SignIn(SignInReading::KeySource(KeySource::None)),
            HarnessEvent::SignIn(SignInReading::CredentialExpiresAt(ends)),
            result(false),
        ]);
        let signal = answered.signal().unwrap();
        assert_eq!(signal.ended, TurnEnded::Completed);
        assert_eq!(
            (signal.key_source, signal.credential_expires_at),
            (Some(KeySource::None), Some(ends))
        );
        // A run that answered and then exited badly is a completed one, as
        // for the hold.
        let late = watching(vec![
            result(false),
            HarnessEvent::Refusal(Refusal::Unauthorized),
        ]);
        assert_eq!(late.signal().unwrap().ended, TurnEnded::Completed);
        // No reading, no key source: a run with an error result and no
        // `api_error_status` member says so.
        let errored = watching(vec![result(true)]).signal().unwrap();
        assert_eq!(
            (errored.ended, errored.key_source, errored.refusal),
            (TurnEnded::Failed { status_key: false }, None, None)
        );
    }

    #[test]
    fn a_watch_that_completed_is_answered() {
        let watch = watching(vec![HarnessEvent::Refusal(Refusal::Unauthorized)]);
        assert_eq!(
            watch.completed(),
            RunEnd::Answered,
            "a completion without an error wins over a refusal reading"
        );
    }

    #[test]
    fn a_watch_whose_stream_never_started_counts_nothing() {
        let mut watch = RunWatch::default();
        assert_eq!(watch.failed(), RunEnd::NotCounted);
        watch.see(&text("late"));
        assert_eq!(watch.failed(), RunEnd::NotCounted);
    }

    #[test]
    fn an_option_refused_run_is_not_counted() {
        let failed = || HarnessEvent::Failed {
            message: "this version of Claude Code lacks an option this daemon needs: --tools"
                .into(),
        };
        let refused = watching(vec![HarnessEvent::OptionRefused, failed()]);
        assert_eq!(refused.failed(), RunEnd::NotCounted);
        // The same failure without the refusal is a run that failed before it
        // began, as ever.
        assert_eq!(watching(vec![failed()]).failed(), RunEnd::BeforeBegan);
    }

    #[test]
    fn a_refused_option_after_the_run_began_reads_as_any_run_s() {
        let failed = HarnessEvent::Failed {
            message: "this version of Claude Code lacks an option this daemon needs: --tools"
                .into(),
        };
        let began = watching(vec![text("hi"), HarnessEvent::OptionRefused, failed]);
        assert_eq!(
            began.failed(),
            RunEnd::Answered,
            "a run that printed text before the refusal answered"
        );
    }

    #[test]
    fn a_refused_fixture_turn_reads_as_one_refusal() {
        let fixtures = [
            include_str!("../tests/fixtures/claude_stream_not_signed_in.jsonl"),
            include_str!("../tests/fixtures/claude_stream_auth_failed.jsonl"),
        ];
        for raw in fixtures {
            let mut events = Vec::new();
            for line in raw.lines().filter(|l| !l.trim().is_empty()) {
                events.extend(parse_events(line).unwrap());
            }
            let mut state = HoldState::default();
            let end = watching(events).failed();
            assert_eq!(end, RunEnd::Refused);
            assert_eq!(state.run_ended(end, now()), Change::Held);
            assert_eq!(state.hold().unwrap().reason, HoldReason::Refused);
        }
    }

    #[test]
    fn the_hold_sentences_are_the_designs() {
        let codex = AgentProgram::Codex;
        assert_eq!(
            hold_sentence(codex, HoldReason::Limit, false),
            "Codex's usage limit is reached, so its agents wait. Settings, Agent defaults, says when Codex is tried again, and has Try again."
        );
        assert_eq!(
            hold_sentence(codex, HoldReason::Refused, false),
            "Codex refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults."
        );
        assert_eq!(
            hold_sentence(codex, HoldReason::Failing, false),
            "Codex's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when Codex is tried again, and has Try again."
        );
        assert_eq!(
            hold_sentence(codex, HoldReason::Unrecognised, false),
            "Codex is held, so its agents wait."
        );
    }
}
