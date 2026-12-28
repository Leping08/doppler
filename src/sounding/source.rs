//! Which model, run and hour a sounding comes from, and where NOAA has it.
//!
//! NOAA's NOMADS cuts a patch out of a model's file on request. The GFS covers the world, and the RAP, the coarser model that
//! the HRRR starts from, covers North America with twice as many heights. Neither the National Blend nor what's free of the
//! European models has enough of them.

use super::block::Block;
use crate::forecast::grid::Grid;
use crate::forecast::{HOUR_MS, Lead, Run};
use crate::geo::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Maker {
    Rap,
    Gfs,
}

impl Maker {
    pub fn name(self) -> &'static str {
        match self {
            Maker::Rap => "RAP",
            Maker::Gfs => "GFS",
        }
    }

    /// Across one of its cells, as NOAA gives it.
    pub fn cell_km(self) -> f64 {
        match self {
            Maker::Rap => 13.0,
            Maker::Gfs => 25.0,
        }
    }

    /// Hours between its runs.
    fn every(self) -> i64 {
        match self {
            Maker::Rap => 1,
            Maker::Gfs => 6,
        }
    }

    /// How many hours ahead a run goes.
    fn reach(self, run: Run) -> i64 {
        match self {
            Maker::Rap if matches!(run.hour(), 3 | 9 | 15 | 21) => 51,
            Maker::Rap => 21,
            Maker::Gfs => 384,
        }
    }

    /// The hour nearest to so many milliseconds after a run's start, if it goes that far. The GFS has every third after five days.
    fn hour(self, run: Run, after_ms: i64) -> Option<i64> {
        let nearest = |hours: i64| (after_ms + hours * HOUR_MS / 2).div_euclid(hours * HOUR_MS) * hours;
        let hour = match self {
            Maker::Gfs if nearest(1) > 120 => nearest(3),
            _ => nearest(1),
        };
        (0..=self.reach(run)).contains(&hour).then_some(hour)
    }

    /// About how long after a run starts an hour of it is out, in minutes. RAP's come from 45 minutes on and GFS's from
    /// three and a half hours, both a little at a time.
    fn ready_minutes(self, hour: i64) -> i64 {
        match self {
            Maker::Rap => 47 + hour / 2,
            Maker::Gfs => 215 + hour * 3 / 10,
        }
    }

    /// Its runs of the last 60 hours, in the order to try them: the same as the map's if it has that one, then the newest first.
    fn runs(self, map: Option<Run>, same: Option<Run>, now_ms: i64) -> Vec<Run> {
        let step = self.every() * HOUR_MS;
        let newest = now_ms.div_euclid(step) * step;
        let others = (0..(60 / self.every())).map(|n| Run::new(newest - n * step)).filter(|other| Some(*other) != same);
        let mut runs: Vec<Run> = same.into_iter().chain(others).collect();
        if same.is_none() {
            // The last one before the map's is the nearest to it, however old that is.
            runs.sort_by_key(|other| map.is_some_and(|map| other.ms > map.ms));
        }
        runs
    }

    /// It has values for a place. Asked for one it doesn't, NOMADS sends the whole of its grid.
    fn covers(self, at: Point) -> bool {
        match self {
            Maker::Rap => Grid::lambert(451, 337, [16.281, 233.862], [13_545.0; 2], 265.0, [25.0; 2], 6_371_229.0).is_ok_and(|grid| grid.cell(at).is_some()),
            Maker::Gfs => true,
        }
    }
}

/// Degrees to a side of the patches the world is cut into. NOAA is asked for a whole one, so that it isn't told just where the
/// user looked, and clicks near each other share a file.
const PATCH: i32 = 2;
/// Degrees more to every side, so that the cell nearest to a place at the edge is in it.
const MARGIN: f64 = 0.25;

/// One hour of a run over one patch: what NOAA is asked for, and what's kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Want {
    pub maker: Maker,
    pub run: Run,
    pub hour: u16,
    /// The patch's south and west edges, in degrees.
    pub corner: [i32; 2],
}

impl Want {
    pub fn valid_ms(&self) -> i64 {
        self.run.at(Lead::hours(self.hour))
    }

    pub fn read(&self, bytes: &[u8]) -> crate::net::Result<Block> {
        Block::read(bytes, self.run.ms, self.valid_ms())
    }

