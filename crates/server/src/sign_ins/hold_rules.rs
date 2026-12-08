//! What a check holds and what lifts it: the design's rule table as one
//! pure function. It reads no store and runs nothing; the service reads the
//! hold and the facts, asks [`decide`], and writes the answer through the
//! program service's `set_hold_if` and `lift_hold_if`.

use smithagents_core::program::HoldReason;
use smithagents_core::sign_ins::SignInState;

use super::assignment::Origin;
use super::rows::HoldView;

/// What a check said of the sign-in, as far as a hold is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found3 {
    SignedIn,
    SignedOut,
    OtherSignIn,
    /// The check could not tell, or nothing was checked.
    Unknown,
}

impl From<SignInState> for Found3 {
    fn from(state: SignInState) -> Found3 {
        match state {
            SignInState::SignedIn => Found3::SignedIn,
            SignInState::SignedOut => Found3::SignedOut,
            SignInState::OtherSignIn => Found3::OtherSignIn,
            SignInState::Refused | SignInState::Unknown | SignInState::Unchecked => Found3::Unknown,
        }
    }
}

/// What the reconcile has to go on: a reading, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// A check's reading ([`HoldFacts::found`]).
    Reading,
    /// No reading: Secrets were heard from, so the pointer alone is decided.
    Pointer,
    /// No reading: the reconcile that follows an assignment. A program that
    /// is still assigned keeps its `gone` hold until a check reads the new
    /// assignment (or, for a program no check reads, until nothing is left
    /// to wait for).
    Assignment,
}

/// Everything [`decide`] reads.
#[derive(Debug, Clone, Copy)]
pub struct HoldFacts<'a> {
    /// Whether `found` is a reading.
    pub basis: Basis,
    /// The program's hold as the program service keeps it now.
    pub current: Option<&'a HoldView>,
    /// What the check said.
    pub found: Found3,
    /// The check was a person's (`Trigger::Request`).
    pub by_person: bool,
    /// Something is assigned to the program: a choice other than the
    /// machine's, or a sign-in variable in `[agent_env]`.
    pub assigned: bool,
    /// The choice is `secrets` and none of the program's variables is left.
    pub gone_now: bool,
    /// The digest of what is assigned now.
    pub digest_now: &'a str,
}

/// What to do with the program's hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldMove {
    Keep,
    Set(HoldReason),
    Lift,
}

/// The hold a reading sets when there is none to weigh it against: only a
/// reading of an assigned sign-in holds a program.
fn reading_sets(found: Found3, assigned: bool) -> HoldMove {
    match (found, assigned) {
        (Found3::SignedOut, true) => HoldMove::Set(HoldReason::SignedOut),
        (Found3::OtherSignIn, true) => HoldMove::Set(HoldReason::OtherSignIn),
        _ => HoldMove::Keep,
    }
}

/// What to do with the program's hold given what a check found, in the
/// design's order. The reasons `limit` and `failing` are E1's and never
/// touched; a hold E1 set alone has no digest and never counts as a changed
/// assignment; a reason this build does not know is replaced by a reading it
/// knows and never lifted.
pub fn decide(facts: &HoldFacts<'_>) -> HoldMove {
    let reason = facts.current.map(|hold| hold.reason);
    // The pointer is gone: nothing can run until it is back.
    if facts.gone_now {
        return match reason {
            Some(HoldReason::Limit | HoldReason::Failing | HoldReason::Gone) => HoldMove::Keep,
            _ => HoldMove::Set(HoldReason::Gone),
        };
    }
    if reason == Some(HoldReason::Gone) {
        return after_gone(facts);
    }
    let Some(hold) = facts.current else {
        return reading_sets(facts.found, facts.assigned);
    };
    match hold.reason {
        HoldReason::Limit | HoldReason::Failing => return HoldMove::Keep,
        HoldReason::Unrecognised => return reading_sets(facts.found, facts.assigned),
        _ => {}
    }
    // A hold a check made does not outlive the assignment.
    if hold.origin == Origin::Check && !facts.assigned {
        return HoldMove::Lift;
    }
    let changed = hold
        .digest
        .as_deref()
        .is_some_and(|digest| digest != facts.digest_now);
    if changed {
        return after_a_change(facts);
    }
    same_assignment(facts, hold)
}

