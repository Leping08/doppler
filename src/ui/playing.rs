//! The buttons that play a timeline, which the past hour and forecasts share: a step back, play and a step forward.

use super::*;

/// The room that [`buttons`] take.
pub const W: f32 = 2.0 * STEP_W + PLAY_W;
const STEP_W: f32 = 26.0;
const PLAY_W: f32 = 34.0;

pub fn buttons(s: &State) -> El {
    row().key("playing").w(W).items_center().child(step_button(s, Command::StepBack)).child(play_button(s)).child(step_button(s, Command::StepForward))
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

/// What a press on play does now.
pub fn play_name(s: &State) -> &'static str {
    if s.is_on(Command::Play) == Some(true) {
        "Pause"
    } else if s.forecast.on {
        "Play the forecast"
    } else {
        "Play the past hour"
    }
}

fn play_button(s: &State) -> El {
    let (ready, playing) = (s.can(Command::Play), s.is_on(Command::Play) == Some(true));
    let color = color(s, ready);
    let icon = if playing {
        Shape::new().rounded_rect([2.0, 1.0, 3.6, 12.0], 1.0, color).rounded_rect([8.4, 1.0, 3.6, 12.0], 1.0, color)
    } else {
        Shape::new().fill(vec![[2.4, 0.8], [12.8, 7.0], [2.4, 13.2]], color)
    };
    button(s, "play", play_name(s), PLAY_W, ready)
        .fill(s.theme.tint(if ready { 0.09 } else { 0.0 }))
        .on_press(|s: &mut State, tx: &mut Tx| s.run(Command::Play, tx))
        .child(canvas(icon).size(14.0, 14.0))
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