    pub fn url(&self) -> String {
        const NEAR: &str = "&lev_surface=on&lev_2_m_above_ground=on&lev_10_m_above_ground=on";
        let (day, hour) = (self.run.stamp("%Y%m%d"), self.run.stamp("%H"));
        let (file, moisture, levels): (String, &str, Vec<u32>) = match self.maker {
            Maker::Rap => (
                format!("filter_rap.pl?dir=%2Frap.{day}&file=rap.t{hour}z.awp130pgrbf{:02}.grib2", self.hour),
                "&var_RH=on",
                (100..=1000).step_by(25).collect(),
            ),
            Maker::Gfs => (
                format!("filter_gfs_0p25_1hr.pl?dir=%2Fgfs.{day}%2F{hour}%2Fatmos&file=gfs.t{hour}z.pgrb2.0p25.f{:03}", self.hour),
                "&var_SPFH=on",
                (100..=900).step_by(50).chain([925, 950, 975, 1000]).collect(),
            ),
        };
        let levels: String = levels.iter().map(|hpa| format!("&lev_{hpa}_mb=on")).collect();
        let [south, west] = self.corner.map(f64::from);
        let (bottom, top) = ((south - MARGIN).max(-90.0), (south + PATCH as f64 + MARGIN).min(90.0));
        let (left, right) = (west - MARGIN, west + PATCH as f64 + MARGIN);
        format!(
            "https://nomads.ncep.noaa.gov/cgi-bin/{file}&var_HGT=on&var_TMP=on&var_DPT=on&var_UGRD=on&var_VGRD=on&var_PRES=on{moisture}{levels}{NEAR}\
             &subregion=&leftlon={left}&rightlon={right}&toplat={top}&bottomlat={bottom}"
        )
    }
}

/// Why a sounding isn't from the model on the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Other {
    /// It is.
    No,
    /// It's from the model that the map's is built on.
    Parent,
    /// The map's has too few heights.
    FewHeights,
    /// The RAP would do, but doesn't cover the place, doesn't go that far ahead or doesn't have the hour yet.
    OffRap,
    PastRap,
    NoRap,
}

/// Why it isn't from the run on the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Older {
    No,
    /// The run that started with the map's doesn't go that far.
    TooShort,
    NotOut,
}

/// One place a sounding could come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub want: Want,
    pub other: Other,
    pub older: Older,
}