/// The program is held `gone` and its pointer is not gone now (it came back,
/// or another choice was made). An unassigned row holds nothing, so the hold
/// lifts. Otherwise: Secrets heard from lifts it; the reconcile that follows
/// an assignment waits for a check to read the new assignment; and that
/// reading sets `signed_out` or `other_sign_in` where it finds them, and
/// lifts the hold for anything else.
fn after_gone(facts: &HoldFacts<'_>) -> HoldMove {
    if !facts.assigned {
        return HoldMove::Lift;
    }
    match (facts.basis, facts.found) {
        (Basis::Pointer, _) => HoldMove::Lift,
        (Basis::Assignment, _) => HoldMove::Keep,
        (Basis::Reading, Found3::SignedIn | Found3::Unknown) => HoldMove::Lift,
        (Basis::Reading, found) => reading_sets(found, facts.assigned),
    }
}

/// The assignment changed since the hold was set: decided again as if there
/// were no hold, and a reading that holds nothing ends the old one. A check
/// that cannot tell sets and lifts nothing, with one exception: after a
/// changed assignment an `other_sign_in` speaks of the old one, and a person
/// who changed it and asked for the check has no other way out while the
/// check cannot read (Try again never lifts it), so their check lifts it,
/// whatever made it. The exception needs a reading of the current
/// assignment ([`Basis::Reading`]): a check begun before the change reads
/// the old assignment and comes here as [`Basis::Assignment`], so it keeps
/// the hold and the person's check that follows the change decides.
fn after_a_change(facts: &HoldFacts<'_>) -> HoldMove {
    match facts.found {
        Found3::Unknown => {
            let other = facts
                .current
                .is_some_and(|hold| hold.reason == HoldReason::OtherSignIn);
            if facts.by_person && other && facts.basis == Basis::Reading {
                HoldMove::Lift
            } else {
                HoldMove::Keep
            }
        }
        Found3::SignedIn => HoldMove::Lift,
        Found3::SignedOut | Found3::OtherSignIn => {
            match reading_sets(facts.found, facts.assigned) {
                HoldMove::Keep => HoldMove::Lift,
                set => set,
            }
        }
    }
}

/// The assignment is the one the hold was set under. A hold a turn made, or
/// the program hold set alone (no `under`: `!owned`), is replaced only by a
/// person's check: an interval check that reads another reason keeps it, so
/// no later `signed_in` of an interval check can lift what only a person's
/// check, Try again or a changed assignment may.
fn same_assignment(facts: &HoldFacts<'_>, hold: &HoldView) -> HoldMove {
    let not_a_checks = hold.origin == Origin::Turn || !hold.owned;
    match reading_sets(facts.found, facts.assigned) {
        HoldMove::Set(reason) if hold.reason == reason => HoldMove::Keep,
        HoldMove::Set(_) if not_a_checks && !facts.by_person => HoldMove::Keep,
        HoldMove::Set(reason) => HoldMove::Set(reason),
        _ if facts.found == Found3::SignedIn
            && (hold.origin == Origin::Check || facts.by_person) =>
        {
            HoldMove::Lift
        }
        _ => HoldMove::Keep,
    }
}

#[cfg(test)]
mod tests {
    use HoldMove::{Keep, Lift, Set};

    use super::*;

    const ALL: [Found3; 4] = [
        Found3::SignedIn,
        Found3::SignedOut,
        Found3::OtherSignIn,
        Found3::Unknown,
    ];

    fn view(reason: HoldReason, origin: Origin, digest: Option<&str>) -> HoldView {
        HoldView {
            reason,
            since: "2026-12-06T10:00:00Z".parse().unwrap(),
            owned: digest.is_some(),
            origin,
            digest: digest.map(str::to_owned),
        }
    }

    /// A hold this service set, under the digest `d0`.
    fn held(reason: HoldReason, origin: Origin) -> Option<HoldView> {
        Some(view(reason, origin, Some("d0")))
    }

    /// A hold E1 set alone: no digest.
    fn e1(reason: HoldReason) -> Option<HoldView> {
        Some(view(reason, Origin::Turn, None))
    }

    /// One cell of the table: the hold, what was found, who asked, whether
    /// something is assigned and the digest now.
    fn case(
        current: &Option<HoldView>,
        found: Found3,
        by_person: bool,
        assigned: bool,
        digest: &str,
    ) -> HoldMove {
        decide(&HoldFacts {
            basis: Basis::Reading,
            current: current.as_ref(),
            found,
            by_person,
            assigned,
            gone_now: false,
            digest_now: digest,
        })
    }

