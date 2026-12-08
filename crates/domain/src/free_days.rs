//! Study-free days: weekdays that repeat every week (every Sunday) and single dates.
//!
//! A free day is a promise to the learner, not a lock: studying on it is still allowed. The app
//! keeps reviews off it ([`FreeDays::shift_interval`]), sends no reminder on it and does not let it
//! break the streak. Reviews scheduled before a day became free move off it when the free days
//! change ([`FreeDays::moved_due_day`]), and on a free day the reviews due by its end (the backlog
//! included) move to the next study days ([`FreeDays::backlog_days`]).

use std::collections::BTreeSet;

use crate::calendar::StudyDay;

/// Largest number of days a review is moved away from a free day, in each direction.
pub const MAX_SHIFT_DAYS: u32 = 3;

/// How far ahead [`FreeDays::next_study_days`] looks for a day that is not free.
pub const SEARCH_DAYS: i64 = 14;

/// Weekdays are ISO numbers, 1 = Monday … 7 = Sunday; dates are study days.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FreeDays {
    /// Bit `n - 1` set = ISO weekday `n` is free.
    weekdays: u8,
    dates: BTreeSet<StudyDay>,
}

impl FreeDays {
    /// `weekdays` outside 1–7 are ignored.
    pub fn new(
        weekdays: impl IntoIterator<Item = u8>,
        dates: impl IntoIterator<Item = StudyDay>,
    ) -> Self {
        let weekdays = weekdays
            .into_iter()
            .filter(|day| (1..=7).contains(day))
            .fold(0u8, |mask, day| mask | (1 << (day - 1)));
        Self {
            weekdays,
            dates: dates.into_iter().collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.weekdays == 0 && self.dates.is_empty()
    }

    /// Stable text of the free days, for tokens that must change when they change.
    pub fn fingerprint(&self) -> String {
        let dates: Vec<String> = self.dates.iter().map(|day| day.0.to_string()).collect();
        format!("{}:{}", self.weekdays, dates.join(","))
    }

    /// ISO weekday (1 = Monday) of a study day; 1970-01-01 was a Thursday.
    pub fn weekday(day: StudyDay) -> u8 {
        (day.0 + 3).rem_euclid(7) as u8 + 1
    }

    pub fn is_free(&self, day: StudyDay) -> bool {
        self.weekdays & (1 << (Self::weekday(day) - 1)) != 0 || self.dates.contains(&day)
    }

    /// Every weekday is free: nothing can be moved, so free days are not applied to scheduling.
    fn whole_week(&self) -> bool {
        self.weekdays == 0b0111_1111
    }

    /// Free days apply to scheduling: some day is free and not every weekday is.
    pub fn moves_reviews(&self) -> bool {
        !self.is_empty() && !self.whole_week()
    }

    /// Up to `count` days after `day` that are not free, nearest first, looked for within
    /// [`SEARCH_DAYS`]. Empty when free days do not move reviews.
    pub fn next_study_days(&self, day: StudyDay, count: usize) -> Vec<StudyDay> {
        if !self.moves_reviews() {
            return Vec::new();
        }
        (1..=SEARCH_DAYS)
            .map(|offset| day.plus(offset))
            .filter(|candidate| !self.is_free(*candidate))
            .take(count)
            .collect()
    }

    /// Study days for a backlog of `count` reviews due by the end of free `today`, most overdue
    /// first: spread evenly over the next [`MAX_SHIFT_DAYS`] study days, so the day after a free
    /// day is not one big pile. Empty when today is not free or nothing can move.
    pub fn backlog_days(&self, today: StudyDay, count: usize) -> Vec<StudyDay> {
        if count == 0 || !self.is_free(today) {
            return Vec::new();
        }
        let days = self.next_study_days(today, MAX_SHIFT_DAYS as usize);
        if days.is_empty() {
            return Vec::new();
        }
        (0..count)
            .map(|index| days[index * days.len() / count])
            .collect()
    }

    /// The day a review already scheduled for `due`, after `today`, moves to when `due` is free
    /// ([`Self::shift_interval`]); `None` when it stays.
    pub fn moved_due_day(&self, today: StudyDay, due: StudyDay) -> Option<StudyDay> {
        let days = u32::try_from(due.0 - today.0)
            .ok()
            .filter(|days| *days > 0)?;
        let shifted = self.shift_interval(today, days, days + MAX_SHIFT_DAYS);
        (shifted != days).then(|| today.plus(i64::from(shifted)))
    }

    /// A review interval of `days` from `today` moved off a free day: the nearest day that is not
    /// free, at most [`MAX_SHIFT_DAYS`] away, earlier first (an earlier review costs a little
    /// workload, a later one costs recall). Never today and never above `maximum_days`. When no
    /// nearby day is free of study, the interval stays.
    pub fn shift_interval(&self, today: StudyDay, days: u32, maximum_days: u32) -> u32 {
        if days == 0 || self.is_empty() || self.whole_week() {
            return days;
        }
        if !self.is_free(today.plus(i64::from(days))) {
            return days;
        }
        for offset in 1..=MAX_SHIFT_DAYS {
            if let Some(earlier) = days.checked_sub(offset)
                && earlier >= 1
                && !self.is_free(today.plus(i64::from(earlier)))
            {
                return earlier;
            }
            let later = days + offset;
            if later <= maximum_days.max(days) && !self.is_free(today.plus(i64::from(later))) {
                return later;
            }
        }
        days
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-11-22 is a Sunday.
    fn date(text: &str) -> StudyDay {
        StudyDay::from_iso_date(text).unwrap()
    }

    #[test]
    fn iso_dates_round_trip() {
        assert_eq!(date("2026-11-22").iso_date(), "2026-11-22");
        assert_eq!(StudyDay::from_iso_date("2026-2-1"), None);
        assert_eq!(StudyDay::from_iso_date("2026-02-30"), None);
    }

    #[test]
    fn weekdays_follow_iso_numbering() {
        assert_eq!(FreeDays::weekday(StudyDay(0)), 4); // Thursday
        assert_eq!(FreeDays::weekday(date("2026-11-22")), 7);
        assert_eq!(FreeDays::weekday(date("2026-11-23")), 1);
    }

    #[test]
    fn a_weekday_repeats_every_week_and_a_date_once() {
        let free = FreeDays::new([7], [date("2026-12-24")]);
        assert!(free.is_free(date("2026-11-22")));
        assert!(free.is_free(date("2026-11-29")));
        assert!(!free.is_free(date("2026-11-23")));
        assert!(free.is_free(date("2026-12-24")));
        assert!(!free.is_free(date("2027-12-24")));
    }

    #[test]
    fn out_of_range_weekdays_are_ignored() {
        assert!(FreeDays::new([0, 8], []).is_empty());
    }

    #[test]
    fn a_review_on_a_free_day_moves_to_the_nearest_day_earlier_first() {
        let friday = date("2026-11-20");
        let sunday_only = FreeDays::new([7], []);
        // Friday + 2 = Sunday → Saturday (1 day earlier).
        assert_eq!(sunday_only.shift_interval(friday, 2, 36_500), 1);
        // Friday + 9 = Sunday → Saturday.
        assert_eq!(sunday_only.shift_interval(friday, 9, 36_500), 8);
        // Not a free day: unchanged.
        assert_eq!(sunday_only.shift_interval(friday, 3, 36_500), 3);
    }

    #[test]
    fn a_review_never_moves_to_today_and_goes_later_instead() {
        let saturday = date("2026-11-21");
        let sunday_only = FreeDays::new([7], []);
        // Saturday + 1 = Sunday; 0 days would be today → Monday.
        assert_eq!(sunday_only.shift_interval(saturday, 1, 36_500), 2);
    }

    #[test]
    fn a_weekend_moves_a_saturday_review_to_friday() {
        let thursday = date("2026-11-19");
        let weekend = FreeDays::new([6, 7], []);
        assert_eq!(weekend.shift_interval(thursday, 2, 36_500), 1);
        // Sunday: Saturday is free too, Monday is one day later.
        assert_eq!(weekend.shift_interval(thursday, 3, 36_500), 4);
    }

    #[test]
    fn the_maximum_interval_is_kept() {
        let saturday = date("2026-11-21");
        let sunday_only = FreeDays::new([7], []);
        assert_eq!(sunday_only.shift_interval(saturday, 1, 1), 1);
    }

    #[test]
    fn a_backlog_on_a_free_day_spreads_over_the_next_study_days() {
        let sunday = date("2026-11-22");
        let sundays = FreeDays::new([7], []);
        let days = sundays.backlog_days(sunday, 6);
        let (mon, tue, wed) = (date("2026-11-23"), date("2026-11-24"), date("2026-11-25"));
        assert_eq!(days, [mon, mon, tue, tue, wed, wed]);
        // One card goes to the next study day.
        assert_eq!(sundays.backlog_days(sunday, 1), [mon]);
        // Not a free day: nothing moves.
        assert!(sundays.backlog_days(mon, 3).is_empty());
        // A free weekend after Friday's free date skips to Monday.
        let long = FreeDays::new([6, 7], [date("2026-11-20")]);
        assert_eq!(long.backlog_days(date("2026-11-20"), 1), [mon]);
        assert!(FreeDays::new(1..=7, []).backlog_days(sunday, 2).is_empty());
    }

    #[test]
    fn a_review_already_due_on_a_free_day_moves() {
        let friday = date("2026-11-20");
        let sundays = FreeDays::new([7], []);
        assert_eq!(
            sundays.moved_due_day(friday, date("2026-11-22")),
            Some(date("2026-11-21"))
        );
        assert_eq!(sundays.moved_due_day(friday, date("2026-11-23")), None);
        // Today and the past are the backlog's, not this rule's.
        assert_eq!(
            sundays.moved_due_day(date("2026-11-22"), date("2026-11-22")),
            None
        );
        assert_eq!(sundays.moved_due_day(friday, date("2026-11-15")), None);
        // Tomorrow is free and today is not a target: the day after it.
        assert_eq!(
            sundays.moved_due_day(date("2026-11-21"), date("2026-11-22")),
            Some(date("2026-11-23"))
        );
    }

    #[test]
    fn a_whole_free_week_changes_nothing() {
        let free = FreeDays::new(1..=7, []);
        assert_eq!(free.shift_interval(date("2026-11-20"), 2, 36_500), 2);
    }
}
