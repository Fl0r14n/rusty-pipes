use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::organ::Organ;

/// How an organ was left, saved per organ and restored when it is loaded again.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OrganState {
    /// Number of stops of the organ, to notice that its definition has changed.
    pub stop_count: usize,
    pub stops: Vec<SavedStop>,
    pub couplers: BTreeSet<String>,
    pub enclosures: BTreeMap<String, u8>, // Positions of the swell pedals
    /// Levels of the microphones, which aren't part of a combination
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub microphones: BTreeMap<String, u8>,
    /// Pairs of outputs that were chosen for the microphones
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub microphone_pairs: BTreeMap<String, usize>,
    pub tremulants: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedStop {
    pub index: usize,
    /// Finds the stop again if the organ definition has changed.
    pub name: String,
    pub channels: BTreeSet<u8>,
}

impl SavedStop {
    /// Returns the current index of the stop. If the organ has changed, only a
    /// unique name is accepted, because several stops can have the same one.
    pub fn find_in(&self, organ: &Organ, saved_stop_count: usize) -> Option<usize> {
        let is_match = |index: &usize| organ.stops[*index].name == self.name;
        if saved_stop_count == organ.stops.len() && self.index < saved_stop_count {
            if is_match(&self.index) {
                return Some(self.index);
            }
        }
        let mut matches = (0..organ.stops.len()).filter(is_match);
        match (matches.next(), matches.next()) {
            (Some(index), None) => Some(index),
            _ => None,
        }
    }
}

impl OrganState {
    pub fn get_file_path(organ_id: &str) -> PathBuf {
        get_organ_file_path(organ_id, "state")
    }

    /// Returns the default state if nothing was saved yet or the file is damaged.
    pub fn load(path: &Path) -> Self {
        load_json(path).unwrap_or_default()
    }
}

/// The path of a file with settings of one organ.
pub fn get_organ_file_path(organ_id: &str, kind: &str) -> PathBuf {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
        .expect("Could not get configuration file path");
    let parent = config_path.parent().expect("Could not get config parent");
    parent.join(format!("{}.{}.json", organ_id, kind))
}

/// Returns None if nothing was saved yet or the file is damaged. Then a copy of it is kept.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    if !path.exists() {
        return None;
    }
    fs::read_to_string(path)
        .map_err(anyhow::Error::from)
        .and_then(|json| Ok(serde_json::from_str(&json)?))
        .inspect_err(|e| {
            log::warn!("Could not read {:?}: {}", path, e);
            // The next save replaces the file
            let _ = fs::copy(path, path.with_extension("json.damaged"));
        })
        .ok()
}

/// Replaces the file in one step, so that it is never half written.
fn save_json<T: Serialize>(value: &T, path: &Path) -> Result<()> {
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, serde_json::to_string_pretty(value)?)?;
    fs::rename(&temp_path, path)?;
    Ok(())
}

/// Time between two saves. A swell pedal changes the state many times per second.
const SAVE_INTERVAL: Duration = Duration::from_millis(200);

enum WriterMessage<T> {
    Save(T),
    Flush(Sender<()>),
}

/// Saves a file on a thread of its own, which keeps disk access away from the
/// threads that handle notes.
pub struct BackgroundWriter<T>(Sender<WriterMessage<T>>);

impl<T: Serialize + Send + 'static> BackgroundWriter<T> {
    pub fn start(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || run_writer(&rx, &path));
        Self(tx)
    }

    pub fn save(&self, value: T) {
        let _ = self.0.send(WriterMessage::Save(value));
    }

    /// Waits until everything is saved, but not forever.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        let _ = self.0.send(WriterMessage::Flush(tx));
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}

/// Saves the first change at once and later ones after a pause. Only the newest
/// state matters. Ends when the sender is dropped.
fn run_writer<T: Serialize>(rx: &Receiver<WriterMessage<T>>, path: &Path) {
    let mut unsaved: Option<T> = None;
    let mut next_save = Instant::now();
    loop {
        let message = if unsaved.is_some() {
            rx.recv_timeout(next_save.saturating_duration_since(Instant::now()))
        } else {
            rx.recv().map_err(RecvTimeoutError::from)
        };
        let mut waiting = None;
        let is_disconnected = matches!(message, Err(RecvTimeoutError::Disconnected));
        match message {
            Ok(WriterMessage::Save(state)) => {
                unsaved = Some(state);
                if Instant::now() < next_save {
                    continue;
                }
            }
            Ok(WriterMessage::Flush(tx)) => waiting = Some(tx),
            Err(_) => {}
        }
        if let Some(state) = unsaved.take() {
            if let Err(e) = save_json(&state, path) {
                log::error!("Failed to save {:?}: {}", path, e);
            }
            next_save = Instant::now() + SAVE_INTERVAL;
        }
        if let Some(tx) = waiting {
            let _ = tx.send(());
        }
        if is_disconnected {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Stop;

    fn organ(stops: &[&str]) -> Organ {
        Organ {
            stops: stops
                .iter()
                .map(|name| Stop {
                    name: name.to_string(),
                    id_str: String::new(),
                    rank_ids: Vec::new(),
                    division_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn saved(index: usize, name: &str) -> SavedStop {
        SavedStop {
            index,
            name: name.to_string(),
            channels: BTreeSet::from([0, 3]),
        }
    }

    #[test]
    fn finds_stops_after_the_organ_has_changed() {
        let organ = organ(&["Principal 8'", "Flute 4'", "Flute 4'"]);
        assert_eq!(saved(0, "Principal 8'").find_in(&organ, 3), Some(0));
        // Two stops with the same name: the index decides, if nothing has changed
        assert_eq!(saved(2, "Flute 4'").find_in(&organ, 3), Some(2));
        assert_eq!(saved(2, "Flute 4'").find_in(&organ, 4), None);
        // Moved, and removed
        assert_eq!(saved(5, "Principal 8'").find_in(&organ, 6), Some(0));
        assert_eq!(saved(0, "Trumpet 8'").find_in(&organ, 3), None);
    }

    #[test]
    fn saves_and_loads_the_state() {
        let dir = std::env::temp_dir().join(format!("rusty-pipes-state-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.state.json");
        assert_eq!(OrganState::load(&path), OrganState::default());

        let state = OrganState {
            stop_count: 3,
            stops: vec![saved(1, "Flute 4'")],
            couplers: BTreeSet::from(["002".to_string()]),
            enclosures: BTreeMap::from([("001".to_string(), 64)]),
            microphones: BTreeMap::from([("1000".to_string(), 39)]),
            microphone_pairs: BTreeMap::from([("1000".to_string(), 2)]),
            tremulants: BTreeSet::from(["001".to_string()]),
        };
        save_json(&state, &path).unwrap();
        assert_eq!(OrganState::load(&path), state);

        // Fields that a different version doesn't write are allowed to be missing
        fs::write(&path, r#"{"tremulants": ["002"], "something_new": 1}"#).unwrap();
        assert_eq!(OrganState::load(&path).tremulants.len(), 1);
        fs::write(&path, "{ damaged").unwrap();
        assert_eq!(OrganState::load(&path), OrganState::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saves_the_newest_state_before_the_end() {
        let dir = std::env::temp_dir().join(format!("rusty-pipes-writer-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("organ.state.json");
        let writer = BackgroundWriter::start(path.clone());
        for stop_count in 1..=50 {
            writer.save(OrganState {
                stop_count,
                ..Default::default()
            });
        }
        writer.flush();
        let saved = OrganState::load(&path);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved.stop_count, 50);
    }
}