    /// `current` met by each of `found` (a check not by a person, assigned
    /// as `assigned`, under the digest `digest`) moves as `expected`.
    fn all_found(current: &Option<HoldView>, assigned: bool, digest: &str, expected: HoldMove) {
        for found in ALL {
            assert_eq!(
                case(current, found, false, assigned, digest),
                expected,
                "{current:?} {found:?}"
            );
        }
    }

    #[test]
    fn the_rule_table_in_every_cell() {
        no_hold();
        e1s_limit_and_failing();
        an_unrecognised_hold();
        a_check_made_hold_ends_with_the_assignment();
        the_same_assignment();
        the_assignment_changed();
        gone();
    }

    /// Rule 3: no hold.
    fn no_hold() {
        let none = None;
        let signed_out = Set(HoldReason::SignedOut);
        let other = Set(HoldReason::OtherSignIn);
        assert_eq!(
            case(&none, Found3::SignedOut, false, true, "d0"),
            signed_out
        );
        // Decision 3: nothing assigned, nothing held.
        assert_eq!(case(&none, Found3::SignedOut, false, false, "d0"), Keep);
        assert_eq!(case(&none, Found3::OtherSignIn, false, true, "d0"), other);
        assert_eq!(case(&none, Found3::OtherSignIn, false, false, "d0"), Keep);
        assert_eq!(case(&none, Found3::SignedIn, true, true, "d0"), Keep);
        assert_eq!(case(&none, Found3::Unknown, true, true, "d0"), Keep);
    }

    /// Rule 4: E1's own `limit` and `failing` stay, whatever is found and
    /// whoever asks.
    fn e1s_limit_and_failing() {
        for reason in [HoldReason::Limit, HoldReason::Failing] {
            for found in ALL {
                let hold = held(reason, Origin::Check);
                assert_eq!(case(&hold, found, true, true, "d1"), Keep, "{reason:?}");
            }
        }
    }

    /// Rule 4: an unrecognised hold is replaced by a known reading and never
    /// lifted.
    fn an_unrecognised_hold() {
        let hold = held(HoldReason::Unrecognised, Origin::Turn);
        let signed_out = case(&hold, Found3::SignedOut, false, true, "d0");
        assert_eq!(signed_out, Set(HoldReason::SignedOut));
        let other = case(&hold, Found3::OtherSignIn, false, true, "d0");
        assert_eq!(other, Set(HoldReason::OtherSignIn));
        for found in [Found3::SignedIn, Found3::Unknown] {
            assert_eq!(case(&hold, found, true, true, "d1"), Keep, "{found:?}");
        }
        assert_eq!(case(&hold, Found3::SignedOut, false, false, "d0"), Keep);
    }

    /// Rule 5: a check-made hold ends with the assignment, whatever the
    /// check found.
    fn a_check_made_hold_ends_with_the_assignment() {
        for reason in [HoldReason::SignedOut, HoldReason::OtherSignIn] {
            all_found(&held(reason, Origin::Check), false, "d0", Lift);
            // A person's check ends it too: rule 5 comes before who asked.
            for found in ALL {
                let hold = held(reason, Origin::Check);
                assert_eq!(case(&hold, found, true, false, "d0"), Lift, "{found:?}");
            }
        }
        // A turn's hold is not a check's: found signed_out with nothing
        // assigned reads nothing to hold (rule 7), so it is kept, never lifted
        // by a reading that holds nothing.
        let turns = held(HoldReason::Refused, Origin::Turn);
        assert_eq!(case(&turns, Found3::SignedOut, false, false, "d0"), Keep);
    }

