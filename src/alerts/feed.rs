//! Asking for the warnings: each of the two requests over and over, on a thread of its own.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::List;
use super::read::read;
use crate::kinds::{self, Source};
use crate::net::{Client, Result};
use crate::recovery::{Connection, Woke, now_ms};
use crate::threads;

const SERVICE: &str = "https://api.weather.gov/alerts";

/// What a feed is told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Now,
    /// No one could be told of a warning: ask the service nothing until the next `Now`.
    Rest,
}

/// Polls for warnings, publishing each new list with when it was asked for, in Unix milliseconds;
/// `None` when the service can't be reached. Only [`Ask::Rest`] pauses it.
pub fn start(source: Source, publish: impl Fn(i64, Option<List>) + Send + 'static) -> Sender<Ask> {
    let (feed, asks) = mpsc::channel();
    // Held by the thread too, so that it polls on whatever becomes of the other end.
    let held = feed.clone();
    threads::start(source.feed_name(), move || {
        let _held = held;
        Feed::new(source).run(&asks, &publish)
    });
    feed
}

impl Source {
    fn feed_name(self) -> &'static str {
        match self {
            Source::Storms => "warning-feed",
            Source::Others => "other-warning-feed",
        }
    }

    /// How often it's asked for.
    fn every(self) -> Duration {
        Duration::from_secs(match self {
            Source::Storms => 20,
            Source::Others => 60,
        })
    }

    fn connect(self) -> Connection {
        match self {
            Source::Storms => Connection::new(),
            // It lets the storms and the radar go first.
            Source::Others => Connection::patient_unnamed(),
        }
    }
}

struct Feed {
    source: Source,
    connection: Connection,
    names: Names,
}

impl Feed {
    fn new(source: Source) -> Self {
        Self { source, connection: source.connect(), names: Names::default() }
    }

    fn run(mut self, asks: &Receiver<Ask>, publish: &impl Fn(i64, Option<List>)) {
        loop {
            let asked_ms = now_ms();
            let answer = ask(&self.connection.client, self.source, &self.names.added);
            let (list, pause) = self.hear(answer);
            let heard = list.is_some();
            publish(asked_ms, list);
            // What the service has added is asked for at once.
            if heard && self.learn_names() {
                continue;
            }
            self.wait(asks, pause);
        }
    }

    /// The list in an answer, or `None` when there is none to go by, and how long to wait before the next try.
    fn hear(&mut self, answer: Result<String>) -> (Option<List>, Duration) {
        match answer.and_then(|json| read(&json)) {
            Ok(list) => {
                self.connection.worked();
                (Some(list), self.source.every())
            }
            Err(error) => {
                eprintln!("warnings: {error}");
                (None, self.connection.failed().min(self.source.every()))
            }
        }
    }

    /// Says whether there's more to ask for. The storms' names never change.
    fn learn_names(&mut self) -> bool {
        self.source == Source::Others && self.names.learn(&self.connection.client, Instant::now())
    }

    /// Waits until it's time to ask again, and for as long as it's told to rest.
    fn wait(&mut self, asks: &Receiver<Ask>, pause: Duration) {
        let mut woke = self.connection.wait(asks, pause);
        while matches!(&woke, Woke::Asked(asked) if asked.last() == Some(&Ask::Rest)) {
            woke = self.connection.wait(asks, None);
        }
        if woke != Woke::Due {
            self.connection.reconnect();
        }
    }
}

fn ask(client: &Client, source: Source, added: &[String]) -> Result<String> {
    let url = address(source, added);
    match source {
        Source::Storms => client.text(&url),
        // On a slow connection it may take a minute.
        Source::Others => Ok(String::from_utf8(client.bytes_while(&url, || true)?.unwrap_or_default())?),
    }
}

fn address(source: Source, added: &[String]) -> String {
    let encoded =
        |name: &str| name.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let events: Vec<String> = kinds::events(source, added).into_iter().map(encoded).collect();
    format!("{SERVICE}/active?status=actual&event={}", events.join(","))
}

/// The warnings the service has added since this was written. It ignores a name it doesn't use rather than refusing the
/// request, so one it renamed would go missing without a word.
#[derive(Default)]
struct Names {
    added: Vec<String>,
    /// When to look again.
    due: Option<Instant>,
}

impl Names {
    /// Looks at the service's own list of names now and then. Says whether there's more to ask for.
    fn learn(&mut self, client: &Client, now: Instant) -> bool {
        const OFTEN: Duration = Duration::from_secs(6 * 3600);
        const RETRY: Duration = Duration::from_secs(10 * 60);
        if self.due.is_some_and(|due| now < due) {
            return false;
        }
        let names = every_name(client);
        self.due = Some(now + if names.is_ok() { OFTEN } else { RETRY });
        let Ok(names) = names else { return false };
        let added = kinds::unknown(names);
        let has_more = added != self.added && !added.is_empty();
        self.added = added;
        has_more
    }
}

