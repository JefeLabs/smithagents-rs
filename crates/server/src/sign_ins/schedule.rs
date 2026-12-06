//! When the sign-in service looks again: the pure rules of the schedule.
//!
//! A row is checked at the start, one interval after its last check, a
//! moment after something it reads changed, and whenever a person asks. A
//! row whose check could not tell (`unknown`) waits twice as long each time,
//! up to four hours, so a service that is down is not asked every interval.
//! Nothing here reads a clock or runs a check: the loop in
//! [`super`] does, with these.

use std::time::Duration;

use smithagents_core::sign_ins::SignInState;
use tokio::time::Instant;

/// A row is not checked again by an interval or a change within this long of
/// its last check.
pub const RECENT: Duration = Duration::from_secs(60);
/// A change is checked this long after the last change.
pub const CHANGE_QUIET: Duration = Duration::from_secs(2);
/// A row's change checks are at least this far apart.
pub const CHANGE_GAP: Duration = Duration::from_secs(30);
/// The longest a row that keeps ending `unknown` waits (an interval longer
/// than this is waited as it is).
pub const MAX_BACK_OFF: Duration = Duration::from_secs(4 * 60 * 60);

/// What started a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The service started.
    Start,
    /// A row's interval came.
    Interval,
    /// Something a row reads changed.
    Change,
    /// A person asked.
    Request,
}

/// What the schedule remembers of one row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowTimes {
    /// When its last check ended.
    pub last_end: Option<Instant>,
    /// How long after that end its next interval check is due.
    pub wait: Option<Duration>,
    /// When something it reads last changed, while no change check has been
    /// started for it.
    pub changed_at: Option<Instant>,
    /// When its last check started by a change ended.
    pub last_change_check: Option<Instant>,
}

/// The wait before the next interval check, after a check by `trigger` that
/// ended `ended`. A person's check, a change, the start or an end other than
/// `unknown` gives `interval`; a row that ended `unknown` again waits twice
/// its last wait, up to [`MAX_BACK_OFF`] (or `interval`, if longer).
pub fn next_wait(
    interval: Duration,
    previous: Option<Duration>,
    ended: SignInState,
    trigger: Trigger,
) -> Duration {
    if ended != SignInState::Unknown || trigger != Trigger::Interval {
        return interval;
    }
    let doubled = previous.unwrap_or(interval).saturating_mul(2);
    doubled.min(MAX_BACK_OFF.max(interval))
}

/// When the row's next interval check is due; `None` with no interval. Never
/// before [`RECENT`] after its last check.
pub fn interval_due(
    times: &RowTimes,
    interval: Option<Duration>,
    started: Instant,
) -> Option<Instant> {
    let interval = interval?;
    let due = times.last_end.unwrap_or(started) + times.wait.unwrap_or(interval);
    Some(match times.last_end {
        Some(end) => due.max(end + RECENT),
        None => due,
    })
}

/// When the row's change check is due; `None` with no change waiting. It is
/// [`CHANGE_QUIET`] after the last change, [`CHANGE_GAP`] after the last
/// change check and [`RECENT`] after the last check, whichever is last: a
/// change within a minute of a check is deferred, not dropped.
pub fn change_due(times: &RowTimes) -> Option<Instant> {
    let mut due = times.changed_at? + CHANGE_QUIET;
    if let Some(at) = times.last_change_check {
        due = due.max(at + CHANGE_GAP);
    }
    if let Some(at) = times.last_end {
        due = due.max(at + RECENT);
    }
    Some(due)
}