    /// Rule 7: the digest is the hold's own (or the hold has none).
    fn the_same_assignment() {
        let check = |reason| held(reason, Origin::Check);
        let turn = |reason| held(reason, Origin::Turn);
        let at = |hold: &Option<HoldView>, found, by_person, assigned| {
            case(hold, found, by_person, assigned, "d0")
        };
        let (signed_out, other) = (Found3::SignedOut, Found3::OtherSignIn);
        // found signed_out or other_sign_in while assigned
        assert_eq!(
            at(&check(HoldReason::SignedOut), signed_out, false, true),
            Keep
        );
        let set = Set(HoldReason::SignedOut);
        assert_eq!(
            at(&check(HoldReason::OtherSignIn), signed_out, false, true),
            set
        );
        // A check that is not a person's never replaces what a turn made or
        // the program hold set alone; a person's check does.
        let others = Set(HoldReason::OtherSignIn);
        for hold in [
            turn(HoldReason::OtherSignIn),
            turn(HoldReason::Refused),
            turn(HoldReason::AccountOnHold),
            turn(HoldReason::Organization),
            e1(HoldReason::Refused),
        ] {
            assert_eq!(at(&hold, signed_out, false, true), Keep, "{hold:?}");
            assert_eq!(at(&hold, other, false, true), Keep, "{hold:?}");
        }
        for hold in [
            turn(HoldReason::OtherSignIn),
            turn(HoldReason::Refused),
            turn(HoldReason::AccountOnHold),
            turn(HoldReason::Organization),
        ] {
            assert_eq!(at(&hold, signed_out, true, true), set, "{hold:?}");
        }
        assert_eq!(at(&e1(HoldReason::Refused), signed_out, true, true), set);
        assert_eq!(at(&e1(HoldReason::Refused), other, true, true), others);
        assert_eq!(at(&turn(HoldReason::Refused), other, true, true), others);
        // A turn's refusal, then an interval signed_out, then an interval
        // signed_in: it stays refused throughout.
        let refusal = turn(HoldReason::Refused);
        assert_eq!(at(&refusal, signed_out, false, true), Keep);
        assert_eq!(at(&refusal, Found3::SignedIn, false, true), Keep);
        assert_eq!(
            at(&check(HoldReason::OtherSignIn), other, false, true),
            Keep
        );
        // a turn's refusal is not a check's hold
        assert_eq!(at(&turn(HoldReason::Refused), other, false, false), Keep);
        // found signed_in: a check's own hold lifts, a turn's only by a person
        let signed_in = Found3::SignedIn;
        for reason in [HoldReason::SignedOut, HoldReason::OtherSignIn] {
            assert_eq!(at(&check(reason), signed_in, false, true), Lift);
        }
        for reason in [
            HoldReason::OtherSignIn,
            HoldReason::Refused,
            HoldReason::AccountOnHold,
            HoldReason::Organization,
        ] {
            assert_eq!(
                at(&turn(reason), signed_in, false, true),
                Keep,
                "{reason:?}"
            );
            assert_eq!(at(&turn(reason), signed_in, true, true), Lift, "{reason:?}");
        }
        // None never counts as a changed digest
        let own = e1(HoldReason::Refused);
        assert_eq!(case(&own, signed_in, false, true, "d9"), Keep);
        assert_eq!(case(&own, signed_in, true, true, "d9"), Lift);
        // unknown keeps
        let both = [check(HoldReason::SignedOut), turn(HoldReason::Refused)];
        for hold in both {
            assert_eq!(at(&hold, Found3::Unknown, true, true), Keep);
        }
    }

    /// Rule 6: the digest differs, so it is decided again as if there were
    /// no hold.
    fn the_assignment_changed() {
        let turn = |reason| held(reason, Origin::Turn);
        let at =
            |hold: &Option<HoldView>, found, assigned| case(hold, found, false, assigned, "d1");
        let refused = turn(HoldReason::Refused);
        assert_eq!(at(&refused, Found3::SignedIn, true), Lift);
        let signed_out = Set(HoldReason::SignedOut);
        assert_eq!(at(&refused, Found3::SignedOut, true), signed_out);
        // the same reason, a new `under`
        let was = held(HoldReason::SignedOut, Origin::Check);
        assert_eq!(at(&was, Found3::SignedOut, true), signed_out);
        let other = turn(HoldReason::OtherSignIn);
        assert_eq!(
            at(&other, Found3::OtherSignIn, true),
            Set(HoldReason::OtherSignIn)
        );
        // nothing assigned any more: the old hold ends
        assert_eq!(at(&refused, Found3::SignedOut, false), Lift);
        assert_eq!(at(&refused, Found3::OtherSignIn, false), Lift);
        // a check no person asked for still keeps it
        assert_eq!(at(&other, Found3::Unknown, true), Keep);
        // a person's check that could not tell ends an other_sign_in, whoever
        // made it: after a changed assignment it speaks of the old one
        assert_eq!(case(&other, Found3::Unknown, true, true, "d1"), Lift);
        let by_check = held(HoldReason::OtherSignIn, Origin::Check);
        assert_eq!(case(&by_check, Found3::Unknown, true, true, "d1"), Lift);
        // also when the assignment moved to the machine's own
        assert_eq!(case(&other, Found3::Unknown, true, false, "d1"), Lift);
        // a refusal keeps: Try again is its way out
        assert_eq!(case(&refused, Found3::Unknown, true, true, "d1"), Keep);
        // the same assignment: a person's check that cannot tell keeps it
        assert_eq!(case(&other, Found3::Unknown, true, true, "d0"), Keep);
        // a check begun under the old assignment says nothing of the new
        // one: the reconcile makes it `Basis::Assignment`, and it keeps the
        // hold for the follow-up check to decide
        let stale = decide(&HoldFacts {
            basis: Basis::Assignment,
            current: other.as_ref(),
            found: Found3::Unknown,
            by_person: true,
            assigned: true,
            gone_now: false,
            digest_now: "d1",
        });
        assert_eq!(stale, Keep);
    }

