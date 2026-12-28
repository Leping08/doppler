//! The sheet that asks before the clouds' past hour is fetched over mobile data.

use super::*;

/// What the clouds' past hour takes, before it's fetched over mobile data.
pub fn hour(s: &State) -> El {
    let t = s.theme;
    let words = |words: String, weight: f32, color: Color| text(words).font(font(15.5, weight)).color(color).wrap().w_full().px(6.0);
    let button = |key: &'static str, name: &'static str, fill: Color, ink: Color| {
        touch(key, name).w_full().min_h(52.0).radius(14.0).fill(fill).press(t.tint(0.1)).child(text(name).font(font(16.0, 620.0)).color(ink))
    };
    let play = |s: &mut State, tx: &mut Tx| {
        s.close_menu();
        s.start_playing();
        tx.request_poll();
    };
    let all = button("play-hour", "Play", t.accent(), Color::srgb(0xffffff)).on_press(move |s: &mut State, tx: &mut Tx| {
        s.allow_cloud_hour();
        play(s, tx);
    });
    // The radar's own hour is small, and plays without them.
    let radar = (!s.is_satellite_view()).then(|| button("play-radar", "Play the radar without them", t.tint(0.09), t.ink()).on_press(play));
    col()
        .w_full()
        .gap(10.0)
        .child(words(format!("About {} MB of mobile data", s.cloud_hour_mb()), 640.0, t.ink()))
        .child(words("Moving the map while it plays takes more. On Wi\u{2011}Fi it plays without asking.".to_owned(), 460.0, t.soft()))
        .child(all)
        .children(radar)
        .child(button("not-now", "Not now", t.tint(0.09), t.ink()).on_press(close))
}
