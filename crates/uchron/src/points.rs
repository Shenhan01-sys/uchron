//! Points without being asked for: when `uchron watch` takes one by itself, which of them it lets go of, and which one
//! a time like "yesterday 14:00" means. Whoever forgot to take a point has nothing to go back to, so taking them
//! cannot be left to people.

use crate::{Res, record::Point};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use std::{collections::HashSet, sync::OnceLock, time::Duration};

/// How long a day is. The lab has shorter ones, to live through several nights within minutes.
pub fn day() -> f64 {
    static DAY: OnceLock<f64> = OnceLock::new();
    let told = || std::env::var("UCHRON_LAB_DAY").ok()?.parse::<f64>().ok().filter(|s| *s >= 1.0);
    *DAY.get_or_init(|| told().unwrap_or(86400.0))
}

/// What the gate says of a point that it does not know, or let go of.
pub fn unknown(id: &str) -> String {
    format!("no point {id} in this journal")
}

/// When to take a point, and for how long to keep it.
pub struct Plan {
    /// `None` when points are only taken by hand.
    pub every: Option<Duration>,
    /// Every point younger than this is kept,
    pub all: Duration,
    /// and then the first of each day, until it is as old as this.
    pub daily: Duration,
}

/// A length of time: a number and one of s, m, h and d.
pub fn span(text: &str) -> Res<Duration> {
    let wrong = || format!("a length of time is a number with s, m, h or d after it, such as 90m or 14d, not {text:?}");
    let unit = match text.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => day() as u64,
        _ => return Err(wrong().into()),
    };
    let n: u32 = text[..text.len() - 1].parse().map_err(|_| wrong())?;
    Ok(Duration::from_secs(u64::from(n) * unit))
}

/// A time as people write it, in this computer's time zone, as seconds since the epoch: whatever GNU date takes, such
/// as "yesterday 14:00", "last tuesday", "3 hours ago" or "2026-12-24 09:30". A time still to come is refused rather
/// than taken for the newest point: "tuesday" is the next one.
pub fn moment(text: &str, now: f64) -> Res<f64> {
    let read = parse_datetime::parse_datetime(text)
        .map_err(|_| format!("{text:?} is no point and no time. Say pnt_…, or a time such as \"yesterday 14:00\""))?;
    let at = read.unix_epoch_second() as f64 + f64::from(read.subsec_nanosecond()) / 1e9;
    if at > now + 1.0 {
        return Err(
            format!("{text:?} is {}, which is still to come. For days gone by, say \"last …\"", shown(at)).into()
        );
    }
    Ok(at)
}

/// A time still to come, as people write it.
pub fn deadline(text: &str, now: f64) -> Res<f64> {
    let read = parse_datetime::parse_datetime(text)
        .map_err(|_| format!("{text:?} is no time. Say 2027-01-31, or \"next friday 18:00\""))?;
    let at = read.unix_epoch_second() as f64;
    match at > now {
        true => Ok(at),
        false => Err(format!("{text:?} is {}, which is over already", shown(at)).into()),
    }
}

/// A time as this computer's clock on the wall shows it.
pub fn shown(at: f64) -> String {
    match Timestamp::from_second(at.floor() as i64) {
        Ok(t) => ZonedDateTime::new(t, TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S").to_string(),
        Err(_) => format!("{at:.0} s since 1970"),
    }
}

/// The newest point that was there at that time.
pub fn before<'a>(points: impl IntoIterator<Item = &'a Point>, at: f64) -> Res<&'a Point> {
    let points: Vec<&Point> = points.into_iter().collect();
    let Some(oldest) = points.iter().min_by(|a, b| a.at.total_cmp(&b.at)) else {
        return Err("there is no point yet".into());
    };
    points.iter().filter(|p| p.at <= at).max_by_key(|p| p.next).copied().ok_or_else(|| {
        let (asked, id, first) = (shown(at), &oldest.id, shown(oldest.at));
        format!("no point is as old as {asked}: the oldest is {id}, from {first}").into()
    })
}

/// The points that may go. Only those the gate took of its own accord ever do, and never the newest of them.
pub fn outlived<'a>(points: &'a [Point], now: f64, plan: &Plan) -> Vec<&'a Point> {
    let newest = points.iter().rev().find(|p| p.own).map(|p| p.id.as_str());
    let mut days = HashSet::new();
    let own = points.iter().filter(|p| p.own);
    own.filter(|p| {
        let age = now - p.at;
        // A point that goes is the first of no day: the days are gone through in order.
        let stays = age < plan.all.as_secs_f64()
            || (age < plan.daily.as_secs_f64() && days.insert((p.at / day()).floor() as i64));
        !stays && Some(p.id.as_str()) != newest
    })
    .collect()
}

