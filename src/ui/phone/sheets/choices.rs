//! The sheets to choose from: what the view shows, the forecast's model and run, how a timeline plays, and whether to fetch the
//! clouds' hour.

use super::super::parts::{BACK, DOWN, ONWARD, Showing, UP, chip, two_lines};
use super::switches::{solidity, with_solidity};
use super::*;
use crate::forecast::MODELS;
use crate::forecast::ensemble::View;
use crate::playback::{Ending, Speed};

/// The products, cloud pictures, rainfall or forecast fields, whichever the view has.
pub fn what_to_show(s: &State) -> El {
    let all = col().w_full().gap(6.0);
    let smooth = group(s.theme).child(switch(s, Command::Smooth, None));
    match Showing::now(s) {
        Showing::Forecast => all.children(many(s)).children(fields(s)).child(smooth),
        Showing::Rainfall => all.child(periods(s)).child(smooth),
        Showing::Satellite => all.child(with_solidity(s).child(solidity(s))).child(gives_way(s, pictures(s))),
        Showing::Radar => all
            .child(products(s))
            .children((!s.national).then(|| group(s.theme).child(tilt(s))))
            .child(group(s.theme).child(switch(s, Command::Dealias, None)))
            .child(smooth),
    }
}

/// The forecast's fields, by what they're about.
fn fields(s: &State) -> Vec<El> {
    let (t, chosen) = (s.theme, s.forecast.field());
    let mut all = Vec::new();
    for of in crate::forecast::field::Group::ALL {
        let some: Vec<Field> = s.forecast.fields().into_iter().filter(|field| field.view() == chosen.view() && field.group() == of).collect();
        if some.is_empty() {
            continue;
        }
        let rows = some.into_iter().map(|field| {
            choice(t, field.name(), Some(field.about().to_owned()), field == chosen, true).on_press(move |s: &mut State| {
                s.choose_field(field);
                s.close_menu();
            })
        });
        all.extend([title(t, of.name()), group(t).children(rows)]);
    }
    all
}

fn periods(s: &State) -> El {
    group(s.theme).children(Period::ALL.map(|period| {
        let on = s.rainfall.shown == Some(period);
        choice(s.theme, period.name(), None, on, true).on_press(move |s: &mut State| s.show_rainfall(period))
    }))
}

fn pictures(s: &State) -> El {
    group(s.theme).children(Clouds::ALL.map(|kind| {
        let (meaning, on) = (satellite::meaning(kind).to_owned(), s.layers.clouds == kind);
        choice(s.theme, kind.name(), Some(meaning), on, true).on_press(move |s: &mut State| s.show_clouds(kind))
    }))
}

fn products(s: &State) -> El {
    group(s.theme).children(Product::ALL.into_iter().map(|product| {
        let (on, can) = (s.is_on(Command::Show(product)) == Some(true), s.can(Command::Show(product)));
        let about = if can { dock::about(s, product) } else { "Not measured by airport radars".to_owned() };
        choice(s.theme, product.name(), Some(about), on, can).on_press(move |s: &mut State| s.choose(product))
    }))
}

/// What to see of many forecasts together, and what that means. `None` for a single forecast.
fn many(s: &State) -> Option<El> {
    s.forecast.model().members()?;
    let (t, now, there) = (s.theme, s.forecast.field().view(), s.forecast.views());
    let ways = View::ALL.into_iter().filter(|view| there.contains(view)).fold(chips(t, "How to look at many forecasts"), |group, view| {
        group.child(chip(t, view.name(), view.name(), view == now).grow(1.0).on_press(move |s: &mut State| s.choose_view(view)))
    });
    let about = text(now.about()).font(font(13.5, 450.0)).color(t.soft()).wrap().w_full().px(6.0);
    Some(col().w_full().gap(4.0).child(title(t, "From many forecasts")).child(ways).child(about))
}

fn tilt(s: &State) -> El {
    let t = s.theme;
    let name = text("Tilt").font(font(16.0, 540.0)).color(t.ink());
    row()
        .w_full()
        .min_h(60.0)
        .pl(14.0)
        .pr(8.0)
        .gap(8.0)
        .items_center()
        .child(two_lines(name, "Higher looks further up".to_owned(), t.soft()).grow(1.0))
        .child(step(s, "tilt-down", Command::LowerTilt, DOWN))
        .child(text(format!("{:.1}\u{b0}", s.radar.tilt)).font(font(16.0, 640.0)).color(t.ink()))
        .child(step(s, "tilt-up", Command::HigherTilt, UP))
}

