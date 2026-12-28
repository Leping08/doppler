//! A widget's picture as a list of shapes and words, in points from its top left. Android draws them itself, so that they're as
//! sharp as its screen and in its own letters: [`Picture::bytes`] is read by `Picture.kt`.

use std::ops::RangeFrom;

use rune::{Color, Path};

use crate::theme::Theme;
use crate::ui::week::pictures;
use crate::week::read::Kind;

/// Left, top, right and bottom.
pub type Area = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub text: String,
    /// The top left of the room they have, and its width. What doesn't fit is cut short.
    pub at: [f32; 2],
    pub wide: f32,
    pub lines: u32,
    pub align: Align,
    pub size: f32,
    pub weight: u32,
    pub color: Color,
    /// Set behind them so that they can be read over the radar.
    pub halo: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Shape {
        points: Vec<[f32; 2]>,
        color: Color,
    },
    /// Any number of runs, drawn as one so that none darkens another it crosses.
    Line {
        runs: Vec<Vec<[f32; 2]>>,
        width: f32,
        color: Color,
    },
    Box {
        area: Area,
        radius: f32,
        color: Color,
    },
    Words(Words),
    /// Rows of 0xAARRGGBB from the top left.
    Pixels {
        area: Area,
        across: usize,
        argb: Vec<u32>,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub marks: Vec<Mark>,
}

pub fn argb(color: Color) -> u32 {
    let hex = color.hex();
    u32::from_str_radix(&hex[1..], 16).expect("it's eight digits").rotate_right(8)
}

/// About how wide some words are. Every phone has its own letters, so it leaves a little over.
pub fn width(text: &str, size: f32) -> f32 {
    let of = |c: char| match c {
        'i' | 'l' | 'j' | '.' | ',' | ':' | '\'' | '\u{2019}' | '|' => 0.28,
        ' ' | 'f' | 't' | 'r' | '/' | '-' => 0.36,
        '%' => 1.0,
        'm' | 'w' | 'M' | 'W' => 0.88,
        'A'..='Z' => 0.67,
        '0'..='9' => 0.62,
        _ => 0.57,
    };
    text.chars().map(of).sum::<f32>() * size
}

/// How tall a line of words is.
pub fn height(size: f32) -> f32 {
    size * 1.2
}

impl Picture {
    pub fn next(&self) -> usize {
        self.marks.len()
    }

    pub fn write(&mut self, words: Words) {
        self.marks.push(Mark::Words(words));
    }

    pub fn line(&mut self, run: Vec<[f32; 2]>, width: f32, color: Color) {
        self.marks.push(Mark::Line { runs: vec![run], width, color });
    }

    pub fn fill(&mut self, area: Area, radius: f32, color: Color) {
        self.marks.push(Mark::Box { area, radius, color });
    }

    /// A small picture of the weather, by its middle.
    pub fn sky(&mut self, t: Theme, kind: Kind, by_day: bool, middle: [f32; 2], size: f32) {
        let scale = size / 24.0;
        for (path, color) in pictures::lines(t, kind, by_day) {
            let place = |[x, y]: [f32; 2]| [middle[0] + (x - 12.0) * scale, middle[1] + (y - 12.0) * scale];
            let runs = runs(path).into_iter().map(|run| run.into_iter().map(place).collect()).collect();
            self.marks.push(Mark::Line { runs, width: pictures::LINE * scale, color });
        }
    }

    /// Makes the marks from one on fainter, as for what's old.
    pub fn fade(&mut self, marks: RangeFrom<usize>, left: f32) {
        for mark in &mut self.marks[marks] {
            match mark {
                Mark::Shape { color, .. } | Mark::Line { color, .. } | Mark::Box { color, .. } => color.a *= left,
                Mark::Words(words) => words.color.a *= left,
                Mark::Pixels { .. } => {}
            }
        }
    }

