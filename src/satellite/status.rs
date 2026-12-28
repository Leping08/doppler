//! What to say of the clouds while their layer is on.

use std::sync::Arc;

use super::feed::Ask;
use super::nowcoast::COVERAGE;
use super::{Area, Origin, Picture, goes};
use crate::State;

/// Past this, the clouds have moved enough to say how far apart the two are.
const NOTABLE_MS: i64 = 5 * 60_000;

/// How much of a view was too dark for a visible picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dark {
    None,
    Some,
    All,
}

/// What to say of the clouds while the layer is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// Clouds are on show.
    Shown {
        ms: i64,
        /// How long after the picture the radar scanned, if that's worth saying.
        behind_ms: Option<i64>,
        /// Some of the view has no picture.
        partial: bool,
        dark: Dark,
        origin: Origin,
        /// It's no one picture, but an estimate of the clouds on their way between two.
        between: bool,
    },
    Loading,
    Offline,
    Failing,
    /// No satellite sees this part of the world.
    Beyond,
    /// Nothing was taken close enough to the scan's time.
    NoneThen,
    /// The past hour waits to be asked for.
    Held,
}

impl State {
    pub fn satellite_status(&self) -> Option<Status> {
        if !self.wants_clouds() {
            return None;
        }
        Some(self.clouds().map_or_else(|| self.why_no_clouds(), |picture| self.status_of(picture)))
    }

    /// What to say of the picture on show.
    fn status_of(&self, picture: &Picture) -> Status {
        /// While more may come, a picture can miss some of the view. Once all has, a gap is there to
        /// stay, and looks like clear sky.
        const MOST_MISSING: [f32; 2] = [0.15, 0.02];
        let behind = self.clouds_due_ms() - picture.ms;
        let [missing, dark] = picture.gaps(Area::of(self.camera, self.size));
        Status::Shown {
            ms: picture.ms,
            behind_ms: (behind.abs() >= NOTABLE_MS).then_some(behind),
            partial: missing > MOST_MISSING[self.has_asked_clouds() as usize],
            dark: if dark == 0.0 {
                Dark::None
            } else if dark + missing > 0.97 {
                Dark::All
            } else {
                Dark::Some
            },
            origin: picture.origin,
            between: self.shown_clouds().is_some_and(|c| c.onward.is_some()),
        }
    }

    fn why_no_clouds(&self) -> Status {
        let view = Area::of(self.camera, self.size);
        if view.meet(*COVERAGE).is_none() && !goes::sees(view) {
            Status::Beyond
        } else if !self.is_online() {
            Status::Offline
        } else if self.satellite.failing {
            Status::Failing
        } else if self.holds_cloud_hour() && !self.is_at_newest() {
            Status::Held
        } else if self.has_asked_clouds() {
            Status::NoneThen
        } else {
            Status::Loading
        }
    }

    /// Everything the feed can give of what it was last asked for is here.
    fn has_asked_clouds(&self) -> bool {
        matches!(&self.satellite.asked, Ask::Show(want) if self.satellite.done.as_ref() == Some(want))
    }

