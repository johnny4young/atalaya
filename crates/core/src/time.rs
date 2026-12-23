use crate::{Lang, Since, Snapshot};
use jiff::{Timestamp, ToSpan, Zoned, tz::TimeZone};

const DAY: i64 = 86_400;

/// "Now", the three starting points of the period switch and the language dates are said in.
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
        let today = local(now, &tz).start_of_day().expect("midnight exists");
        Self { now, lang, last_visit, today, tz }
    }

    pub fn of(snapshot: &Snapshot, lang: Lang) -> Self {
        Self::new(snapshot.now, snapshot.last_visit, TimeZone::system(), lang)
    }

    pub fn from(&self, since: Since) -> i64 {
        match since {
            Since::LastVisit => self.last_visit,
            Since::Today => self.today.timestamp().as_second(),
            Since::Week => (&self.today - 6.days()).timestamp().as_second(),
        }
    }

    pub fn days_since(&self, t: i64) -> i64 {
        (self.now - t) / DAY
    }

    pub fn hour(&self, t: i64) -> String {
        local(t, &self.tz).strftime("%H:%M").to_string()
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
        } else {
            date
        }
    }

    pub fn is_today(&self, t: i64) -> bool {
        local(t, &self.tz).date() == self.today.date()
    }

    pub fn age(&self, t: i64) -> String {
        self.span(self.now - t)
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

fn local(t: i64, tz: &TimeZone) -> Zoned {
    Timestamp::from_second(t).expect("timestamp in range").to_zoned(tz.clone())
}