/// What the service calls every kind of alert it has.
fn every_name(client: &Client) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Types {
        event_types: Vec<String>,
    }
    let json = client.text(&format!("{SERVICE}/types"))?;
    Ok(serde_json::from_str::<Types>(&json)?.event_types)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::alerts::Warning;
    use crate::alerts::tests::{alert, list};

    #[test]
    fn a_failure_is_never_an_empty_list_and_is_tried_again_within_a_poll() {
        let mut feed = Feed::new(Source::Storms);
        let mut hear = |answer: Result<&str>| {
            let (list, pause) = feed.hear(answer.map(str::to_owned));
            (list.map(|list| list.warnings.len()), pause.as_secs())
        };
        let lost = [(); 6].map(|()| hear(Err("no way through".into())));
        assert_eq!(lost, [2, 4, 8, 16, 20, 20].map(|seconds| (None, seconds)));
        assert_eq!(hear(Ok("<html>Down for maintenance</html>")), (None, 20), "an answer that isn't a list is no better");
        assert_eq!(hear(Ok(r#"{"features":[]}"#)), (Some(0), 20));
        assert_eq!(hear(Err("no way through".into())), (None, 2), "an answer starts the count again");
    }

    #[test]
    fn a_warning_the_service_adds_is_listed_and_a_test_is_not() {
        let one = |event: &str, vtec: &str, more: &str| list(&[alert(event, "null", vtec, more)]).unwrap().len();
        assert_eq!(one("Meteotsunami Warning", "NEW.KBUF.MT.W.0001", ""), 1);
        assert_eq!(one("Gale Warning", "NEW.KBUF.GL.W.0001", r#","status":"Test""#), 0);
        assert!(list(&[alert("Gale Warning", "null", "NEW.KBUF.GL.W.0001", "").replace("/O.", "/T.")]).unwrap().is_empty());
        let url = address(Source::Others, &["Meteotsunami Warning".to_owned()]);
        assert!(url.contains("Gale%20Warning") && url.ends_with("Meteotsunami%20Warning") && !url.contains("Tornado"));
        assert!(
            address(Source::Storms, &[])
                .ends_with("event=Tornado%20Warning,Severe%20Thunderstorm%20Warning,Flash%20Flood%20Warning,Tornado%20Watch,Severe%20Thunderstorm%20Watch")
        );
    }

    /// Prints how many there were. What the app lists is checked against the service's whole list, read on its own.
    #[test]
    #[ignore = "asks the Weather Service"]
    fn every_warning_in_force_is_listed() {
        let client = Client::unnamed();
        let mut names = Names::default();
        names.learn(&client, Instant::now());
        assert_eq!(names.added, [""; 0], "the service has kinds of warning that aren't in the table");
        let answers = Source::ALL.map(|source| ask(&client, source, &names.added).unwrap());
        let whole = String::from_utf8(client.bytes_while(&format!("{SERVICE}/active?status=actual"), || true).unwrap().unwrap()).unwrap();
        let took = Instant::now();
        let lists = answers.map(|json| read(&json).unwrap());
        let took = took.elapsed();
        assert!(lists.iter().all(|l| !l.incomplete));
        let listed: Vec<&Warning> = lists.iter().flat_map(|l| &l.warnings).collect();

        let whole: Value = serde_json::from_str(&whole).unwrap();
        let text = |f: &Value, field: &str| f["properties"][field].as_str().unwrap_or_default().to_owned();
        let codes = |f: &Value| {
            f["properties"]["parameters"]["VTEC"].as_array().map_or_else(Vec::new, |all| all.iter().map(|v| v.as_str().unwrap().to_owned()).collect::<Vec<_>>())
        };
        let ended = |f: &Value| {
            text(f, "messageType") == "Cancel" || !codes(f).is_empty() && codes(f).iter().all(|v| [".CAN.", ".EXP.", ".UPG."].iter().any(|end| v.contains(end)))
        };
        let ours = |event: &str| event.contains("Warning") || event.contains("Evacuation") || event == "Tornado Watch" || event == "Severe Thunderstorm Watch";
        let all = whole["features"].as_array().unwrap();
        let sent: Vec<&Value> = all.iter().filter(|f| ours(&text(f, "event")) && !ended(f)).collect();
        let is_listed = |f: &&&Value| {
            let ugc: Vec<&str> = f["properties"]["geocode"]["UGC"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
            listed.iter().any(|w| w.event == text(f, "event") && ugc.iter().all(|c| w.zones.iter().any(|z| z.ends_with(c))))
        };
        let missing: Vec<String> = sent.iter().filter(|f| !is_listed(f)).map(|f| format!("{} {}", text(f, "event"), text(f, "areaDesc"))).collect();
        let extra: Vec<&str> = listed.iter().filter(|w| !sent.iter().any(|f| text(f, "event") == w.event)).map(|w| w.key.as_str()).collect();
        let undrawn: usize = listed.iter().map(|w| w.area.missing).sum();
        println!(
            "{} alerts in all, {} of them ours, in {} warnings; {} missing, {} extra; {undrawn} zones not on the map; read in {took:?}",
            all.len(),
            sent.len(),
            listed.len(),
            missing.len(),
            extra.len()
        );
        assert!(missing.is_empty() && extra.is_empty(), "missing {missing:?}, extra {extra:?}");
    }
}
