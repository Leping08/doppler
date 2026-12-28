//! Gets a field out of a model's files: finds it in their lists of contents, fetches only its pieces, and adds up totals
//! that come in parts. What was used last is kept, for the times beside it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use super::feed::Frame;
use super::grib::{self, Message};
use super::{Earlier, Found, Lead, Part, Piece};
use crate::net::{Client, Result};

/// Pieces no further apart than this come in one request.
const GAP: u64 = 64 << 10;

/// Lists of contents, which every field in a file shares. Each is some tens or hundreds of kilobytes.
#[derive(Default)]
pub struct Contents(Mutex<VecDeque<(String, Arc<str>)>>);

impl Contents {
    const MOST: usize = 24;

    fn held(&self) -> MutexGuard<'_, VecDeque<(String, Arc<str>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, client: &Client, url: &str) -> Result<Arc<str>> {
        if let Some((_, list)) = self.held().iter().find(|(held, _)| held == url) {
            return Ok(list.clone());
        }
        let list: Arc<str> = client.text(url)?.into();
        let mut held = self.held();
        held.push_back((url.to_owned(), list.clone()));
        if held.len() > Self::MOST {
            held.pop_front();
        }
        Ok(list)
    }

    /// Drops one that turned out to be damaged, so that the next try reads it again.
    pub fn forget(&self, url: &str) {
        self.held().retain(|(held, _)| held != url);
    }
}

pub type Read = Vec<(Part, Data)>;
/// Gets pieces of the file for a time.
pub type Reader<'a> = dyn Fn(Lead, &[Piece]) -> Result<Option<Read>> + 'a;

/// One field in the files of one run on one host.
pub struct Files<'a> {
    /// Where it lies in the file for a time. This and the next give `None` once it's no longer wanted.
    pub find: &'a dyn Fn(Lead) -> Result<Option<Found>>,
    pub read: &'a Reader<'a>,
}

impl Files<'_> {
    /// Every piece of a field, from its own file and any earlier ones it needs.
    pub fn gather(&self, frame: &Frame, totals: &Mutex<Totals>) -> Result<Option<Read>> {
        let lead = frame.lead;
        let Some(found) = (self.find)(lead)? else { return Ok(None) };
        let Some(earlier) = found.earlier else { return (self.read)(lead, &found.pieces) };
        if earlier.lead() >= lead {
            return Err("a field that needs a later one".into());
        }
        match earlier {
            Earlier::Before(before) => self.read_both(lead, &found.pieces, before),
            // One at a time: the times beside this one need the same files, and will find them added up.
            Earlier::Rest(before) => self.add_up(frame, found.pieces, before, &mut totals.lock().unwrap_or_else(|e| e.into_inner())),
        }
    }

    /// The pieces for a time, and then the field's at one before it.
    fn read_both(&self, lead: Lead, pieces: &[Piece], before: Lead) -> Result<Option<Read>> {
        let Some(Found { pieces: mut past, .. }) = (self.find)(before)? else { return Ok(None) };
        // What was falling then says nothing of now.
        past.retain(|piece| !matches!(piece.part, Part::Falling(_)));
        let Some(mut all) = (self.read)(lead, pieces)? else { return Ok(None) };
        let Some(past) = (self.read)(before, &past)? else { return Ok(None) };
        all.extend(past);
        Ok(Some(all))
    }

    /// A total from the parts that make it up, kept so that those after it only need what fell since. It goes back to where it's meant
    /// to begin if a part does too, and otherwise to the run's start.
    fn add_up(&self, frame: &Frame, last: Vec<Piece>, before: Lead, totals: &mut Totals) -> Result<Option<Read>> {
        // Those after it, fetched first, may have needed it.
        if let Some(sum) = totals.get(frame) {
            return Ok(Some(vec![(Part::AS_IS, Data::Ready(sum))]));
        }
        let is_part = |lead: &Lead| *lead != frame.since;
        let (mut parts, mut next, mut sum) = (vec![(frame.lead, last)], Some(before).filter(is_part), None);
        while let Some(lead) = next {
            sum = totals.get(&Frame { lead, ..*frame });
            if sum.is_some() {
                break;
            }
            let Some(found) = (self.find)(lead)? else { return Ok(None) };
            parts.push((lead, found.pieces));
            next = found.earlier.map(Earlier::lead);
            if next.is_some_and(|earlier| earlier >= lead) {
                return Err("a total that needs a later one".into());
            }
            next = next.filter(is_part);
        }
        for (lead, pieces) in parts.into_iter().rev() {
            let Some(read) = (self.read)(lead, &pieces)? else { return Ok(None) };
            sum = add_pieces(sum, read)?;
            if let Some(sum) = &sum {
                totals.keep(Frame { lead, ..*frame }, sum.clone());
            }
        }
        Ok(sum.map(|sum| vec![(Part::AS_IS, Data::Ready(sum))]))
    }
}