/// Whether the pool is too full for a point that nobody asked for. When its free room is down to the reserve, virtax
/// lets the writes of every machine wait, so a backup nobody needed would stop the server it is a backup of.
pub fn cramped(size: u128, used: u128, reserve: u128) -> bool {
    size.saturating_sub(used) <= reserve + size / 20
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 86400.0;

    fn point(id: u64, at: f64, own: bool) -> Point {
        Point { id: format!("pnt_{id}"), next: id, at, own, of: Some("mch_1".into()), ..Default::default() }
    }

    #[test]
    fn a_time_means_the_newest_point_from_before_it() {
        let points = [point(3, 100.0, true), point(9, 200.0, false), point(20, 300.0, true)];
        let id = |at| before(&points, at).map(|p| p.id.clone());
        assert_eq!(id(200.0).unwrap(), "pnt_9", "a point taken at that very time holds it");
        assert_eq!(id(299.9).unwrap(), "pnt_9");
        assert_eq!(id(1e9).unwrap(), "pnt_20");
        let e = id(99.0).unwrap_err().to_string();
        assert!(e.contains("the oldest is pnt_3"), "{e}");
        assert!(before(&[], 1.0).unwrap_err().to_string().contains("no point yet"));
    }

    #[test]
    fn times_are_read_as_people_write_them() {
        let now = crate::gate::now();
        let ago = |text| now - moment(text, now).unwrap();
        assert!((ago("3 hours ago") - 10800.0).abs() < 5.0);
        assert!((0.0..=2.0 * DAY + 3600.0).contains(&ago("yesterday 14:00")));
        assert!((0.0..=8.0 * DAY).contains(&ago("last tuesday")));
        assert!((moment("2026-12-24 09:30Z", 1.9e9).unwrap() - 1_798_104_600.0).abs() < 0.5);
        let e = moment("tomorrow", now).unwrap_err().to_string();
        assert!(e.contains("still to come"), "{e}");
        assert!(moment("pnt", now).is_err() && moment("sometime", now).is_err());
    }

    #[test]
    fn lengths_of_time_need_their_unit() {
        assert_eq!(span("90m").unwrap(), Duration::from_secs(5400));
        assert_eq!(span("14d").unwrap(), Duration::from_secs(14 * 86400));
        for wrong in ["", "60", "h", "-1h", "1.5h", "1w", "é"] {
            assert!(span(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn hourly_points_thin_out_to_one_a_day_and_never_pile_up() {
        let plan = Plan { every: span("1h").ok(), all: span("1d").unwrap(), daily: span("14d").unwrap() };
        let (mut points, mut most) = (vec![point(1, 0.5, false)], 0);
        for hour in 0..24 * 40u32 {
            let now = f64::from(hour) * 3600.0 + 1.0;
            points.push(point(u64::from(hour) + 10, now, true));
            let gone: Vec<String> = outlived(&points, now, &plan).iter().map(|p| p.id.clone()).collect();
            points.retain(|p| !gone.contains(&p.id));
            most = most.max(points.len());
            // Wherever in the last two weeks somebody wants to go back to, a point is at most a day older.
            for back in 1..=(hour / 24).min(12) {
                let wanted = now - f64::from(back) * DAY;
                let p = before(points.iter().filter(|p| p.own), wanted).unwrap();
                assert!(wanted - p.at <= DAY, "{back} days back at hour {hour}: {}", wanted - p.at);
            }
        }
        assert!(most <= 40, "{most} points at once");
        assert_eq!(points[0].id, "pnt_1", "a point somebody asked for stays");
    }

    #[test]
    fn the_newest_point_stays_however_old_it_is() {
        let plan = Plan { every: None, all: Duration::ZERO, daily: Duration::ZERO };
        let points = [point(1, 10.0, true), point(2, 20.0, true), point(3, 30.0, false)];
        let gone: Vec<&str> = outlived(&points, 1e9, &plan).iter().map(|p| p.id.as_str()).collect();
        assert_eq!(gone, ["pnt_1"]);
    }

    #[test]
    fn a_pool_that_fills_up_gets_no_point_nobody_asked_for() {
        const GIB: u128 = 1 << 30;
        assert!(!cramped(12 * GIB, 4 * GIB, 6 * GIB));
        assert!(cramped(12 * GIB, 6 * GIB, 6 * GIB), "at the reserve every machine's writes wait");
        assert!(cramped(2000 * GIB, 1850 * GIB, 100 * GIB), "and it stops a while before that");
        assert!(!cramped(2000 * GIB, 1000 * GIB, 100 * GIB));
    }
}
