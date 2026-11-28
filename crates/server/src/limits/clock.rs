//! The wall clock the limits read: the time now, and where a local day and
//! week begin and end, so a token budget's day runs from local midnight to
//! midnight and its week from Monday.

#[cfg(feature = "test-util")]
use std::sync::{Mutex, MutexGuard};

#[cfg(feature = "test-util")]
use chrono::FixedOffset;
use chrono::{
    DateTime, Datelike, Days, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta,
    TimeZone, Utc,
};

/// Where the limits read the time, and the local calendar their days and
/// weeks follow.
pub trait WallClock: Send + Sync + 'static {
    /// The time now.
    fn now(&self) -> DateTime<Utc>;
    /// The calendar date of `at` where the clock is.
    fn local_date(&self, at: DateTime<Utc>) -> NaiveDate;
    /// The first moment of local `date`: midnight, or the first time that exists that day.
    fn start_of(&self, date: NaiveDate) -> DateTime<Utc>;
}

/// The machine's clock, in its time zone.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl WallClock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn local_date(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&Local).date_naive()
    }

    fn start_of(&self, date: NaiveDate) -> DateTime<Utc> {
        first_moment(date, |local| {
            Local
                .from_local_datetime(&local)
                .map(|t| t.with_timezone(&Utc))
        })
    }
}

/// A clock that stands still until a test moves it, at a fixed offset from
/// UTC.
#[cfg(feature = "test-util")]
#[derive(Debug)]
pub struct FixedClock {
    now: Mutex<DateTime<Utc>>,
    offset: FixedOffset,
}

#[cfg(feature = "test-util")]
impl FixedClock {
    pub fn new(now: DateTime<Utc>, offset: FixedOffset) -> Self {
        Self {
            now: Mutex::new(now),
            offset,
        }
    }

    /// The time is `now` from here on.
    pub fn set(&self, now: DateTime<Utc>) {
        *self.lock() = now;
    }

    /// Moves the time on by `by`.
    pub fn advance(&self, by: TimeDelta) {
        *self.lock() += by;
    }

    fn lock(&self) -> MutexGuard<'_, DateTime<Utc>> {
        // Nothing under the lock can leave the time half written.
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(feature = "test-util")]
impl WallClock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        *self.lock()
    }

    fn local_date(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&self.offset).date_naive()
    }

    fn start_of(&self, date: NaiveDate) -> DateTime<Utc> {
        first_moment(date, |local| {
            self.offset
                .from_local_datetime(&local)
                .map(|t| t.with_timezone(&Utc))
        })
    }
}

/// A span of time, from `from` (included) to `to` (not included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

/// From the start of `at`'s local day to the start of the next.
pub fn day_of(clock: &dyn WallClock, at: DateTime<Utc>) -> Period {
    let date = clock.local_date(at);
    Period {
        from: clock.start_of(date),
        to: clock.start_of(date.succ_opt().unwrap_or(NaiveDate::MAX)),
    }
}

/// From the start of the Monday of `at`'s local week to the start of the next Monday.
pub fn week_of(clock: &dyn WallClock, at: DateTime<Utc>) -> Period {
    let date = clock.local_date(at);
    let since_monday = Days::new(date.weekday().num_days_from_monday().into());
    let monday = date
        .checked_sub_days(since_monday)
        .unwrap_or(NaiveDate::MIN);
    let next_monday = monday
        .checked_add_days(Days::new(7))
        .unwrap_or(NaiveDate::MAX);
    Period {
        from: clock.start_of(monday),
        to: clock.start_of(next_monday),
    }
}

/// How far past midnight [`first_moment`] looks for a time that exists: the
/// whole day, and the next for a day the time zone skipped.
const SEARCH_MINUTES: i64 = 2 * 24 * 60;