    /// There's nothing more to wait for, for a snapshot.
    pub fn is_satellite_settled(&self) -> bool {
        // A box may have a fresher picture, once it's known where they are.
        let looked = self.satellite.boxes.is_some() || !self.is_at_newest();
        let final_one = |p: &Arc<Picture>| self.satellite_plan() == Some(&p.plan) && !p.rough && (looked || p.origin == Origin::NowCoast);
        let current = self.staged || self.clouds().is_none_or(final_one);
        current && !matches!(self.satellite_status(), Some(Status::Loading | Status::Failing))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::satellite::feed::Update;
    use crate::satellite::kind::{DARK, Kind};
    use crate::satellite::tests::{MINUTE, filled, norman, over, picture, plan, wanted, watching};
    use crate::satellite::{Codes, Ground, Layer, Sheet};

    #[test]
    fn clouds_say_how_old_they_are_and_why_there_are_none() {
        let mut s = watching();
        let want = wanted(&s).unwrap();
        assert_eq!(s.satellite_status(), Some(Status::Loading));
        s.hear_satellite(Update::Offline);
        assert_eq!(s.satellite_status(), Some(Status::Failing));
        for (minute, behind_ms) in [(98, None), (88, Some(12 * MINUTE))] {
            s.hear_satellite(Update::Pictures(vec![picture(minute, &want.plan)], Some(want.clone())));
            let shown = Status::Shown { ms: minute * MINUTE, behind_ms, partial: false, dark: Dark::None, origin: Origin::Files, between: false };
            assert_eq!(s.satellite_status(), Some(shown));
        }
        s.hear_satellite(Update::Pictures(vec![picture(70, &want.plan)], Some(want.clone())));
        assert_eq!((s.satellite_status(), s.clouds().is_none()), (Some(Status::NoneThen), true));
        s.camera = over(75.0, 60.0, 16.0);
        assert_eq!(s.satellite_status(), Some(Status::Beyond));
    }

    #[test]
    fn a_view_the_picture_only_partly_fills_is_said_to_be_partial() {
        let mut s = watching();
        let plan = plan(norman());
        s.hear_satellite(Update::Pictures(vec![picture(98, &plan)], None));
        s.camera = over(35.3, -88.0, 16.0);
        assert!(matches!(s.satellite_status(), Some(Status::Shown { partial: true, .. })));
    }

    #[test]
    fn night_is_said_to_be_night() {
        let mut s = watching();
        s.show_clouds(Kind::Visible);
        let plan = wanted(&s).unwrap().plan;
        let dark = |s: &State| if let Some(Status::Shown { dark, partial, .. }) = s.satellite_status() { Some((dark, partial)) } else { None };
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, DARK)], None));
        assert_eq!(dark(&s), Some((Dark::All, false)));
        let mut half = Arc::into_inner(filled(98, &plan, DARK)).unwrap();
        for sheet in &mut half.sheets {
            let cols = sheet.ground.size()[0];
            let Codes::Deep(codes) = &mut sheet.codes else { panic!("as filled") };
            codes.iter_mut().enumerate().filter(|(i, _)| i % cols < cols / 2).for_each(|(_, c)| *c = 90);
        }
        s.hear_satellite(Update::Pictures(vec![Arc::new(half)], None));
        assert_eq!(dark(&s), Some((Dark::Some, false)));
    }

    #[test]
    fn a_rough_picture_shows_but_is_not_the_last_word() {
        let mut s = watching();
        s.satellite.boxes = Some(Vec::new());
        s.show_clouds(Kind::Visible);
        let plan = wanted(&s).unwrap().plan;
        let mut rough = Arc::into_inner(filled(98, &plan, 90)).unwrap();
        rough.rough = true;
        s.hear_satellite(Update::Pictures(vec![Arc::new(rough)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { .. })) && !s.is_satellite_settled());
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, 90)], None));
        assert!(s.is_satellite_settled());
        assert!(plan.starts_rough(13), "an hour's worth");
        assert!(!self::plan(norman()).starts_rough(13), "infrared has no finer pixels to wait for");
    }

    #[test]
    fn by_night_infrared_fills_in_for_the_kinds_that_have_it() {
        let mut s = watching();
        s.show_clouds(Kind::TrueColor);
        let plan = wanted(&s).unwrap().plan;
        let mut night = Arc::into_inner(filled(98, &plan, DARK)).unwrap();
        let tops: Vec<Sheet> = plan
            .windows
            .iter()
            .map(|w| w.at_grain(goes::COARSE))
            .map(|w| Sheet::new(Layer::Tops, Ground::Sky(w), Codes::Deep(vec![900; w.cols * w.rows])))
            .collect();
        night.sheets.extend(tops);
        s.hear_satellite(Update::Pictures(vec![Arc::new(night)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { dark: Dark::All, partial: false, .. })));
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, DARK)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { partial: true, .. })), "without infrared there's nothing to show");
    }
}
