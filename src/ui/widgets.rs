//! The phone's widgets as they'd be on its home screen, dark and light, to look at on a computer.

use rune::{LineCap, Path, Pixels, SharedWindowSpec};

use super::*;
use crate::theme::Theme;
use crate::widgets::example::{self, Example};
use crate::widgets::picture::{Align, Mark, Picture, Words};

const KEY: &str = "widgets";
const W: f32 = 1520.0;
const H: f32 = 1000.0;
/// How round Android makes a widget's corners, or near enough.
const CORNER: f32 = 24.0;

pub fn scene(view: fn(&State, &mut Cx<State>) -> El) {
    rune::scene_window(SharedWindowSpec::new(KEY, "Widgets", (W, H), view));
}

pub fn usual(_: &State, _: &mut Cx<State>) -> El {
    board(&example::usual())
}

pub fn large_words(_: &State, _: &mut Cx<State>) -> El {
    board(&example::large_words())
}

pub fn old(_: &State, _: &mut Cx<State>) -> El {
    board(&example::old())
}

pub fn other_sizes(_: &State, _: &mut Cx<State>) -> El {
    board(&example::other_sizes())
}

/// The same widgets in both looks, side by side.
fn board(examples: &[Example]) -> El {
    let half = |t: Theme, wall: u32| {
        let all = examples.iter().map(|one| {
            let [x, y] = one.at;
            draw(&one.drawn(t).picture, one.size).absolute(x, y)
        });
        el().size(W / 2.0, H).fill(Color::srgb(wall)).children(all.collect::<Vec<_>>())
    };
    row().size(W, H).child(half(Theme::Dark, 0x33475c)).child(half(Theme::Light, 0xb9cbd8))
}

/// As `Picture.kt` draws it.
fn draw(picture: &Picture, [w, h]: [f32; 2]) -> El {
    let layer = |shape: Shape| canvas(shape).size(w, h).absolute(0.0, 0.0);
    let marks = picture.marks.iter().map(|mark| match mark {
        Mark::Shape { points, color } => layer(Shape::new().fill(points.clone(), *color)),
        Mark::Line { runs, width, color } => {
            let path = runs
                .iter()
                .fold(Path::new(), |path, run| run.iter().enumerate().fold(path, |path, (i, at)| if i == 0 { path.move_to(*at) } else { path.line_to(*at) }));
            layer(Shape::new().stroke_path(&path, *width, LineCap::Round, *color))
        }
        Mark::Box { area: [left, top, right, bottom], radius, color } => {
            el().absolute(*left, *top).size(right - left, bottom - top).radius(*radius).fill(*color)
        }
        Mark::Words(words) => written(words),
        Mark::Pixels { area: [left, top, right, bottom], across, argb } => {
            let rgba = argb.iter().flat_map(|pixel| pixel.rotate_left(8).to_be_bytes()).collect();
            el().absolute(*left, *top).size(right - left, bottom - top).pixels(&Pixels::from_rgba(*across as u32, (argb.len() / across) as u32, rgba))
        }
    });
    el().size(w, h).clip_rounded(CORNER).children(marks.collect::<Vec<_>>())
}

fn written(words: &Words) -> El {
    let style = TextStyle { line_height: words.size * 1.2, ..TextStyle::new(words.size, words.weight as f32) };
    let mut said = text(words.text.clone()).font(style).color(words.color);
    if let Some(halo) = words.halo {
        said = said.text_stroke(1.6, halo);
    }
    let line = row().absolute(words.at[0], words.at[1]).w(words.wide);
    if words.lines > 1 {
        return line.child(said.wrap().w_full().max_lines(words.lines as usize));
    }
    match words.align {
        Align::Left => line,
        Align::Middle => line.justify_center(),
        Align::Right => line.justify_end(),
    }
    .child(said.truncate())
}
