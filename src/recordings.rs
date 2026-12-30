//! The folder with the MIDI and audio recordings.

use anyhow::{Result, anyhow, ensure};
use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};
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
    pub path: PathBuf,
    pub kind: RecordingKind,
    pub size: u64,
    pub modified_secs: u64,         // Since 1970
    pub duration_secs: Option<u32>, // None if the file can't be read
}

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
        let absolute = base.join("secret.mid").to_string_lossy().into_owned();
        for name in ["../secret.mid", "notes.txt", "gone.wav", "", "..", &absolute] {
            assert!(find_recording(&dir, name).is_err(), "{name}");
        }
        fs::remove_dir_all(&base).unwrap();
    }
}
