//! What's under a finger that's held on the map: the amount there, and where it is.

use super::super::top_bar::Showing;
use super::*;
use crate::rainfall::Reading;

/// The rain that fell where a finger was held.
pub fn fallen(s: &State) -> Option<Reading> {
    Some(s.rainfall.total()?.at(s.camera.unproject(s.pointer?, s.size)))
}

/// Whether a spot on the map was held to read it.
pub fn is_held(s: &State) -> bool {
    s.pointer.is_some() && !panels::uses_tool(s)
}

/// The amount where a finger was held, and where that is.
fn amount(s: &State) -> Option<(String, String)> {
    let at = s.camera.unproject(s.pointer?, s.size);
    let near = || format!("Near {}", dock::nearest_city(at).name);
    Some(match Showing::now(s) {
        Showing::Forecast => match forecast::pointed(s, Side::Left)? {
            Some(reading) => (forecast::value_words(s.forecast.field(), &reading, s.units), forecast::whereabouts(at)),
            None => ("No forecast here".to_owned(), format!("Outside {}\u{2019}s area", s.forecast.model().name())),
        },
        Showing::Rainfall => (fallen_words(s, fallen(s)?), near()),
        Showing::Satellite => {
            let kind = s.layers.clouds;
            let ((from, to), along) = (kind.key()?, kind.along_key(s.cloud_at_pointer()?)?);
            (format!("{} cloud top", s.units.temperature((from + (to - from) * along) as f64)), near())
        }
        Showing::Radar if s.national => (dock::echo_words(s, dock::national_probe(s)?.0), near()),
        Showing::Radar => {
            let probe = dock::probe(s, s.product)?;
            (dock::echo_words(s, probe.value), dock::whereabouts(s, &probe))
        }
    })
}

fn fallen_words(s: &State, fallen: Reading) -> String {
    match fallen {
        Reading::NoData => "No data here".to_owned(),
        Reading::Dry => "No rain".to_owned(),
        Reading::Rain(mm) => s.units.rain(mm),
    }
}

/// A ring where a finger was held, and a card above it that the finger doesn't hide.
pub fn under_the_finger(s: &State) -> Vec<El> {
    const W: f32 = 240.0;
    let (Some([x, y]), Some((value, place))) = (s.pointer.filter(|_| is_held(s)), amount(s)) else { return Vec::new() };
    let t = s.theme;
    let ring = el()
        .key("finger")
        .absolute(x - 13.0, y - 13.0)
        .size(26.0, 26.0)
        .radius(13.0)
        .border(2.5, Color::srgb(0xffffff))
        .outline(1.5, 0.0, Color::srgb(0x10131a))
        .inert();
    let words = col()
        .role("status")
        .px(14.0)
        .py(8.0)
        .items_center()
        .child(text(value).font(font(17.0, 650.0)).color(t.ink()))
        .child(text(place).font(font(13.0, 480.0)).color(t.soft()));
    let left = (x - W / 2.0).clamp(EDGE, (s.window[0] - W - EDGE).max(EDGE));
    // Right under the buttons at the top there's only room below the finger.
    let above = y - 84.0;
    let top = if above > top_h(s) { above } else { y + 34.0 };
    let card = row().key("finger-card").absolute(left, top).w(W).justify_center().inert().child(glass(t, words));
    vec![ring.frame_motion(Anim::INSTANT), card.frame_motion(Anim::INSTANT)]
}