    /// Rules 1 and 2: `gone`, decided before the table.
    fn gone() {
        let at = |current: Option<HoldView>, gone_now, found| {
            decide(&HoldFacts {
                basis: Basis::Reading,
                current: current.as_ref(),
                found,
                by_person: false,
                assigned: true,
                gone_now,
                digest_now: "d0",
            })
        };
        let gone = Set(HoldReason::Gone);
        assert_eq!(at(None, true, Found3::Unknown), gone);
        // it replaces what a check or a turn held, an unrecognised word too
        for reason in [
            HoldReason::SignedOut,
            HoldReason::Refused,
            HoldReason::Unrecognised,
        ] {
            let hold = held(reason, Origin::Turn);
            assert_eq!(at(hold, true, Found3::SignedIn), gone, "{reason:?}");
        }
        // never E1's own, and already gone stays
        for reason in [HoldReason::Limit, HoldReason::Failing, HoldReason::Gone] {
            let hold = held(reason, Origin::Check);
            assert_eq!(at(hold, true, Found3::SignedIn), Keep, "{reason:?}");
        }
        // the pointer returned or another choice was made, and a check read
        // the assignment: signed_out and other_sign_in set theirs, signed_in
        // and unknown lift
        for (found, expected) in [
            (Found3::SignedIn, Lift),
            (Found3::Unknown, Lift),
            (Found3::SignedOut, Set(HoldReason::SignedOut)),
            (Found3::OtherSignIn, Set(HoldReason::OtherSignIn)),
        ] {
            let hold = held(HoldReason::Gone, Origin::Check);
            assert_eq!(at(hold, false, found), expected, "{found:?}");
        }
        gone_without_a_reading();
    }

    /// `gone` and no reading: Secrets heard from lift it, an assignment that
    /// leaves the program assigned does not, and one that assigns nothing
    /// does.
    fn gone_without_a_reading() {
        let at = |basis, assigned| {
            let hold = held(HoldReason::Gone, Origin::Check);
            decide(&HoldFacts {
                basis,
                current: hold.as_ref(),
                found: Found3::Unknown,
                by_person: false,
                assigned,
                gone_now: false,
                digest_now: "d0",
            })
        };
        assert_eq!(at(Basis::Pointer, true), Lift);
        assert_eq!(at(Basis::Pointer, false), Lift);
        assert_eq!(at(Basis::Assignment, true), Keep);
        assert_eq!(at(Basis::Assignment, false), Lift);
        // A reading of a program with nothing assigned holds nothing.
        for found in ALL {
            let hold = held(HoldReason::Gone, Origin::Check);
            let moved = decide(&HoldFacts {
                basis: Basis::Reading,
                current: hold.as_ref(),
                found,
                by_person: true,
                assigned: false,
                gone_now: false,
                digest_now: "d0",
            });
            assert_eq!(moved, Lift, "{found:?}");
        }
    }

    #[test]
    fn a_state_a_check_ends_in_is_read_as_one_of_four() {
        assert_eq!(Found3::from(SignInState::SignedIn), Found3::SignedIn);
        assert_eq!(Found3::from(SignInState::SignedOut), Found3::SignedOut);
        assert_eq!(Found3::from(SignInState::OtherSignIn), Found3::OtherSignIn);
        for state in [
            SignInState::Refused,
            SignInState::Unknown,
            SignInState::Unchecked,
        ] {
            assert_eq!(Found3::from(state), Found3::Unknown, "{state:?}");
        }
    }
}