/// The forecast's models, and older runs of the one on show.
pub fn models(s: &State) -> El {
    let t = s.theme;
    let mut all = col().w_full().gap(6.0).child(title(t, "Run")).child(group(t).child(run(s)));
    for (name, many) in [("Models", false), ("Many forecasts together", true)] {
        let rows = MODELS.iter().enumerate().filter(|(_, model)| model.members().is_some() == many).map(|(i, model)| {
            let about = format!("{}. {} ahead, {} apart", model.full_name(), forecast::reach_of(*model), forecast::cells_of(*model));
            choice(t, model.name(), Some(about), i == s.forecast.model, s.forecast.can_choose(i)).on_press(move |s: &mut State| {
                s.choose_model(i);
                s.close_menu();
            })
        });
        all = all.child(title(t, name)).child(group(t).children(rows));
    }
    all.children(many(s))
}

/// Which run is on show, between the ways to an older and a newer.
fn run(s: &State) -> El {
    let t = s.theme;
    let older = s.forecast.chosen_run().is_some();
    let (words, _) = forecast::source(s, Side::Left, &jiff::Zoned::now()).unwrap_or(("Finding the newest run".to_owned(), false));
    let name = text(if older { "An older run" } else { "The newest run" }).font(font(16.0, 560.0)).color(if older { t.amber() } else { t.ink() });
    row()
        .w_full()
        .min_h(64.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .child(step(s, "run-older", Command::OlderRun, BACK))
        .child(two_lines(name, words, t.soft()).grow(1.0).items_center())
        .child(step(s, "run-newer", Command::NewerRun, ONWARD))
}

/// A button for a command. The caller says how large it is and what's in it.
fn command_button(s: &State, key: &'static str, spoken: &'static str, command: Command) -> El {
    let can = s.can(command);
    touch(key, spoken)
        .fill(s.theme.tint(0.08))
        .disabled(!can)
        .opacity(if can { 1.0 } else { 0.4 })
        .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
}

/// One with only a picture on it.
fn step(s: &State, key: &'static str, command: Command, picture: &'static str) -> El {
    command_button(s, key, command.name(), command).size(TOUCH, TOUCH).radius(12.0).child(icon(picture, s.theme.ink()))
}

/// Steps, the way back to now, and how a timeline plays.
pub fn pace(s: &State) -> El {
    let (t, pace) = (s.theme, s.playback.pace);
    let step = |key: &'static str, name: &'static str, command: Command, picture: &'static str| {
        let words = text(name).font(font(15.0, 560.0)).color(t.ink());
        let button = command_button(s, key, name, command).grow(1.0).min_h(52.0).gap(4.0).radius(13.0).press(t.tint(0.1));
        button.child(icon(picture, t.ink())).child(words)
    };
    let back = step("step-back", "Back", Command::StepBack, BACK);
    let forward = step("step-forward", "Forward", Command::StepForward, ONWARD);
    let steps = row().w_full().gap(8.0).child(back).child(forward);
    let speeds = Speed::ALL.into_iter().fold(chips(t, "Speed"), |group, speed| {
        group.child(chip(t, speed.short_name(), speed.name(), pace.speed == speed).grow(1.0).on_press(move |s: &mut State| {
            s.set_speed(speed);
            s.save_prefs();
        }))
    });
    let endings = Ending::ALL.into_iter().fold(chips(t, "At the end"), |group, ending| {
        group.child(chip(t, ending.short_name(), ending.name(), pace.ending == ending).grow(1.0).on_press(move |s: &mut State| {
            s.set_ending(ending);
            s.save_prefs();
        }))
    });
    let newest = (!s.forecast.on).then(|| {
        group(t).child(line(t, "newest", "Back to now", None, !s.is_at_newest()).on_press(|s: &mut State| {
            s.show_newest();
            s.close_menu();
        }))
    });
    col().w_full().gap(6.0).child(steps).children(newest).child(title(t, "Speed")).child(speeds).child(title(t, "At the end")).child(endings)
}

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
