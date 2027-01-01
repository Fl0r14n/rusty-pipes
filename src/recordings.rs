//! The folder with the MIDI and audio recordings.

use anyhow::{Result, anyhow, ensure};
use chrono::{Local, NaiveDateTime, TimeDelta};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use utoipa::ToSchema;

use crate::midi_file::read_midi_file;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RecordingKind {
    Midi,
    Audio,
}

/// The kind of file that the sound is recorded to
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    /// 32-bit float
    #[default]
    Wav,
    /// 24 bit, compressed without loss
    Flac,
}

impl RecordingFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
        }
    }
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
    let organ_name = organ_name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let now = Local::now().naive_local();
    Ok(find_unused_path(&dir, &organ_name, now, ending))
}

/// Moves the time on if there is a recording of the same second, which may still be written.
fn find_unused_path(dir: &Path, organ_name: &str, now: NaiveDateTime, ending: &str) -> PathBuf {
    let mut time = now;
    loop {
        let timestamp = time.format("%Y-%m-%d_%H-%M-%S");
        let path = dir.join(format!("{}_{}{}", organ_name, timestamp, ending));
        if !path.exists() {
            return path;
        }
        time += TimeDelta::seconds(1);
    }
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
    } else if extension == "wav" || extension == "flac" {
        Some(RecordingKind::Audio)
    } else {
        None
    }
}

/// Length in seconds
fn read_audio_duration(path: &Path) -> Option<u32> {
    if path.extension()?.eq_ignore_ascii_case("flac") {
        let info = flac_codec::metadata::info(path).ok()?;
        // Unknown if the recording was never finished
        let frames = info.total_samples?.get();
        u32::try_from(frames / u64::from(info.sample_rate.max(1))).ok()
    } else {
        let wav = hound::WavReader::open(path).ok()?;
        Some(wav.duration() / wav.spec().sample_rate.max(1))
    }
}

fn read_recording(path: &Path) -> Option<Recording> {
    let kind = get_kind(path)?;
    let metadata = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let duration_secs = match kind {
        RecordingKind::Midi => read_midi_file(path).ok().map(|info| info.duration_secs),
        RecordingKind::Audio => read_audio_duration(path),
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
    fn recordings_of_the_same_second_get_their_own_files() {
        let dir = std::env::temp_dir().join(format!("rp-names-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let now = "2026-12-31T23:59:59".parse().unwrap();
        let first = find_unused_path(&dir, "St. Anna", now, ".flac");
        assert!(first.ends_with("St. Anna_2026-12-31_23-59-59.flac"));
        fs::write(&first, "x").unwrap();
        let second = find_unused_path(&dir, "St. Anna", now, ".flac");
        assert!(second.ends_with("St. Anna_2027-01-01_00-00-00.flac"));
        fs::remove_dir_all(&dir).unwrap();
    }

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
        let options = flac_codec::encode::Options::default();
        let mut flac = flac_codec::encode::FlacSampleWriter::create(
            dir.join("b.flac"),
            options,
            100,
            24,
            2,
            None,
        )
        .unwrap();
        flac.write(&[0; 800]).unwrap();
        flac.finalize().unwrap();
        fs::write(dir.join("cut.flac"), "fLaC").unwrap();

        let mut found: Vec<_> = list_recordings(&dir)
            .unwrap()
            .into_iter()
            .map(|r| (r.name, r.kind, r.duration_secs))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            found,
            [
                ("b.flac".to_string(), RecordingKind::Audio, Some(4)),
                ("broken.mid".to_string(), RecordingKind::Midi, None),
                ("cut.flac".to_string(), RecordingKind::Audio, None),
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
