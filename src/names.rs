//! County names and highway numbers: what they are, where they go, and how close the map must be.

use std::sync::LazyLock;

use crate::geo::Point;

/// About how much room a letter of a county's name takes, in points, with its spacing.
const LETTER: f64 = 7.4;
/// How far apart shields with the same number are kept, in points.
const APART: f64 = 360.0;

pub struct County {
    /// In capitals, with the word for what it is: "ACADIA PARISH".
    pub name: String,
    /// Places for the name, best first.
    pub spots: Vec<Spot>,
}

pub struct Spot {
    pub at: Point,
    /// The zoom from which the name stays inside the county here.
    pub fits: f64,
}

impl County {
    /// Such as "Acadia Parish⇥30.285 -92.409 40.7⇥…", with each spot's room in kilometres.
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let name = fields.next().filter(|n| !n.is_empty())?.to_uppercase().replace('\'', "\u{2019}");
        let width = width(&name);
        let spots = fields.map(|field| {
            let mut numbers = field.split(' ').map(|n| n.parse::<f64>().ok());
            let at = Point::from_lat_lon(numbers.next()??, numbers.next()??);
            let room = numbers.next()?.filter(|km| *km > 0.0)? * 1000.0 * at.per_metre();
            Some(Spot { at, fits: (width / room).log2() })
        });
        let spots = spots.collect::<Option<Vec<_>>>()?;
        (!spots.is_empty()).then_some(Self { name, spots })
    }

    /// The zoom from which the name fits anywhere in the county.
    fn fits(&self) -> f64 {
        self.spots.iter().map(|s| s.fits).fold(f64::INFINITY, f64::min)
    }
}

/// About how wide a county's name is, in points.
pub fn width(name: &str) -> f64 {
    name.chars().count() as f64 * LETTER
}

/// Those whose names fit first come first.
static COUNTIES: LazyLock<Vec<County>> = LazyLock::new(|| {
    let mut counties: Vec<_> = include_str!("../assets/counties.tsv").lines().filter_map(County::parse).collect();
    counties.sort_by(|a, b| a.fits().total_cmp(&b.fits()));
    counties
});

/// The counties with room for their names at a zoom.
pub fn counties(zoom: f64) -> impl Iterator<Item = (usize, &'static County)> {
    COUNTIES.iter().enumerate().take_while(move |(_, c)| c.fits() <= zoom)
}

pub struct Shield {
    /// What's written on it: "40", "35E", or "H1" in Hawaii.
    pub number: &'static str,
    pub at: Point,
    /// The zoom from which it's far enough from the shields before it with the same number.
    pub from: f64,
}

impl Shield {
    fn parse(line: &'static str) -> Option<Self> {
        let mut fields = line.split('\t');
        let number = fields.next().filter(|n| !n.is_empty())?;
        let at = Point::from_lat_lon(fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
        let km = fields.next()?.parse::<f64>().ok().filter(|km| *km > 0.0)?;
        Some(Self { number, at, from: (APART / (km * 1000.0 * at.per_metre())).log2() })
    }
}

static SHIELDS: LazyLock<Vec<Shield>> = LazyLock::new(|| {
    let mut shields: Vec<_> = include_str!("../assets/shields.tsv").lines().filter_map(Shield::parse).collect();
    shields.sort_by(|a, b| a.from.total_cmp(&b.from));
    shields
});

/// The shields to show at a zoom. Zooming in only ever adds more, so none jumps about.
pub fn shields(zoom: f64) -> impl Iterator<Item = (usize, &'static Shield)> {
    SHIELDS.iter().enumerate().take_while(move |(_, s)| s.from <= zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn county(name: &str) -> &'static County {
        COUNTIES.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn every_embedded_name_and_shield_loads() {
        let lines = |file: &str| file.lines().count();
        assert_eq!(COUNTIES.len(), lines(include_str!("../assets/counties.tsv")));
        assert_eq!(SHIELDS.len(), lines(include_str!("../assets/shields.tsv")));
        assert!(COUNTIES.len() > 3_200 && SHIELDS.len() > 4_000, "{} {}", COUNTIES.len(), SHIELDS.len());
    }

    #[test]
    fn counties_go_by_the_word_their_state_uses() {
        for name in [
            "ACADIA PARISH",
            "KENAI PENINSULA BOROUGH",
            "NOME CENSUS AREA",
            "CITY OF NORFOLK",
            "JAMES CITY COUNTY",
            "BALTIMORE CITY",
            "BALTIMORE COUNTY",
            "ST. LOUIS CITY",
            "MAYAG\u{dc}EZ MUNICIPIO",
            "DO\u{d1}A ANA COUNTY",
            "HARTFORD COUNTY",
            "PRINCE GEORGE\u{2019}S COUNTY",
            "DISTRICT OF COLUMBIA",
            "CARSON CITY",
        ] {
            county(name);
        }
        // The Census draws planning regions in Connecticut, but the Weather Service warns by county.
        assert!(COUNTIES.iter().all(|c| !c.name.contains("PLANNING REGION")));
    }

    #[test]
    fn a_name_shows_once_its_county_is_as_wide_on_screen() {
        let c = County::parse("Made-up County\t39.000 -98.000 40.0").unwrap();
        let spot = &c.spots[0];
        let across = 40_000.0 * spot.at.per_metre() * spot.fits.exp2();
        assert!((across - width("MADE-UP COUNTY")).abs() < 1e-6, "{across}");
        // Nevada's counties are far bigger than New Jersey's.
        assert!(county("ELKO COUNTY").fits() + 1.0 < county("HUDSON COUNTY").fits());
        let shown = counties(16.5).count();
        assert!(shown > 0 && shown < COUNTIES.len() && counties(16.5).all(|(_, c)| c.fits() <= 16.5));
    }

    #[test]
    fn a_malformed_line_is_left_out() {
        for line in ["", "Kay County", "\t39.0 -98.0 40.0", "Kay County\t39.0 -98.0", "Kay County\t39.0 -98.0 0", "Kay County\tx -98.0 40.0"] {
            assert!(County::parse(line).is_none(), "{line:?}");
        }
        for line in ["", "40", "40\t35.0\t-97.0", "40\t35.0\t-97.0\t0", "\t35.0\t-97.0\t9"] {
            assert!(Shield::parse(line).is_none(), "{line:?}");
        }
    }

    #[test]
    fn shields_read_as_interstate_numbers() {
        for shield in SHIELDS.iter() {
            let digits = shield.number.trim_start_matches('H').trim_end_matches(['E', 'W', 'C']);
            assert!((1..=3).contains(&digits.len()) && digits.parse::<u16>().is_ok_and(|n| n > 0), "{:?}", shield.number);
            assert!(shield.number.len() <= 3 || shield.number == "H201", "{:?}", shield.number);
        }
        for number in ["5", "95", "285", "35E", "35W", "H1"] {
            assert!(SHIELDS.iter().any(|s| s.number == number), "no {number}");
        }
    }

    #[test]
    fn shields_with_one_number_keep_apart_at_any_zoom() {
        for zoom in [15.5, 17.0, 19.0] {
            let shown: Vec<_> = shields(zoom).map(|(_, s)| s).collect();
            for (i, a) in shown.iter().enumerate() {
                for b in shown[..i].iter().filter(|b| b.number == a.number) {
                    let apart = (a.at.x - b.at.x).hypot(a.at.y - b.at.y) * zoom.exp2();
                    // The list rounds to whole kilometres.
                    assert!(apart > APART * 0.85, "{} at {zoom}: {apart}", a.number);
                }
            }
        }
    }
}