/// The first moment of `date` that `resolve` (a local-time lookup) says exists:
/// `Single(t)` is `t`, `Ambiguous(a, b)` is the earlier of `a` and `b` (chrono's
/// `Local` gives the later first when the clocks go back), and `None` (a gap)
/// tries each following minute of the day.
///
/// A day the time zone skipped whole starts where the next day does, so the
/// day before it ends there. When no minute resolves at all (the time zone
/// cannot be read), midnight is read as UTC.
pub fn first_moment(
    date: NaiveDate,
    resolve: impl Fn(NaiveDateTime) -> LocalResult<DateTime<Utc>>,
) -> DateTime<Utc> {
    let midnight = date.and_time(NaiveTime::MIN);
    (0..SEARCH_MINUTES)
        .map_while(|minute| midnight.checked_add_signed(TimeDelta::minutes(minute)))
        .find_map(|local| match resolve(local) {
            LocalResult::Single(t) => Some(t),
            LocalResult::Ambiguous(a, b) => Some(a.min(b)),
            LocalResult::None => None,
        })
        .unwrap_or_else(|| midnight.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, NaiveTime, TimeZone, Timelike};

    fn t(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    /// No local time from 00:00 to 00:59; from 01:00 on, three hours west of
    /// UTC.
    fn gap_until_one(local: NaiveDateTime) -> LocalResult<DateTime<Utc>> {
        if local.hour() < 1 {
            return LocalResult::None;
        }
        FixedOffset::west_opt(3 * 3600)
            .unwrap()
            .from_local_datetime(&local)
            .map(|t| t.with_timezone(&Utc))
    }

    #[cfg(feature = "test-util")]
    #[test]
    fn the_day_and_the_week_of_a_time_west_and_east_of_utc() {
        let west = FixedClock::new(
            t("2026-11-28T15:04:05Z"),
            FixedOffset::west_opt(5 * 3600).unwrap(),
        );
        let east = FixedClock::new(
            t("2026-11-28T15:04:05Z"),
            FixedOffset::east_opt(9 * 3600).unwrap(),
        );
        for (clock, at, day, week) in [
            // Monday 00:00:30 local, west
            (
                &west,
                "2026-11-30T05:00:30Z",
                ("2026-11-30T05:00:00Z", "2026-12-01T05:00:00Z"),
                ("2026-11-30T05:00:00Z", "2026-12-07T05:00:00Z"),
            ),
            // Sunday 23:59:30 local, west
            (
                &west,
                "2026-11-30T04:59:30Z",
                ("2026-11-29T05:00:00Z", "2026-11-30T05:00:00Z"),
                ("2026-11-23T05:00:00Z", "2026-11-30T05:00:00Z"),
            ),
            // Monday 00:00:30 local, east
            (
                &east,
                "2026-11-29T15:00:30Z",
                ("2026-11-29T15:00:00Z", "2026-11-30T15:00:00Z"),
                ("2026-11-29T15:00:00Z", "2026-12-06T15:00:00Z"),
            ),
            // Sunday 23:59:30 local, east
            (
                &east,
                "2026-11-29T14:59:30Z",
                ("2026-11-28T15:00:00Z", "2026-11-29T15:00:00Z"),
                ("2026-11-22T15:00:00Z", "2026-11-29T15:00:00Z"),
            ),
        ] {
            assert_eq!(
                day_of(clock, t(at)),
                Period {
                    from: t(day.0),
                    to: t(day.1)
                },
                "{at}"
            );
            assert_eq!(
                week_of(clock, t(at)),
                Period {
                    from: t(week.0),
                    to: t(week.1)
                },
                "{at}"
            );
        }
    }

    #[test]
    fn where_midnight_does_not_exist_the_day_starts_at_the_first_time_that_does() {
        assert_eq!(
            first_moment(date(2026, 11, 1), gap_until_one),
            t("2026-11-01T04:00:00Z")
        );

        // Where midnight happens twice the day starts at the earlier, in
        // whichever order the lookup gives them: chrono's `Local` gives the
        // later first when the clocks go back.
        let (earlier, later) = (t("2026-11-01T03:00:00Z"), t("2026-11-01T04:00:00Z"));
        for (first, second) in [(earlier, later), (later, earlier)] {
            let midnight_twice = move |local: NaiveDateTime| {
                if local.time() == NaiveTime::MIN {
                    LocalResult::Ambiguous(first, second)
                } else {
                    LocalResult::None
                }
            };
            assert_eq!(
                first_moment(date(2026, 11, 1), midnight_twice),
                earlier,
                "Ambiguous({first}, {second})"
            );
        }

        // A day the time zone skipped whole starts where the next day does.
        let skipped = |local: NaiveDateTime| {
            if local.date() == date(2026, 11, 1) {
                LocalResult::None
            } else {
                LocalResult::Single(local.and_utc())
            }
        };
        assert_eq!(
            first_moment(date(2026, 11, 1), skipped),
            t("2026-11-02T00:00:00Z")
        );

        // A time zone that cannot be read at all: midnight, read as UTC.
        assert_eq!(
            first_moment(date(2026, 11, 1), |_| LocalResult::None),
            t("2026-11-01T00:00:00Z")
        );
    }

    #[cfg(feature = "test-util")]
    #[test]
    fn a_fixed_clock_moves_only_when_told() {
        let clock = FixedClock::new(
            t("2026-11-28T15:04:05Z"),
            FixedOffset::west_opt(5 * 3600).unwrap(),
        );
        assert_eq!(clock.now(), t("2026-11-28T15:04:05Z"));
        clock.advance(TimeDelta::seconds(90));
        assert_eq!(clock.now(), t("2026-11-28T15:05:35Z"));
        clock.set(t("2026-11-30T05:00:00Z"));
        assert_eq!(clock.now(), t("2026-11-30T05:00:00Z"));
        assert_eq!(clock.local_date(clock.now()), date(2026, 11, 30));
        assert_eq!(
            clock.start_of(date(2026, 11, 30)),
            t("2026-11-30T05:00:00Z")
        );
    }

    /// A time zone with summer time, made by hand: five hours west of UTC in
    /// winter, four in summer. Summer starts at local midnight on Sunday
    /// 2026-03-08 (00:00 to 00:59 does not exist that day) and ends at 01:00
    /// summer time on Sunday 2026-11-01, when the clocks go back to midnight
    /// (00:00 to 00:59 happens twice).
    struct SummerTime;

    impl SummerTime {
        fn winter() -> FixedOffset {
            FixedOffset::west_opt(5 * 3600).unwrap()
        }

        fn summer() -> FixedOffset {
            FixedOffset::west_opt(4 * 3600).unwrap()
        }

        /// The offset in force at `at`.
        fn offset_at(at: DateTime<Utc>) -> FixedOffset {
            if (t("2026-03-08T05:00:00Z")..t("2026-11-01T05:00:00Z")).contains(&at) {
                Self::summer()
            } else {
                Self::winter()
            }
        }

        /// Each offset's reading of `local` that is in force at the instant
        /// it names; two are given later first, as chrono's `Local` does.
        fn resolve(local: NaiveDateTime) -> LocalResult<DateTime<Utc>> {
            let mut found: Vec<DateTime<Utc>> = [Self::winter(), Self::summer()]
                .into_iter()
                .filter_map(|offset| {
                    let at = offset.from_local_datetime(&local).single()?;
                    let at = at.with_timezone(&Utc);
                    (Self::offset_at(at) == offset).then_some(at)
                })
                .collect();
            found.sort_by(|a, b| b.cmp(a));
            match found.as_slice() {
                [] => LocalResult::None,
                [at] => LocalResult::Single(*at),
                [later, earlier] => LocalResult::Ambiguous(*later, *earlier),
                _ => unreachable!("two offsets give at most two instants"),
            }
        }
    }

    impl WallClock for SummerTime {
        fn now(&self) -> DateTime<Utc> {
            t("2026-11-01T05:30:00Z")
        }

        fn local_date(&self, at: DateTime<Utc>) -> NaiveDate {
            at.with_timezone(&Self::offset_at(at)).date_naive()
        }

        fn start_of(&self, date: NaiveDate) -> DateTime<Utc> {
            first_moment(date, Self::resolve)
        }
    }

    #[test]
    fn across_summer_time_a_day_is_23_or_25_hours_and_a_week_167_or_169() {
        let clock = SummerTime;
        for (at, day_hours, week_hours) in [
            // Sunday 2026-03-08: midnight does not exist, the day starts at
            // 01:00 summer time; its first moment, its middle, its last second.
            ("2026-03-08T05:00:00Z", 23, 167),
            ("2026-03-08T17:00:00Z", 23, 167),
            ("2026-03-09T03:59:59Z", 23, 167),
            // Sunday 2026-11-01: midnight happens twice, the day starts at
            // the first; 00:30 the first time and the second.
            ("2026-11-01T04:00:00Z", 25, 169),
            ("2026-11-01T04:30:00Z", 25, 169),
            ("2026-11-01T05:30:00Z", 25, 169),
            ("2026-11-02T04:59:59Z", 25, 169),
        ] {
            let at = t(at);
            let day = day_of(&clock, at);
            let week = week_of(&clock, at);
            for (name, period, hours) in [("day", day, day_hours), ("week", week, week_hours)] {
                assert!(
                    period.from <= at && at < period.to,
                    "the {name} of {at} holds it: {period:?}"
                );
                assert_eq!(
                    period.to - period.from,
                    TimeDelta::hours(hours),
                    "the {name} of {at}"
                );
            }
            // Each starts where the one before ends and ends where the next
            // starts.
            let second = TimeDelta::seconds(1);
            assert_eq!(day_of(&clock, day.from - second).to, day.from);
            assert_eq!(day_of(&clock, day.to).from, day.to);
            assert_eq!(week_of(&clock, week.from - second).to, week.from);
            assert_eq!(week_of(&clock, week.to).from, week.to);
        }
        let period = |from, to| Period {
            from: t(from),
            to: t(to),
        };
        let (spring, autumn) = (t("2026-03-08T17:00:00Z"), t("2026-11-01T05:30:00Z"));
        assert_eq!(
            day_of(&clock, spring),
            period("2026-03-08T05:00:00Z", "2026-03-09T04:00:00Z")
        );
        assert_eq!(
            day_of(&clock, autumn),
            period("2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z")
        );
        assert_eq!(
            week_of(&clock, spring),
            period("2026-03-02T05:00:00Z", "2026-03-09T04:00:00Z")
        );
        assert_eq!(
            week_of(&clock, autumn),
            period("2026-10-26T04:00:00Z", "2026-11-02T05:00:00Z")
        );
    }
}
