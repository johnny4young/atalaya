use crate::{Since, Snapshot};
use jiff::{Timestamp, ToSpan, Zoned, civil::Weekday, tz::TimeZone};

const DAY: i64 = 86_400;

/// "Now" plus the three starting points of the period switch.
#[derive(Clone)]
pub struct Clock {
    pub now: i64,
    last_visit: i64,
    today: Zoned,
    tz: TimeZone,
}

impl Clock {
    pub fn new(now: i64, last_visit: i64, tz: TimeZone) -> Self {
        let today = local(now, &tz).start_of_day().expect("midnight exists");
        Self { now, last_visit, today, tz }
    }

    pub fn of(snapshot: &Snapshot) -> Self {
        Self::new(snapshot.now, snapshot.last_visit, TimeZone::system())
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

    /// Calendar day of `t`, usable as a grouping key.
    pub fn day(&self, t: i64) -> String {
        const MONTHS: [&str; 12] =
            ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
        let d = local(t, &self.tz);
        let weekday = match d.weekday() {
            Weekday::Monday => "lun",
            Weekday::Tuesday => "mar",
            Weekday::Wednesday => "mié",
            Weekday::Thursday => "jue",
            Weekday::Friday => "vie",
            Weekday::Saturday => "sáb",
            Weekday::Sunday => "dom",
        };
        let prefix = if d.date() == self.today.date() {
            "Hoy, "
        } else if d.date() == (&self.today - 1.day()).date() {
            "Ayer, "
        } else {
            ""
        };
        format!("{prefix}{weekday} {} {}", d.day(), MONTHS[d.month() as usize - 1])
    }

    pub fn age(&self, t: i64) -> String {
        let s = (self.now - t).max(0);
        if s < 3600 {
            format!("{} min", (s / 60).max(1))
        } else if s < 2 * DAY {
            format!("{} h", s / 3600)
        } else {
            format!("{} días", s / DAY)
        }
    }
}

fn local(t: i64, tz: &TimeZone) -> Zoned {
    Timestamp::from_second(t).expect("timestamp in range").to_zoned(tz.clone())
}
