//! The buttons that play a timeline, which the past hour and forecasts share: a step back, play, a step forward, and how fast it
//! goes and what it does at the end.

use super::*;
use crate::playback::{Ending, Speed};

/// The room that [`buttons`] take.
pub const W: f32 = 2.0 * STEP_W + PLAY_W + PACE_W + 4.0;
const STEP_W: f32 = 26.0;
const PLAY_W: f32 = 34.0;
const PACE_W: f32 = 50.0;
const CARD_W: f32 = 296.0;
const CARD_H: f32 = 84.0;

pub fn buttons(s: &State) -> El {
    row()
        .key("playing")
        .w(W)
        .items_center()
        .child(step_button(s, Command::StepBack))
        .child(play_button(s))
        .child(step_button(s, Command::StepForward))
        .child(spacer())
        .child(pace_button(s))
}

fn button(s: &State, key: &'static str, name: &'static str, width: f32, ready: bool) -> El {
    row()
        .key(key)
        .role("button")
        .label(name)
        .help(name)
        .disabled(!ready)
        .size(width, 28.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .hover(s.theme.tint(if ready { 0.06 } else { 0.0 }))
        .press(s.theme.tint(if ready { 0.1 } else { 0.0 }))
        .focusable(true)
}

fn color(s: &State, ready: bool) -> Color {
    if ready { s.theme.ink() } else { s.theme.soft().alpha(0.5) }
}

fn play_button(s: &State) -> El {
    let (ready, playing) = (s.can(Command::Play), s.is_on(Command::Play) == Some(true));
    let color = color(s, ready);
    let icon = if playing {
        Shape::new().rounded_rect([2.0, 1.0, 3.6, 12.0], 1.0, color).rounded_rect([8.4, 1.0, 3.6, 12.0], 1.0, color)
    } else {
        Shape::new().fill(vec![[2.4, 0.8], [12.8, 7.0], [2.4, 13.2]], color)
    };
    let name = if playing { "Pause" } else if s.forecast.on { "Play the forecast" } else { "Play the past hour" };
    button(s, "play", name, PLAY_W, ready).fill(s.theme.tint(if ready { 0.09 } else { 0.0 })).on_press(|s: &mut State, tx: &mut Tx| s.run(Command::Play, tx)).child(canvas(icon).size(14.0, 14.0))
}

/// A bar, and an arrow that leaves it.
fn step_button(s: &State, step: Command) -> El {
    let ready = s.can(step);
    let color = color(s, ready);
    let (key, name, bar, arrow) = match step {
        Command::StepBack => ("step-back", "One step back", 8.6, vec![[7.2, 1.6], [0.8, 6.0], [7.2, 10.4]]),
        _ => ("step-forward", "One step forward", 1.8, vec![[4.8, 1.6], [11.2, 6.0], [4.8, 10.4]]),
    };
    let icon = Shape::new().rounded_rect([bar, 1.6, 1.6, 8.8], 0.6, color).fill(arrow, color);
    button(s, key, name, STEP_W, ready).on_press(move |s: &mut State, tx: &mut Tx| s.run(step, tx)).child(canvas(icon).size(12.0, 12.0))
}

/// The speed and the ending in short. Press it to choose others.
fn pace_button(s: &State) -> El {
    let (t, pace, open) = (s.theme, s.playback.pace, s.playback.pace_open);
    let color = if open { t.ink() } else { t.soft() };
    let ending = match pace.ending {
        Ending::Stop => "M1 6H8M5.4 3.2L8.2 6L5.4 8.8M10.8 2V10",
        Ending::StartOver => "M10.4 6A4.4 4.4 0 1 1 8.9 2.7M9.2 0.8V3.1H6.9",
        Ending::Rock => "M1 6H11M3.6 3.4L1 6L3.6 8.6M8.4 3.4L11 6L8.4 8.6",
    };
    let icon = Shape::new().stroke_svg(ending, 1.3, LineCap::Round, color);
    button(s, "pace", "Speed, and what happens at the end", PACE_W, true)
        .gap(6.0)
        .fill(t.tint(if open { 0.09 } else { 0.05 }))
        .h(24.0)
        .on_press(|s: &mut State| s.playback.pace_open = !s.playback.pace_open)
        .child(text(pace.speed.short_name()).font(CLOCK).color(color))
        .child(canvas(icon).size(12.0, 12.0))
}

/// The choice of speed and ending, over the button it opens from.
pub fn card(s: &State) -> Option<El> {
    // Rainfall has no timeline.
    if !s.playback.pace_open || s.rainfall.shown.is_some() {
        return None;
    }
    let (t, pace) = (s.theme, s.playback.pace);
    let speeds = Speed::ALL.map(|speed| (speed, speed.short_name(), speed.name()));
    let endings = Ending::ALL.map(|ending| (ending, ending.short_name(), ending.name()));
    let rows = col()
        .w(CARD_W)
        .h(CARD_H)
        .padding(6.0)
        .child(settings::choice(t, "Speed", &speeds, pace.speed, State::set_speed))
        .child(settings::choice(t, "At the end", &endings, pace.ending, State::set_ending));
    let left = (s.window[0] - DOCK_W) / 2.0 + DOCK_PAD;
    let top = s.window[1] - dock_h(s) - MARGIN - 2.0 - 8.0 - CARD_H;
    Some(el().key("pace-place").absolute(left.max(MARGIN), top).frame_motion(Anim::INSTANT).child(solid(glass(t, rows)).key("pace-card")))
}