/// The row's next check: when it is due and what starts it, the change's
/// when both fall at the same time; `None` with neither.
pub fn next_check(
    times: &RowTimes,
    interval: Option<Duration>,
    started: Instant,
) -> Option<(Instant, Trigger)> {
    let by_interval = interval_due(times, interval, started).map(|at| (at, Trigger::Interval));
    let by_change = change_due(times).map(|at| (at, Trigger::Change));
    match (by_interval, by_change) {
        (Some(interval), Some(change)) if interval.0 < change.0 => Some(interval),
        (interval, change) => change.or(interval),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn the_back_off_doubles_to_four_hours_and_anything_else_resets_it() {
        let mut wait = None;
        let mut seen = vec![];
        for _ in 0..6 {
            let w = next_wait(m(15), wait, SignInState::Unknown, Trigger::Interval);
            seen.push(w.as_secs() / 60);
            wait = Some(w);
        }
        // the first wait after a check that ended unknown doubles the interval
        assert_eq!(seen, [30, 60, 120, 240, 240, 240]);
        assert_eq!(
            next_wait(m(15), Some(m(240)), SignInState::Unknown, Trigger::Request),
            m(15)
        );
        assert_eq!(
            next_wait(
                m(15),
                Some(m(240)),
                SignInState::SignedOut,
                Trigger::Interval
            ),
            m(15)
        );
        assert_eq!(
            next_wait(
                m(1440),
                Some(m(1440)),
                SignInState::Unknown,
                Trigger::Interval
            ),
            m(1440)
        );
    }

    #[test]
    fn a_start_a_change_a_person_and_every_other_end_give_the_interval() {
        for trigger in [Trigger::Start, Trigger::Change, Trigger::Request] {
            assert_eq!(
                next_wait(m(15), Some(m(120)), SignInState::Unknown, trigger),
                m(15),
                "{trigger:?}"
            );
        }
        for ended in [
            SignInState::SignedIn,
            SignInState::SignedOut,
            SignInState::Refused,
            SignInState::OtherSignIn,
            SignInState::Unchecked,
        ] {
            assert_eq!(
                next_wait(m(30), Some(m(120)), ended, Trigger::Interval),
                m(30),
                "{ended:?}"
            );
        }
    }

    #[test]
    fn the_back_off_stops_at_four_hours_exactly() {
        // 120 minutes doubles to the cap, 240 stays there, and an interval
        // above the cap is the cap.
        let next = |previous| {
            next_wait(
                m(15),
                Some(previous),
                SignInState::Unknown,
                Trigger::Interval,
            )
        };
        assert_eq!(next(m(119)), m(238));
        assert_eq!(next(m(120)), m(240));
        assert_eq!(next(m(121)), m(240));
        assert_eq!(next(m(240)), m(240));
        assert_eq!(
            next_wait(m(240), None, SignInState::Unknown, Trigger::Interval),
            m(240)
        );
        assert_eq!(
            next_wait(m(1440), None, SignInState::Unknown, Trigger::Interval),
            m(1440)
        );
    }

    #[test]
    fn a_change_waits_two_seconds_thirty_between_and_sixty_after_a_check() {
        let t = Instant::now();
        let times = RowTimes {
            changed_at: Some(t),
            last_change_check: Some(t - Duration::from_secs(10)),
            last_end: Some(t - Duration::from_secs(5)),
            wait: None,
        };
        assert_eq!(change_due(&times), Some(t + Duration::from_secs(55)));
        let quiet = RowTimes {
            changed_at: Some(t),
            ..RowTimes::default()
        };
        assert_eq!(change_due(&quiet), Some(t + Duration::from_secs(2)));
        assert_eq!(change_due(&RowTimes::default()), None);
    }

    #[test]
    fn each_of_the_three_change_rules_can_be_the_one_that_binds() {
        let t = Instant::now();
        let with = |changed: u64, change_check: Option<u64>, end: Option<u64>| RowTimes {
            changed_at: Some(t + s(changed)),
            last_change_check: change_check.map(|n| t + s(n)),
            last_end: end.map(|n| t + s(n)),
            wait: None,
        };
        // the two quiet seconds
        assert_eq!(change_due(&with(100, Some(0), Some(0))), Some(t + s(102)));
        // thirty seconds between change checks
        assert_eq!(change_due(&with(100, Some(90), Some(0))), Some(t + s(120)));
        // sixty seconds after any check
        assert_eq!(change_due(&with(100, Some(0), Some(95))), Some(t + s(155)));
        // the edges of the sixty seconds: a check that ended at 44, 43, 42
        // and 41 s, the change at 100 s
        for (end, due) in [(44, 104), (43, 103), (42, 102), (41, 102)] {
            assert_eq!(
                change_due(&with(100, None, Some(end))),
                Some(t + s(due)),
                "a check ended at {end}"
            );
        }
    }

    #[test]
    fn the_interval_check_is_one_wait_after_the_last_end_or_the_start() {
        let t = Instant::now();
        let none = RowTimes::default();
        assert_eq!(interval_due(&none, Some(m(15)), t), Some(t + m(15)));
        assert_eq!(interval_due(&none, None, t), None);
        let ended = RowTimes {
            last_end: Some(t + m(3)),
            wait: Some(m(30)),
            ..RowTimes::default()
        };
        assert_eq!(interval_due(&ended, Some(m(15)), t), Some(t + m(33)));
        let no_wait = RowTimes {
            last_end: Some(t + m(3)),
            ..RowTimes::default()
        };
        assert_eq!(interval_due(&no_wait, Some(m(15)), t), Some(t + m(18)));
        assert_eq!(interval_due(&ended, None, t), None);
    }

    #[test]
    fn the_next_check_is_the_sooner_of_the_interval_and_the_change() {
        let t = Instant::now();
        let waiting = |changed: u64| RowTimes {
            changed_at: Some(t + s(changed)),
            ..RowTimes::default()
        };
        assert_eq!(next_check(&RowTimes::default(), None, t), None);
        assert_eq!(
            next_check(&RowTimes::default(), Some(m(15)), t),
            Some((t + m(15), Trigger::Interval))
        );
        assert_eq!(
            next_check(&waiting(10), Some(m(15)), t),
            Some((t + s(12), Trigger::Change))
        );
        assert_eq!(
            next_check(&waiting(10), None, t),
            Some((t + s(12), Trigger::Change))
        );
        // a change that falls after the interval check is not the next one
        assert_eq!(
            next_check(&waiting(15 * 60), Some(m(15)), t),
            Some((t + m(15), Trigger::Interval))
        );
        // the same moment: the change
        assert_eq!(
            next_check(&waiting(15 * 60 - 2), Some(m(15)), t),
            Some((t + m(15), Trigger::Change))
        );
    }

    #[test]
    fn an_interval_check_is_never_sooner_than_sixty_seconds_after_the_last() {
        let t = Instant::now();
        for (wait, due) in [(59, 60), (60, 60), (61, 61)] {
            let times = RowTimes {
                last_end: Some(t),
                wait: Some(s(wait)),
                ..RowTimes::default()
            };
            assert_eq!(
                interval_due(&times, Some(m(5)), t),
                Some(t + s(due)),
                "a wait of {wait} s"
            );
        }
    }
}