    /// As `Picture.kt` reads it: numbers have their highest byte first, as Java's do.
    pub fn bytes(&self, out: &mut Vec<u8>) {
        fn number(out: &mut Vec<u8>, n: usize) {
            out.extend((n as i32).to_be_bytes());
        }
        fn floats(out: &mut Vec<u8>, all: &[f32]) {
            all.iter().for_each(|n| out.extend(n.to_be_bytes()));
        }
        fn points(out: &mut Vec<u8>, run: &[[f32; 2]]) {
            number(out, run.len());
            floats(out, run.as_flattened());
        }
        for mark in &self.marks {
            match mark {
                Mark::Shape { points: run, color } => {
                    out.push(1);
                    out.extend(argb(*color).to_be_bytes());
                    points(out, run);
                }
                Mark::Line { runs, width, color } => {
                    out.push(2);
                    out.extend(argb(*color).to_be_bytes());
                    floats(out, &[*width]);
                    number(out, runs.len());
                    runs.iter().for_each(|run| points(out, run));
                }
                Mark::Box { area, radius, color } => {
                    out.push(3);
                    out.extend(argb(*color).to_be_bytes());
                    floats(out, area);
                    floats(out, &[*radius]);
                }
                Mark::Words(words) => {
                    out.push(4);
                    out.extend(argb(words.color).to_be_bytes());
                    out.extend(words.halo.map_or(0, argb).to_be_bytes());
                    floats(out, &[words.size, words.at[0], words.at[1], words.wide]);
                    [words.weight as usize, words.lines as usize, words.align as usize].into_iter().for_each(|n| number(out, n));
                    text(out, &words.text);
                }
                Mark::Pixels { area, across, argb } => {
                    out.push(5);
                    floats(out, area);
                    number(out, *across);
                    number(out, argb.len() / across);
                    argb.iter().for_each(|pixel| out.extend(pixel.to_be_bytes()));
                }
            }
        }
    }
}

pub fn text(out: &mut Vec<u8>, words: &str) {
    out.extend((words.len() as i32).to_be_bytes());
    out.extend(words.as_bytes());
}

/// An icon's path as straight lines short enough to look round. Android has nothing to read such a path with.
fn runs(path: &str) -> Vec<Vec<[f32; 2]>> {
    const STEP: f32 = 0.4;
    let run = |path: &str| {
        let path = Path::from_svg(&format!("M{path}"));
        let length = path.length();
        let steps = (length / STEP).ceil().max(1.0) as usize;
        (0..=steps).filter_map(|i| Some(path.sample_at(length * i as f32 / steps as f32)?.point)).collect()
    };
    path.split('M').skip(1).map(run).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_written_as_android_has_them() {
        assert_eq!(argb(Color::srgb(0x5b9dff)), 0xff5b9dff);
        assert_eq!(argb(Color::srgba(0x5b9dff80)), 0x805b9dff);
    }

    #[test]
    fn every_icon_becomes_lines_inside_its_own_square() {
        use Kind::*;
        for kind in [Clear, PartlyCloudy, MostlyCloudy, Cloudy, Fog, Haze, Rain, Storms, Snow, Mixed, FreezingRain, Hurricane] {
            for by_day in [true, false] {
                let mut picture = Picture::default();
                picture.sky(Theme::Dark, kind, by_day, [12.0, 12.0], 24.0);
                assert!(!picture.marks.is_empty());
                for mark in &picture.marks {
                    let Mark::Line { runs, .. } = mark else { panic!("only lines") };
                    assert!(runs.iter().all(|run| run.len() > 1), "{kind:?}");
                    assert!(runs.as_slice().concat().as_flattened().iter().all(|n| (0.0..=24.0).contains(n)), "{kind:?}");
                }
            }
        }
    }

    #[test]
    fn a_circle_stays_round_and_closes() {
        let [run] = runs("M12 7.4A4.6 4.6 0 1 1 12 16.6A4.6 4.6 0 1 1 12 7.4Z").try_into().expect("one circle");
        assert!(run.iter().all(|[x, y]| ((x - 12.0).hypot(y - 12.0) - 4.6).abs() < 0.1), "{run:?}");
        let (first, last) = (run[0], run[run.len() - 1]);
        assert!((first[0] - last[0]).hypot(first[1] - last[1]) < 0.05);
    }

    #[test]
    fn a_picture_is_written_as_the_phone_reads_it() {
        let mut picture = Picture::default();
        picture.line(vec![[1.0, 2.0], [3.0, 4.0]], 1.5, Color::srgb(0x010203));
        let mut bytes = Vec::new();
        picture.bytes(&mut bytes);
        let floats = |all: &[f32]| all.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        let expected = [vec![2, 0xff, 1, 2, 3], floats(&[1.5]), vec![0, 0, 0, 1, 0, 0, 0, 2], floats(&[1.0, 2.0, 3.0, 4.0])].concat();
        assert_eq!(bytes, expected);
        bytes.clear();
        text(&mut bytes, "44\u{b0}");
        assert_eq!(bytes, [&[0, 0, 0, 4][..], "44\u{b0}".as_bytes()].concat(), "a length in bytes, not letters");
    }
}