/// Whether a total was added up from its parts just as far back as a time.
pub fn starts_at(read: &Read, ms: i64) -> bool {
    read.iter().any(|(_, data)| matches!(data, Data::Ready(sum) if sum.from_ms == ms))
}

/// Adds what a file has of a total to what fell before it. A share comes before the piece it's of.
fn add_pieces(mut sum: Option<Message>, read: Read) -> Result<Option<Message>> {
    let mut share = None;
    for (part, data) in read {
        match (part, data.read()?) {
            (Part::Share(convert), mut message) if share.is_none() => {
                message.values.iter_mut().for_each(|value| *value = convert(*value));
                share = Some(message);
            }
            piece => sum = Some(add(sum, piece, share.take())?),
        }
    }
    if share.is_some() { Err("a share without its total".into()) } else { Ok(sum) }
}

/// Adds a part of a total, or the share of it that counts, to what fell before it.
fn add(before: Option<Message>, (part, mut message): (Part, Message), share: Option<Message>) -> Result<Message> {
    let Part::Value(convert) = part else { return Err("a total with something else in it".into()) };
    message.values.iter_mut().for_each(|value| *value = convert(*value));
    if let Some(share) = share {
        let whole = |m: &Message| (m.grid, m.reference_ms, m.from_ms, m.to_ms, m.made);
        if whole(&share) != whole(&message) {
            return Err("a share of another total".into());
        }
        message.values.iter_mut().zip(share.values).for_each(|(value, share)| *value *= share);
    }
    let Some(before) = before else { return Ok(message) };
    if before.grid != message.grid || before.reference_ms != message.reference_ms || before.to_ms != message.from_ms {
        return Err("a total in parts that don't fit together".into());
    }
    message.values.iter_mut().zip(&before.values).for_each(|(value, before)| *value += before);
    (message.from_ms, message.made) = (before.from_ms, before.made.with(message.made)?);
    Ok(message)
}

/// Totals in the field's units, the last used at the end. Only the last few: each may take 15 MB.
#[derive(Default)]
pub struct Totals(Vec<(Frame, Message)>);

impl Totals {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    fn get(&mut self, frame: &Frame) -> Option<Message> {
        // One that several others go on from stays longest.
        let at = self.0.iter().position(|held| held.0 == *frame)?;
        self.0[at..].rotate_left(1);
        self.0.last().map(|held| held.1.clone())
    }

    fn keep(&mut self, frame: Frame, total: Message) {
        const MOST: usize = 4;
        self.0.retain(|held| held.0 != frame);
        self.0.push((frame, total));
        if self.0.len() > MOST {
            self.0.remove(0);
        }
    }
}

/// A field as it came, or one that was worked out here.
#[derive(Clone)]
pub enum Data {
    /// A message, and which of its fields it is. It takes a tenth of the room it does once it's read.
    Packed(Arc<[u8]>, usize),
    Ready(Message),
}

impl Data {
    pub fn read(self) -> Result<Message> {
        match self {
            Data::Packed(message, nth) => grib::read(&message)?.into_iter().nth(nth).ok_or_else(|| "a field that isn't in its message".into()),
            Data::Ready(message) => Ok(message),
        }
    }
}

/// The messages of a file that are here, each with where it starts.
type Messages = Vec<(u64, Arc<[u8]>)>;

/// Files' messages as they came, the last used at the end. A rate needs the same totals as the hour before it, and a forecast
/// played again needs everything again.
#[derive(Default)]
pub struct Downloads(Mutex<Vec<Download>>);

struct Download {
    url: String,
    /// How much of it is here.
    bytes: usize,
    /// Locked while more is on its way, so that nobody else asks for the same.
    messages: Arc<Mutex<Messages>>,
}

