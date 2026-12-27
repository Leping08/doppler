//! Tiles kept on disk between launches, for as long as their servers say and never past a set size.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::{Key, Source};

const MOST_BYTES: u64 = crate::limits::HERE.tiles_on_disk;

/// What's known of a tile besides its content.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Label {
    /// Until when it can be used without asking whether it has changed, in Unix milliseconds.
    pub until_ms: i64,
    pub tag: Option<String>,
}

pub struct Cache {
    /// `None` keeps nothing.
    folder: Option<PathBuf>,
    most: u64,
    /// How much is there, once it's been counted.
    total: Mutex<Option<u64>>,
}

impl Cache {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self { folder, most: MOST_BYTES, total: Mutex::new(None) }
    }

    fn path(&self, (source, id): Key) -> Option<PathBuf> {
        let source = match source {
            Source::Streets => "streets",
            Source::Photos => "photos",
            Source::CloseUps => "close-ups",
        };
        Some(self.folder.as_ref()?.join(format!("{source}-{}-{}-{}", id.z, id.x, id.y)))
    }

    /// A tile that was kept, however old. A damaged one counts as gone.
    pub fn get(&self, key: Key) -> Option<(Label, Vec<u8>)> {
        let path = self.path(key)?;
        let mut whole = fs::read(&path).ok()?;
        let end = whole.iter().position(|b| *b == b'\n')?;
        let label = serde_json::from_slice(&whole[..end]).ok()?;
        // Those looked at last are the last to go.
        fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(SystemTime::now())).ok();
        Some((label, whole.split_off(end + 1)))
    }

    pub fn put(&self, key: Key, label: &Label, bytes: &[u8]) {
        if let Err(error) = self.path(key).map_or(Ok(()), |path| self.store(path, label, bytes)) {
            eprintln!("map cache: {error}");
        }
    }

    fn store(&self, path: PathBuf, label: &Label, bytes: &[u8]) -> io::Result<()> {
        let Some(folder) = &self.folder else { return Ok(()) };
        fs::create_dir_all(folder)?;
        let mut whole = serde_json::to_vec(label)?;
        whole.push(b'\n');
        whole.extend_from_slice(bytes);
        // Written aside first: a tile cut short by a crash would look whole.
        let aside = path.with_extension(format!("{}-new", std::process::id()));
        fs::File::create(&aside)?.write_all(&whole)?;
        fs::rename(&aside, &path)?;
        let mut total = self.total.lock().unwrap_or_else(|e| e.into_inner());
        let now = total.unwrap_or(0) + whole.len() as u64;
        *total = Some(if total.is_none() || now > self.most { self.tidy()? } else { now });
        Ok(())
    }

    /// Counts what's there, and if that's too much, drops what was looked at longest ago.
    fn tidy(&self) -> io::Result<u64> {
        let Some(folder) = &self.folder else { return Ok(0) };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for entry in fs::read_dir(folder)?.flatten() {
            if let Ok(meta) = entry.metadata().and_then(|m| Ok((m.modified()?, m.len()))) {
                files.push((meta.0, meta.1, entry.path()));
            }
        }
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total > self.most {
            files.sort();
            for (_, size, path) in files {
                if total <= self.most / 5 * 4 {
                    break;
                }
                if fs::remove_file(path).is_ok() {
                    total -= size;
                }
            }
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiles::TileId;

    fn cache(name: &str, most: u64) -> Cache {
        let folder = std::env::temp_dir().join(format!("doppler-tiles-{name}-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        Cache { most, ..Cache::new(Some(folder)) }
    }

    fn key(x: u32) -> Key {
        (Source::Streets, TileId { z: 14, x, y: 1 })
    }

    #[test]
    fn a_tile_comes_back_with_its_label() {
        let cache = cache("back", 1000);
        let label = Label { until_ms: 7, tag: Some("\"a\nb\"".into()) };
        cache.put(key(1), &label, b"one\ntwo");
        assert_eq!(cache.get(key(1)), Some((label, b"one\ntwo".to_vec())));
        assert_eq!(cache.get(key(2)), None);
        fs::write(cache.path(key(3)).unwrap(), "damaged").unwrap();
        assert_eq!(cache.get(key(3)), None);
        fs::remove_dir_all(cache.folder.unwrap()).unwrap();
    }

    #[test]
    fn it_never_grows_past_its_size_and_drops_the_oldest_first() {
        let cache = cache("size", 1000);
        for x in 0..12 {
            cache.put(key(x), &Label::default(), &[0; 100]);
            let old = SystemTime::now() - std::time::Duration::from_secs(1000 - x as u64);
            fs::File::options().append(true).open(cache.path(key(x)).unwrap()).unwrap().set_modified(old).unwrap();
        }
        let held: u64 = fs::read_dir(cache.folder.as_ref().unwrap()).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum();
        assert!(held <= 1000, "{held}");
        assert!(cache.get(key(0)).is_none() && cache.get(key(11)).is_some());
        fs::remove_dir_all(cache.folder.unwrap()).unwrap();
    }

    #[test]
    fn without_a_folder_nothing_is_kept() {
        let cache = Cache::new(None);
        cache.put(key(1), &Label::default(), b"x");
        assert_eq!(cache.get(key(1)), None);
    }
}
