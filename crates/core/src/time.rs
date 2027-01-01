use crate::{Lang, Period, Since, Snapshot};
use jiff::{Timestamp, ToSpan, Zoned, tz::TimeZone};

const DAY: i64 = 86_400;
/// Room for the calendar steps taken around a moment, so none leaves jiff's range.
const MARGIN: i64 = 366 * DAY;

/// "Now", what each option of the period switch covers and the language dates are said in.
#[derive(Clone)]
pub struct Clock {
    pub now: i64,
    pub lang: Lang,
    last_visit: i64,
    today: Zoned,
    tz: TimeZone,
}

impl Clock {
    pub fn new(now: i64, last_visit: i64, tz: TimeZone, lang: Lang) -> Self {
        let now = clamped(now);
        let today = local(now, &tz).start_of_day().expect("midnight exists");
        Self { now, lang, last_visit, today, tz }
    }

    pub fn of(snapshot: &Snapshot, lang: Lang) -> Self {
        Self::new(snapshot.now, snapshot.last_visit, TimeZone::system(), lang)
    }

    /// Weeks start on Monday, and both weeks and months follow the calendar.
    pub fn period(&self, since: Since) -> Period {
        let at = |day: &Zoned| day.timestamp().as_second();
        let monday = &self.today - i64::from(self.today.weekday().to_monday_zero_offset()).days();
        let month = self.today.first_of_month().expect("every month has a first day");
        let (from, to) = match since {
            Since::LastVisit => (self.last_visit, i64::MAX),
            Since::Today => (at(&self.today), i64::MAX),
            Since::Day => (self.now - DAY, i64::MAX),
            Since::ThisWeek => (at(&monday), i64::MAX),
            Since::LastWeek => (at(&(&monday - 7.days())), at(&monday)),
            Since::ThisMonth => (at(&month), i64::MAX),
            Since::LastMonth => (at(&(&month - 1.month())), at(&month)),
        };
        Period { from, to }
    }

    /// The same stretch of the week before, so a week in progress is compared fairly.
    pub(crate) fn week_before(&self, since: Since) -> Option<Period> {
        let week = self.period(since);
        let to = match since {
            Since::ThisWeek => self.now,
            Since::LastWeek => week.to,
            _ => return None,
        };
        Some(Period { from: week.from - 7 * DAY, to: to - 7 * DAY })
    }

    pub fn hour(&self, t: i64) -> String {
        local(t, &self.tz).strftime("%H:%M").to_string()
    }

    /// "since yesterday 13:46": an hour alone does not say of which day.
    pub fn since_visit(&self) -> String {
        let t = self.last_visit;
        let days = (self.today.date() - local(t, &self.tz).date()).get_days();
        let day = match days {
            ..=0 => self.lang.today().to_lowercase(),
            1 => self.lang.yesterday().to_lowercase(),
            _ => self.day(t),
        };
        self.lang.since_moment(&format!("{day} {}", self.hour(t)))
    }

    /// The period as the board says it.
    pub fn named(&self, since: Since) -> String {
        match since {
            Since::LastVisit => self.since_visit(),
            _ => self.lang.since(since).into(),
        }
    }

    /// Day and hour, the same in every language.
    pub fn stamp(&self, t: i64) -> String {
        local(t, &self.tz).strftime("%Y-%m-%d %H:%M").to_string()
    }

    /// Calendar day of `t`, usable as a grouping key.
    pub fn day(&self, t: i64) -> String {
        let d = local(t, &self.tz);
        let weekday = d.weekday().to_monday_zero_offset() as usize;
        let date = self.lang.date(weekday, d.day(), d.month() as usize - 1);
        if self.is_today(t) {
            format!("{}, {date}", self.lang.today())
        } else if d.date() == (&self.today - 1.day()).date() {
            format!("{}, {date}", self.lang.yesterday())
        } else if d.year() != self.today.year() {
            format!("{date} {}", d.year())
        } else {
            date
        }
    }

    pub fn is_today(&self, t: i64) -> bool {
        local(t, &self.tz).date() == self.today.date()
    }

    pub fn age(&self, t: i64) -> String {
        self.span(self.now.saturating_sub(t))
    }

    /// A length of time in its largest unit.
    pub fn span(&self, seconds: i64) -> String {
        let s = seconds.max(0);
        if s < 3600 {
            format!("{} min", (s / 60).max(1))
        } else if s < 2 * DAY {
            format!("{} h", s / 3600)
        } else {
            self.lang.days((s / DAY) as usize)
        }
    }
}

fn clamped(t: i64) -> i64 {
    t.clamp(Timestamp::MIN.as_second() + MARGIN, Timestamp::MAX.as_second() - MARGIN)
}

fn timestamp(t: i64) -> Timestamp {
    Timestamp::from_second(clamped(t)).expect("clamped timestamp in range")
}

fn local(t: i64, tz: &TimeZone) -> Zoned {
    timestamp(t).to_zoned(tz.clone())
}

/// A date as GitHub writes it.
pub fn epoch(text: &str) -> Option<i64> {
    text.parse::<Timestamp>().ok().map(Timestamp::as_second)
}

pub fn iso(t: i64) -> String {
    timestamp(t).to_string()
}

/// The oldest moment the board looks at: last month, and the week before it to compare.
pub fn oldest_shown(now: i64) -> i64 {
    let clock = Clock::new(now, now, TimeZone::system(), Lang::En);
    clock.period(Since::LastMonth).from - 8 * DAY
}