impl Downloads {
    const MOST_BYTES: usize = crate::limits::HERE.forecast_parts;

    fn held(&self) -> MutexGuard<'_, Vec<Download>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Pieces of a file, from here where they can be. `None` if `get` gave that.
    pub fn read(&self, url: &str, pieces: &[Piece], get: impl FnMut(u64, Option<u64>) -> Result<Option<Vec<u8>>>) -> Result<Option<Read>> {
        let messages = self.messages_of(url);
        let mut messages = messages.lock().unwrap_or_else(|e| e.into_inner());
        let read = read(pieces, &mut messages, get);
        self.make_room(url, messages.iter().map(|message| message.1.len()).sum());
        read
    }

    /// What's here of a file, which is now the last used.
    fn messages_of(&self, url: &str) -> Arc<Mutex<Messages>> {
        let mut held = self.held();
        let download = match held.iter().position(|download| download.url == url) {
            Some(at) => held.remove(at),
            None => Download { url: url.to_owned(), bytes: 0, messages: Arc::default() },
        };
        let messages = download.messages.clone();
        held.push(download);
        messages
    }

    /// Notes how much of a file is here, and drops those unused for longest if that makes too much.
    fn make_room(&self, url: &str, bytes: usize) {
        let mut held = self.held();
        if let Some(download) = held.iter_mut().find(|download| download.url == url) {
            download.bytes = bytes;
        }
        while held.len() > 1 && held.iter().map(|download| download.bytes).sum::<usize>() > Self::MOST_BYTES {
            held.remove(0);
        }
    }

    pub fn clear(&self) {
        self.held().clear();
    }
}

/// Fetches those pieces of a file that aren't here yet, with those close together in one request. They come in the order asked
/// for, whatever order the file has them in.
fn read(pieces: &[Piece], messages: &mut Messages, mut get: impl FnMut(u64, Option<u64>) -> Result<Option<Vec<u8>>>) -> Result<Option<Read>> {
    let missing: Vec<Piece> = pieces.iter().filter(|piece| !messages.iter().any(|held| held.0 == piece.from)).copied().collect();
    for span in spans(&missing) {
        let Some(bytes) = get(span.from, span.to)? else { return Ok(None) };
        for piece in missing.iter().filter(|piece| piece.from >= span.from && span.to.is_none_or(|to| piece.from < to)) {
            // Two fields may share a message.
            if messages.iter().any(|held| held.0 == piece.from) {
                continue;
            }
            let end = piece.to.map_or(bytes.len(), |to| (to - span.from) as usize);
            let message = bytes.get((piece.from - span.from) as usize..end).ok_or("a field that was cut off")?;
            messages.push((piece.from, message.into()));
        }
    }
    let packed = |piece: &Piece| {
        let message = messages.iter().find(|held| held.0 == piece.from).ok_or("a field that isn't in its file")?;
        Ok((piece.part, Data::Packed(message.1.clone(), piece.nth)))
    };
    pieces.iter().map(packed).collect::<Result<_>>().map(Some)
}

struct Span {
    from: u64,
    to: Option<u64>,
}

