//! What a widget's words and rows share: how large they are, and which fit.

use rune::Color;

use super::picture::{self, Align, Area, Picture, Words, width};
use crate::theme::Theme;

/// Kept clear inside the edges.
pub const PAD: f32 = 16.0;
/// How strongly what's old still shows.
pub const FADED: f32 = 0.45;

/// Past this so little would fit that a widget would say less, not more.
pub const MOST_WORDS: f32 = 1.5;
/// Words that don't fit get this much smaller, but not too small to read, before they're cut short.
const SHRINK: f32 = 0.7;
const SMALLEST: f32 = 11.0;

/// The size of a widget and of its owner's words, and which look it's for.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub size: [f32; 2],
    /// 1 is the usual size, and [`MOST_WORDS`] the largest there's room for.
    pub words: f32,
    pub theme: Theme,
    /// Pixels to a point.
    pub density: f32,
}

impl Look {
    /// A widget with nothing on it yet but its ground.
    pub fn blank(&self) -> Picture {
        let mut picture = Picture::default();
        picture.fill([0.0, 0.0, self.size[0], self.size[1]], 0.0, self.theme.widget());
        picture
    }

    pub fn wide(&self) -> f32 {
        self.size[0] - 2.0 * PAD
    }

    /// Kept clear above and below. A low widget has none to spare.
    pub fn margin(&self) -> f32 {
        (self.size[1] * 0.075).clamp(8.0, PAD)
    }

    /// A size of words, as large as their owner has them.
    pub fn sized(&self, size: f32) -> f32 {
        size * self.words
    }

    /// The same for words that are large already, which grow less.
    pub fn large(&self, size: f32) -> f32 {
        size * self.words.min(1.25)
    }
}

/// One line of words in a box, centred between its top and bottom.
pub fn line(p: &mut Picture, text: impl Into<String>, [left, top, right, bottom]: Area, align: Align, size: f32, weight: u32, color: Color) {
    let text = text.into();
    let size = size.min((size * (right - left) / width(&text, size)).max(size * SHRINK).max(SMALLEST));
    let at = [left, (top + bottom - picture::height(size)) / 2.0];
    p.write(Words { text, at, wide: right - left, lines: 1, align, size, weight, color, halo: None });
}

/// The first of these that fits, or the last.
pub fn that_fits<const N: usize>(choices: [String; N], wide: f32, size: f32) -> String {
    let at = choices.iter().position(|text| width(text, size) <= wide).unwrap_or(N - 1);
    choices.into_iter().nth(at).expect("there's at least one")
}

/// A row, by how tall it is and how soon it's let go of when there isn't room: 1 is the first to go, and [`KEPT`] never does.
#[derive(Clone, Copy, Debug)]
pub struct Row(pub f32, pub u8);

pub const KEPT: u8 = u8::MAX;

/// Where each row starts between two heights, with the room that's over shared around them. `None` for those let go of.
pub fn stack<const N: usize>(rows: [Row; N], top: f32, bottom: f32) -> [Option<f32>; N] {
    const MOST_GAP: f32 = 14.0;
    let tall = bottom - top;
    let taken = |gone: u8| rows.iter().filter(|row| row.1 > gone).map(|row| row.0).sum::<f32>();
    let gone = (0..KEPT).find(|&gone| taken(gone) <= tall).unwrap_or(KEPT - 1);
    let kept = rows.iter().filter(|row| row.1 > gone).count();
    let gap = ((tall - taken(gone)) / (kept + 1) as f32).clamp(0.0, MOST_GAP);
    let mut y = top + ((tall - taken(gone) - gap * (kept.max(1) - 1) as f32) / 2.0).max(0.0);
    rows.map(|row| {
        (row.1 > gone).then(|| {
            let at = y;
            y += row.0 + gap;
            at
        })
    })
}

/// Whose widget it is, and what there is to say in place of a forecast or a radar picture.
pub fn say(p: &mut Picture, look: &Look, name: &str, words: &str) {
    let t = look.theme;
    let (title, size) = (look.sized(16.0), look.sized(14.0));
    let mut top = look.margin();
    line(p, name, [PAD, top, look.size[0] - PAD, top + picture::height(title)], Align::Left, title, 700, t.ink());
    top += picture::height(title) + 6.0;
    let lines = ((look.size[1] - look.margin() - top) / picture::height(size)).floor().max(1.0) as u32;
    p.write(Words { text: words.into(), at: [PAD, top], wide: look.wide(), lines, align: Align::Left, size, weight: 400, color: t.ink(), halo: None });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_that_do_not_fit_go_in_the_order_given_and_the_rest_stay_inside() {
        let rows = [Row(20.0, KEPT), Row(20.0, 1), Row(20.0, 2), Row(20.0, KEPT)];
        let shown = |tall: f32| stack(rows, 10.0, 10.0 + tall).map(|y| y.is_some());
        assert_eq!([shown(200.0), shown(80.0), shown(79.0), shown(41.0)], [[true; 4], [true; 4], [true, false, true, true], [true, false, false, true]]);
        for tall in [41.0, 60.0, 79.0, 80.0, 133.0, 400.0] {
            let at: Vec<f32> = stack(rows, 10.0, 10.0 + tall).into_iter().flatten().collect();
            assert!(at.windows(2).all(|w| w[1] >= w[0] + 20.0 - 1e-3), "{tall}: {at:?}");
            assert!(at[0] >= 10.0 && at[at.len() - 1] + 20.0 <= 10.0 + tall + 1e-3, "{tall}: {at:?}");
        }
    }
}
