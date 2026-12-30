//! The folder with the MIDI and audio recordings.

use anyhow::{Result, anyhow, ensure};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use crate::midi_file::read_midi_file;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RecordingKind {
    Midi,
    Audio,
}

#[derive(Debug, Clone)]
pub struct Recording {
    pub name: String,
    pub title: Option<String>, // Given by the user
    pub path: PathBuf,
    pub kind: RecordingKind,
    pub size: u64,
    pub modified_secs: u64,         // Since 1970
    pub duration_secs: Option<u32>, // None if the file can't be read
}

/// The titles of the recordings by file name. The files keep their names, which tell
/// the organ and the time.
#[derive(Debug, Default, Serialize, Deserialize)]
struct RecordingTitles {
    #[serde(default)]
    titles: BTreeMap<String, String>,
}

const MAX_TITLE_CHARS: usize = 100;

/// Prevents that two changes at the same time overwrite each other
static TITLES_LOCK: Mutex<()> = Mutex::new(());

pub fn get_recordings_dir() -> Result<PathBuf> {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;
    let parent = config_path
        .parent()
        .ok_or_else(|| anyhow!("No config parent dir"))?;
    Ok(parent.join("recordings"))
}

/// The path for a new recording that ends now. `ending` follows the time in the name.
pub fn create_recording_path(organ_name: &str, ending: &str) -> Result<PathBuf> {
    let dir = get_recordings_dir()?;
    fs::create_dir_all(&dir)?;
    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
    let organ_name = organ_name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    Ok(dir.join(format!("{}_{}{}", organ_name, timestamp, ending)))
}

/// All recordings in the folder, the latest first.
pub fn list_recordings(dir: &Path) -> Result<Vec<Recording>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut recordings: Vec<Recording> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| read_recording(&entry.path()))
        .collect();
    let mut titles = load_titles(dir).unwrap_or_else(|e| {
        log::error!("Could not read the titles of the recordings: {:#}", e);
        RecordingTitles::default()
    });
    for recording in &mut recordings {
        recording.title = titles.titles.remove(&recording.name);
    }
    recordings.sort_by(|a, b| (b.modified_secs, &b.name).cmp(&(a.modified_secs, &a.name)));
    Ok(recordings)
}

/// Finds a recording by its file name, which must not lead out of the folder.
pub fn find_recording(dir: &Path, name: &str) -> Result<PathBuf> {
    let is_plain = Path::new(name).file_name().is_some_and(|n| n == name);
    ensure!(is_plain && !name.contains('\\'), "Not a file name");
    let path = dir.join(name);
    ensure!(
        get_kind(&path).is_some() && path.is_file(),
        "No such recording"
    );
    Ok(path)
}

/// Gives a recording a title, or none if it is empty.
pub fn set_recording_title(dir: &Path, name: &str, title: &str) -> Result<()> {
    find_recording(dir, name)?;
    let title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    change_titles(dir, |titles| {
        if title.is_empty() {
            titles.remove(name);
        } else {
            titles.insert(name.to_string(), title);
        }
    })
}

pub fn delete_recording(dir: &Path, name: &str) -> Result<()> {
    fs::remove_file(find_recording(dir, name)?)?;
    let cleaned = change_titles(dir, |titles| {
        titles.remove(name);
    });
    // The recording is gone, whatever happens to its title
    if let Err(e) = cleaned {
        log::error!("Could not remove the title of {}: {:#}", name, e);
    }
    Ok(())
}

fn change_titles(dir: &Path, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<()> {
    let _guard = TITLES_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut titles = load_titles(dir)?;
    let before = titles.titles.clone();
    change(&mut titles.titles);
    if titles.titles != before {
        confy::store_path(get_titles_path(dir), &titles)?;
    }
    Ok(())
}

fn load_titles(dir: &Path) -> Result<RecordingTitles> {
    let path = get_titles_path(dir);
    // Reading must not create the file
    if !path.exists() {
        return Ok(RecordingTitles::default());
    }
    Ok(confy::load_path(path)?)
}

fn get_titles_path(dir: &Path) -> PathBuf {
    dir.join("titles.toml")
}

fn get_kind(path: &Path) -> Option<RecordingKind> {
    let extension = path.extension()?.to_ascii_lowercase();
    if extension == "mid" {
        Some(RecordingKind::Midi)
    } else if extension == "wav" {
        Some(RecordingKind::Audio)
    } else {
        None
    }
}

fn read_recording(path: &Path) -> Option<Recording> {
    let kind = get_kind(path)?;
    let metadata = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let duration_secs = match kind {
        RecordingKind::Midi => read_midi_file(path).ok().map(|info| info.duration_secs),
        RecordingKind::Audio => hound::WavReader::open(path)
            .ok()
            .map(|wav| wav.duration() / wav.spec().sample_rate.max(1)),
    };
    Some(Recording {
        name: path.file_name()?.to_string_lossy().into_owned(),
        title: None,
        path: path.to_path_buf(),
        kind,
        size: metadata.len(),
        modified_secs: metadata
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs(),
        duration_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_recordings_and_finds_only_those_in_the_folder() {
        let base = std::env::temp_dir().join(format!("rp-recordings-{}", std::process::id()));
        let dir = base.join("recordings");
        assert!(list_recordings(&dir).unwrap().is_empty());
        fs::create_dir_all(&dir).unwrap();
        fs::write(base.join("secret.mid"), "x").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        fs::write(dir.join("broken.mid"), "x").unwrap();
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 100,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut wav = hound::WavWriter::create(dir.join("sound.wav"), spec).unwrap();
        (0..600).for_each(|_| wav.write_sample(0.0f32).unwrap());
        wav.finalize().unwrap();

        let mut found: Vec<_> = list_recordings(&dir)
            .unwrap()
            .into_iter()
            .map(|r| (r.name, r.kind, r.duration_secs))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            found,
            [
                ("broken.mid".to_string(), RecordingKind::Midi, None),
                ("sound.wav".to_string(), RecordingKind::Audio, Some(3)),
            ]
        );
        assert!(find_recording(&dir, "sound.wav").is_ok());

        let title_of = |name: &str| {
            let mut recordings = list_recordings(&dir).unwrap().into_iter();
            recordings.find(|r| r.name == name).unwrap().title
        };
        assert_eq!(title_of("sound.wav"), None);
        set_recording_title(&dir, "sound.wav", " Präludium \"in Es\" ").unwrap();
        set_recording_title(&dir, "broken.mid", "Other").unwrap();
        assert_eq!(title_of("sound.wav").unwrap(), "Präludium \"in Es\"");
        set_recording_title(&dir, "sound.wav", "  ").unwrap();
        assert_eq!(title_of("sound.wav"), None);
        assert!(set_recording_title(&dir, "gone.wav", "x").is_err());
        // A later file with the same name must not get the old title
        delete_recording(&dir, "broken.mid").unwrap();
        fs::write(dir.join("broken.mid"), "x").unwrap();
        assert_eq!(title_of("broken.mid"), None);
        fs::write(dir.join("titles.toml"), "[[damaged").unwrap();
        fs::write(dir.join("other.wav"), "x").unwrap();
        assert!(delete_recording(&dir, "other.wav").is_ok());
        assert!(!dir.join("other.wav").exists());
        fs::remove_file(dir.join("titles.toml")).unwrap();

        let absolute = base.join("secret.mid").to_string_lossy().into_owned();
        for name in ["../secret.mid", "notes.txt", "gone.wav", "", "..", &absolute] {
            assert!(find_recording(&dir, name).is_err(), "{name}");
        }
        fs::remove_dir_all(&base).unwrap();
    }
}