/// The requests that cover every piece, in order.
fn spans(pieces: &[Piece]) -> Vec<Span> {
    let mut sorted: Vec<&Piece> = pieces.iter().collect();
    sorted.sort_by_key(|piece| piece.from);
    let mut spans: Vec<Span> = Vec::new();
    for piece in sorted {
        match spans.last_mut() {
            Some(last) if last.to.is_none_or(|to| piece.from <= to.saturating_add(GAP)) => last.to = last.to.zip(piece.to).map(|(a, b)| a.max(b)),
            _ => spans.push(Span { from: piece.from, to: piece.to }),
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::forecast::field::{Field, Kind};
    use crate::forecast::grib::Made;
    use crate::forecast::grid::Grid;
    use crate::forecast::picture::assemble;
    use crate::forecast::{HOUR_MS, Run};

    fn run(hour: i64) -> Run {
        Run::new((20_800 * 24 + hour) * HOUR_MS)
    }

    fn frame(field: Field, hour: u16) -> Frame {
        Frame { model: 0, field, run: run(12), lead: Lead::hours(hour), since: Lead::START }
    }

    fn piece(from: u64, to: u64, part: Part) -> Piece {
        Piece { from, to: Some(to), nth: 0, part }
    }

    #[test]
    fn pieces_close_together_share_a_request() {
        let far = 200 << 10;
        let pieces = [piece(far, far + 50, Part::AS_IS), piece(0, 100, Part::AS_IS), piece(100, 300, Part::AS_IS), piece(1000, 1100, Part::AS_IS)];
        let asked: Vec<_> = spans(&pieces).iter().map(|span| (span.from, span.to)).collect();
        assert_eq!(asked, [(0, Some(1100)), (far, Some(far + 50))]);
        let last = [Piece { to: None, ..piece(500, 0, Part::AS_IS) }, piece(0, 100, Part::AS_IS)];
        assert_eq!(spans(&last).iter().map(|span| (span.from, span.to)).collect::<Vec<_>>(), [(0, None)]);
    }

    #[test]
    fn a_cut_off_or_damaged_answer_is_an_error_not_a_picture() {
        let pieces = [piece(0, 100, Part::AS_IS)];
        let unpacked = |answer: Vec<u8>| unpack(read(&pieces, &mut Vec::new(), |_, _| Ok(Some(answer.clone())))?.unwrap());
        assert!(unpacked(vec![0; 60]).is_err() && unpacked(vec![0; 100]).is_err() && unpacked(b"GRIB".to_vec()).is_err());
        assert!(read(&pieces, &mut Vec::new(), |_, _| Ok(None)).unwrap().is_none(), "nobody wants it any more");
    }

    #[test]
    fn pieces_come_in_the_order_asked_for_not_the_files() {
        const MESSAGE: &[u8] = include_bytes!("../../assets/example-forecast.grib2");
        let (long, far) = (MESSAGE.len() as u64, 200 << 10);
        let share = Part::Share(|share| share);
        // GFS keeps whether it snowed after the total it's a share of.
        let pieces = [piece(far, far + long, share), piece(0, long, Part::AS_IS)];
        let all = unpack(read(&pieces, &mut Vec::new(), |_, _| Ok(Some(MESSAGE.to_vec()))).unwrap().unwrap()).unwrap();
        assert_eq!(all.iter().map(|piece| piece.0).collect::<Vec<_>>(), [share, Part::AS_IS]);
    }

    fn unpack(read: Read) -> Result<Vec<(Part, Message)>> {
        read.into_iter().map(|(part, data)| Ok((part, data.read()?))).collect()
    }

    #[test]
    fn what_is_here_is_not_asked_for_again() {
        let (downloads, asked) = (Downloads::default(), RefCell::new(Vec::new()));
        let get = |url: &'static str, pieces: &[Piece]| {
            let answer = |from: u64, to: Option<u64>| {
                asked.borrow_mut().push((url, from));
                Ok(Some(vec![from as u8; (to.unwrap() - from) as usize]))
            };
            let read = downloads.read(url, pieces, answer).unwrap().unwrap();
            read.into_iter()
                .map(|(_, data)| if let Data::Packed(bytes, _) = data { (bytes[0], bytes.len()) } else { panic!("nothing was worked out") })
                .collect::<Vec<_>>()
        };
        let far = 20 << 20;
        // The hour after it needs the first of these again, and another.
        assert_eq!(get("a", &[piece(1, 5, Part::AS_IS)]), [(1, 4)]);
        assert_eq!(get("a", &[piece(far, far + 7, Part::AS_IS), piece(1, 5, Part::AS_IS)]), [(0, 7), (1, 4)]);
        assert_eq!(*asked.borrow(), [("a", 1), ("a", far)]);
        for url in ["b", "c", "a", "d", "e"] {
            get(url, &[piece(1, far, Part::AS_IS)]);
        }
        assert!(downloads.held().iter().map(|download| download.bytes).sum::<usize>() <= Downloads::MOST_BYTES);
        assert_eq!(downloads.held().iter().map(|download| download.url.as_str()).collect::<Vec<_>>(), ["c", "a", "d", "e"], "the one unused for longest goes");
        asked.borrow_mut().clear();
        downloads.clear();
        get("a", &[piece(1, 5, Part::AS_IS)]);
        assert_eq!(asked.borrow().len(), 1);
    }

    fn message(from: u16, to: u16, value: f32) -> Message {
        between(Lead::hours(from), Lead::hours(to), value)
    }

    fn between(from: Lead, to: Lead, value: f32) -> Message {
        let grid = Grid::lat_lon(2, 2, [30.0, -100.0], [31.0, -99.0], false).unwrap();
        Message {
            grid,
            reference_ms: run(12).ms,
            from_ms: run(12).at(from),
            to_ms: run(12).at(to),
            made: Made::Alone,
            winds_follow_grid: false,
            values: vec![value; 4],
        }
    }

    /// Files each with what fell in the six hours before, an inch for every hour of the day it ends on.
    fn gathered(hour: u16, totals: &Mutex<Totals>, share: bool, read: &RefCell<Vec<u16>>) -> Vec<(Part, Message)> {
        let files = Files {
            find: &|lead| {
                Ok(Some(Found {
                    pieces: vec![piece(0, 1, Part::AS_IS)],
                    earlier: (lead > Lead::hours(6)).then(|| Earlier::Rest(Lead::hours(lead.in_hours() - 6))),
                }))
            },
            read: &|lead, _| {
                let hour = lead.in_hours();
                read.borrow_mut().push(hour);
                let half = share.then(|| (Part::Share(|percent| percent / 100.0), message(hour - 6, hour, 50.0)));
                Ok(Some(
                    half.into_iter().chain([(Part::AS_IS, message(hour - 6, hour, hour as f32))]).map(|(part, message)| (part, Data::Ready(message))).collect(),
                ))
            },
        };
        unpack(files.gather(&frame(Field::Precipitation, hour), totals).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn a_total_in_parts_is_added_up_once_and_carried_on_from_there() {
        let (totals, read) = (Mutex::default(), RefCell::default());
        let all = gathered(24, &totals, false, &read);
        let picture = assemble(Field::Precipitation, run(12), Lead::hours(24), all).unwrap();
        assert!((picture.at(crate::geo::Point::from_lat_lon(30.5, -99.5)).unwrap().value - 60.0).abs() < 0.1, "6, 12, 18 and 24");
        assert_eq!(*read.borrow(), [6, 12, 18, 24]);
        read.borrow_mut().clear();
        let next = gathered(30, &totals, false, &read);
        assert_eq!((next[0].1.values[0], next[0].1.from_ms, next.len()), (90.0, run(12).ms, 1));
        assert_eq!(*read.borrow(), [30], "the rest is already added up");
        for hour in [36, 42, 48] {
            gathered(hour, &totals, false, &read);
        }
        assert_eq!(totals.lock().unwrap().0.len(), 4, "it doesn't hold on to every one");

        let halves = gathered(24, &Mutex::default(), true, &read);
        assert_eq!(halves[0].1.values[0], 30.0, "only the share of each that counts");
    }

    #[test]
    fn a_quarters_rain_is_added_to_the_hours_total() {
        let read = RefCell::new(Vec::new());
        // Each hour's file has the whole total, an inch an hour, and each quarter's only what fell in it.
        let files = Files {
            find: &|lead| Ok(Some(Found { pieces: vec![piece(0, 1, Part::AS_IS)], earlier: (!lead.is_whole()).then(|| Earlier::Rest(lead.quarter_before())) })),
            read: &|lead, _| {
                read.borrow_mut().push(lead.to_string());
                let fell = if lead.is_whole() { between(Lead::hours(0), lead, lead.in_hours() as f32) } else { between(lead.quarter_before(), lead, 0.25) };
                Ok(Some(vec![(Part::AS_IS, Data::Ready(fell))]))
            },
        };
        let totals = Mutex::default();
        let total = |minutes| {
            let at = Frame { lead: Lead::minutes(minutes), ..frame(Field::Precipitation, 0) };
            let all = unpack(files.gather(&at, &totals).unwrap().unwrap()).unwrap();
            assert_eq!((all[0].1.from_ms, all[0].1.to_ms), (run(12).ms, run(12).at(at.lead)));
            (all[0].1.values[0], std::mem::take(&mut *read.borrow_mut()).join(" "))
        };
        assert_eq!(total(345), (5.75, "5:00 5:15 5:30 5:45".to_owned()));
        assert_eq!(total(330), (5.5, String::new()), "it was on the way");
        assert_eq!(total(360), (6.0, "6:00".to_owned()));
        assert_eq!(total(375), (6.25, "6:00 6:15".to_owned()));
    }

    #[test]
    fn a_total_that_begins_later_reads_nothing_from_before_if_its_parts_allow() {
        let (totals, read) = (Mutex::default(), RefCell::new(Vec::new()));
        // Six hours in each part.
        let files = Files {
            find: &|lead| {
                Ok(Some(Found {
                    pieces: vec![piece(0, 1, Part::AS_IS)],
                    earlier: (lead > Lead::hours(6)).then(|| Earlier::Rest(Lead::hours(lead.in_hours() - 6))),
                }))
            },
            read: &|lead, _| {
                let hour = lead.in_hours();
                read.borrow_mut().push(hour);
                Ok(Some(vec![(Part::AS_IS, Data::Ready(message(hour - 6, hour, hour as f32)))]))
            },
        };
        let total = |since: u16, hour: u16| {
            let all = files.gather(&Frame { since: Lead::hours(since), ..frame(Field::Precipitation, hour) }, &totals).unwrap().unwrap();
            let begins = [since, 0].map(|hour| starts_at(&all, run(12).at(Lead::hours(hour))));
            (unpack(all).unwrap()[0].1.values[0], begins, std::mem::take(&mut *read.borrow_mut()))
        };
        assert_eq!(total(12, 24), (42.0, [true, false], vec![18, 24]));
        assert_eq!(total(12, 30), (72.0, [true, false], vec![30]), "it's carried on from there");
        assert_eq!(total(0, 24), (60.0, [true, true], vec![6, 12, 18, 24]), "one from the start is another total");
        assert_eq!(total(9, 24), (60.0, [false, true], vec![6, 12, 18, 24]), "no part begins at nine");
    }

    #[test]
    fn a_total_that_hour_after_hour_goes_on_from_stays() {
        let mut totals = Totals::default();
        totals.keep(frame(Field::Precipitation, 36), message(0, 36, 1.0));
        for hour in 37..=42 {
            assert!(totals.get(&frame(Field::Precipitation, 36)).is_some(), "hour {hour} needs it");
            totals.keep(frame(Field::Precipitation, hour), message(0, hour, 1.0));
        }
        assert_eq!(totals.0.len(), 4);
    }

    #[test]
    fn parts_that_do_not_fit_are_refused() {
        let six = || Some(message(0, 6, 1.0));
        assert!(add(six(), (Part::AS_IS, message(6, 12, 1.0)), None).is_ok());
        assert!(add(six(), (Part::AS_IS, message(12, 18, 1.0)), None).is_err(), "there's a gap");
        assert!(add(six(), (Part::AS_IS, Message { reference_ms: 0, ..message(6, 12, 1.0) }), None).is_err(), "another run's");
        assert!(add(six(), (Part::AS_IS, message(6, 12, 1.0)), Some(message(0, 6, 1.0))).is_err(), "another part's share");
        let looped = Files { find: &|lead| Ok(Some(Found { pieces: vec![], earlier: Some(Earlier::Rest(lead)) })), read: &|_, _| Ok(Some(Vec::new())) };
        assert!(looped.gather(&frame(Field::Precipitation, 6), &Mutex::default()).is_err(), "it would never end");
    }

    #[test]
    fn what_fell_before_a_step_comes_without_what_was_falling_then() {
        let falling = Part::Falling(|_| Some(Kind::Rain));
        let read = RefCell::new(Vec::new());
        let files = Files {
            find: &|_| Ok(Some(Found { pieces: vec![piece(0, 1, Part::AS_IS), piece(1, 2, falling)], earlier: Some(Earlier::Before(Lead::hours(3))) })),
            read: &|lead, pieces| {
                read.borrow_mut().push((lead.in_hours(), pieces.len()));
                Ok(Some(pieces.iter().map(|p| (p.part, Data::Ready(between(Lead::hours(0), lead, 0.0)))).collect()))
            },
        };
        assert_eq!(files.gather(&frame(Field::Rate, 6), &Mutex::default()).unwrap().unwrap().len(), 3);
        assert_eq!(*read.borrow(), [(6, 2), (3, 1)]);
    }
}
