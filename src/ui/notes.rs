//! What each layer has to say for itself, stacked in the corner above the dock.

use super::*;

/// How tall each layer's line is, with the gap under it, and about how wide.
const NOTE_H: f32 = 32.0;
pub const NOTES_W: f32 = 300.0;

/// What each layer has to say for itself, and how tall that is with the gap under it.
pub fn notes(s: &State) -> Vec<(El, f32)> {
    let now_ms = crate::recovery::now_ms();
    let line = |key: &'static str, (words, doubtful): (String, bool)| (line(s.theme, key, words, doubtful), NOTE_H);
    // By themselves the clouds have the bar for this.
    let clouds = (!s.is_satellite_view()).then_some(s);
    let ahead = forecast::map_notes(s).into_iter().zip(["forecast-warnings", "forecast-area"]).map(|(words, key)| line(key, (words, false)));
    let layers = [
        hurricanes::list(s),
        hurricanes::note(s).map(|note| line("hurricanes", note)),
        cells::note(s).map(|note| line("cells", note)),
        clouds.and_then(satellite::key).map(|key| (key.inert(), satellite::KEY_H + 6.0)),
        clouds.and_then(satellite::note).map(|note| line("satellite", note)),
        stations::note(s, now_ms).map(|(words, doubtful)| line("stations", (words.to_owned(), doubtful))),
        fires::note(s, now_ms).map(|note| line("fires", note)),
        streets::note(s).map(|note| line("streets", note)),
    ];
    ahead.chain(layers.into_iter().flatten()).collect()
}

fn line(t: Theme, key: &'static str, words: String, doubtful: bool) -> El {
    let words = text(words).font(sized(SMALL)).color(if doubtful { t.amber() } else { t.soft() });
    let place = row().key(key).role("status").px(11.0).items_center();
    let place = if phone::is_on() {
        place.min_h(NOTE_H - 6.0).py(4.0).max_w(phone::note_w()).child(words.shrink().min_w(0.0).wrap())
    } else {
        place.h(NOTE_H - 6.0).child(words)
    };
    glass(t, place).radius(13.0).inert()
}

/// How much of the corner above the dock the layers' notes take.
pub fn notes_h(s: &State) -> f32 {
    notes(s).iter().map(|note| note.1).sum()
}

/// The notes in their corner, or beside a card that's open there. `None` if that leaves no room for them.
pub fn layer_notes(s: &State) -> Option<El> {
    let left = side::corner(s, NOTES_W)?;
    let (notes, heights): (Vec<El>, Vec<f32>) = notes(s).into_iter().unzip();
    let top = above_dock(s, heights.iter().sum::<f32>() - 6.0);
    Some(col().key("layer-notes").absolute(left, top).frame_motion(Anim::INSTANT).gap(6.0).items_start().children(notes))
}