/// Every place a sounding could come from, the best first: the run on the map, then the newest that goes so far. Those that can't be
/// out yet are left out. `map` is the id of the model there, with its run if it has one for the moment.
pub fn choices(map: &str, run: Option<Run>, ms: i64, at: Point, now_ms: i64) -> Vec<Choice> {
    /// Runs to try of each model.
    const TRIES: usize = 3;
    let wants_rap = matches!(map, "hrrr" | "rrfs");
    let covered = Maker::Rap.covers(at);
    let corner = [at.lat(), at.lon()].map(|degrees| (degrees / PATCH as f64).floor() as i32 * PATCH);
    let mut choices: Vec<Choice> = Vec::new();
    let mut rap_reaches = false;
    for maker in [Maker::Rap, Maker::Gfs] {
        if maker == Maker::Rap && !(wants_rap && covered) {
            continue;
        }
        // Finer files beside a run are still the same run.
        let same = run.map(|run| Run::new(run.ms)).filter(|run| run.ms % (maker.every() * HOUR_MS) == 0);
        let runs = maker.runs(run, same, now_ms).into_iter();
        let reaching: Vec<(Run, i64)> = runs.filter_map(|run| Some((run, maker.hour(run, ms - run.ms)?))).collect();
        rap_reaches |= maker == Maker::Rap && !reaching.is_empty();
        let older = match reaching.first() {
            // The map's started at an hour that this one never does.
            _ if same.is_none() => Older::No,
            Some((run, _)) if Some(*run) == same => Older::NotOut,
            _ => Older::TooShort,
        };
        let other = match (maker, map) {
            (Maker::Rap, _) => Other::Parent,
            (_, "gfs") => Other::No,
            _ if !wants_rap => Other::FewHeights,
            _ if !covered => Other::OffRap,
            _ if !rap_reaches => Other::PastRap,
            _ => Other::NoRap,
        };
        let out = reaching.into_iter().filter(|(run, hour)| run.ms + maker.ready_minutes(*hour) * 60_000 <= now_ms).take(TRIES);
        choices.extend(out.map(|(run, hour)| Choice {
            want: Want { maker, run, hour: hour as u16, corner },
            other,
            older: if Some(run) == same { Older::No } else { older },
        }));
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-27 06:00 UTC.
    const SIX: i64 = 1_798_351_200_000;
    const MINUTE: i64 = 60_000;

    fn norman() -> Point {
        Point::from_lat_lon(35.18, -97.44)
    }

    fn told(choice: &Choice) -> (Maker, i64, u16, Other, Older) {
        (choice.want.maker, (choice.want.run.ms - SIX) / HOUR_MS, choice.want.hour, choice.other, choice.older)
    }

    fn first(map: &str, run: i64, valid: i64, at: Point, now_ms: i64) -> (Maker, i64, u16, Other, Older) {
        told(&choices(map, Some(Run::new(SIX + run * HOUR_MS)), SIX + valid * HOUR_MS, at, now_ms)[0])
    }

    #[test]
    fn a_sounding_is_from_the_same_run_and_hour_as_the_map_where_it_can_be() {
        let later = SIX + 5 * HOUR_MS;
        assert_eq!(first("gfs", 0, 12, norman(), later), (Maker::Gfs, 0, 12, Other::No, Older::No));
        assert_eq!(first("hrrr", 4, 10, norman(), later), (Maker::Rap, 4, 6, Other::Parent, Older::No));
        assert_eq!(first("rrfs", 3, 20, norman(), later), (Maker::Rap, 3, 17, Other::Parent, Older::No));
        for map in ["nbm", "ifs", "aifs"] {
            assert_eq!(first(map, 0, 12, norman(), later), (Maker::Gfs, 0, 12, Other::FewHeights, Older::No), "{map}");
        }
        // A quarter to the hour goes by the hour, and past five days by every third one.
        let at_quarter = choices("hrrr", Some(Run::new(SIX)), SIX + 6 * HOUR_MS + 45 * MINUTE, norman(), later)[0];
        assert_eq!(told(&at_quarter), (Maker::Rap, 0, 7, Other::Parent, Older::No));
        assert_eq!(first("gfs", 0, 121, norman(), later).2, 120);
        assert_eq!(first("gfs", 0, 125, norman(), later).2, 126);
    }

    #[test]
    fn an_older_run_on_the_map_is_the_one_asked_for() {
        // Eleven hours on, with newer runs of both out.
        let later = SIX + 11 * HOUR_MS;
        assert_eq!(first("hrrr", 0, 14, norman(), later), (Maker::Rap, 0, 14, Other::Parent, Older::No));
        assert_eq!(first("gfs", -24, 20, norman(), later), (Maker::Gfs, -24, 44, Other::No, Older::No));
        assert_eq!(first("ifs", -30, 20, norman(), later), (Maker::Gfs, -30, 50, Other::FewHeights, Older::No));
        // The GFS never starts at 07 UTC, so it's the one just before and not the newest.
        assert_eq!(first("rrfs", 1, 80, norman(), later), (Maker::Gfs, 0, 80, Other::PastRap, Older::No));
    }

    #[test]
    fn a_run_that_stops_short_or_isnt_out_gives_way_to_the_newest_that_reaches() {
        let later = SIX + 5 * HOUR_MS;
        // The HRRR goes on for 48 hours at 06 UTC, and the RAP for 21. The one at 09 UTC goes for 51.
        assert_eq!(first("hrrr", 0, 30, norman(), later), (Maker::Rap, 3, 27, Other::Parent, Older::TooShort));
        assert_eq!(first("hrrr", 0, 12, norman(), SIX + 30 * MINUTE), (Maker::Rap, -1, 13, Other::Parent, Older::NotOut));
        assert_eq!(first("gfs", 0, 12, norman(), SIX + 60 * MINUTE), (Maker::Gfs, -6, 18, Other::No, Older::NotOut));
        // Nothing of the RAP's goes so far.
        assert_eq!(first("rrfs", 0, 80, norman(), later), (Maker::Gfs, 0, 80, Other::PastRap, Older::No));
        assert_eq!(first("rrfs", 0, 12, Point::from_lat_lon(5.0, -40.0), later).3, Other::OffRap);
        let all: Vec<_> = choices("hrrr", Some(Run::new(SIX + 4 * HOUR_MS)), SIX + 10 * HOUR_MS, norman(), later).iter().map(told).collect();
        assert_eq!(all[1], (Maker::Rap, 3, 7, Other::Parent, Older::NotOut), "the next to try if that's missing");
        assert_eq!(all[3], (Maker::Gfs, 0, 10, Other::NoRap, Older::No), "and the last");
    }

    #[test]
    fn noaa_is_asked_for_a_patch_and_never_told_the_spot() {
        let want = |lat, lon| choices("hrrr", Some(Run::new(SIX)), SIX + 6 * HOUR_MS, Point::from_lat_lon(lat, lon), SIX + 2 * HOUR_MS)[0].want;
        let url = want(35.18, -97.44).url();
        assert!(url.contains("dir=%2Frap.20261227&file=rap.t06z.awp130pgrbf06.grib2"), "{url}");
        assert!(url.ends_with("&leftlon=-98.25&rightlon=-95.75&toplat=36.25&bottomlat=33.75"), "{url}");
        assert_eq!(want(35.18, -97.44), want(34.01, -96.02), "a click close by needs nothing more");
        assert_ne!(want(35.18, -97.44), want(33.99, -96.02));
        let gfs = |lat, lon| choices("gfs", Some(Run::new(SIX)), SIX + 6 * HOUR_MS, Point::from_lat_lon(lat, lon), SIX + 6 * HOUR_MS)[0].want.url();
        let url = gfs(-26.2, 28.1);
        assert!(url.contains("dir=%2Fgfs.20261227%2F06%2Fatmos&file=gfs.t06z.pgrb2.0p25.f006"), "{url}");
        assert!(url.ends_with("&leftlon=27.75&rightlon=30.25&toplat=-25.75&bottomlat=-28.25"), "{url}");
    }
}
