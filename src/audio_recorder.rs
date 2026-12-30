use anyhow::{Result, anyhow};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use crate::recordings::create_recording_path;

pub struct AudioRecorder {
    sender: mpsc::Sender<Vec<f32>>,
    thread_handle: Option<thread::JoinHandle<Result<()>>>,
    path: PathBuf,
}

impl AudioRecorder {
    pub fn start(organ_name: String, sample_rate: u32) -> Result<Self> {
        Self::start_file(create_recording_path(&organ_name, ".wav")?, sample_rate)
    }

    fn start_file(path: PathBuf, sample_rate: u32) -> Result<Self> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };

        let mut writer = hound::WavWriter::create(&path, spec)?;

        let (tx, rx) = mpsc::channel::<Vec<f32>>();

        let handle = thread::spawn(move || {
            for buffer in rx {
                for sample in buffer {
                    writer.write_sample(sample)?;
                }
            }
            writer.finalize()?;
            log::info!("WAV recording saved.");
            Ok(())
        });

        log::info!("Started recording audio to {:?}", path);

        Ok(Self {
            sender: tx,
            thread_handle: Some(handle),
            path,
        })
    }

    pub fn push(&mut self, buffer: &[f32]) {
        let _ = self.sender.send(buffer.to_vec());
    }

    /// Returns the path of the finished file, or why it isn't complete.
    pub fn stop(self) -> Result<PathBuf> {
        drop(self.sender);
        if let Some(h) = self.thread_handle {
            h.join().map_err(|_| anyhow!("The writer has crashed"))??;
        }
        Ok(self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_file_is_only_reported_if_there_is_one() {
        let path = std::env::temp_dir().join(format!("rp-rec-{}.wav", std::process::id()));
        let mut recorder = AudioRecorder::start_file(path.clone(), 48000).unwrap();
        recorder.push(&[0.5; 960]);
        assert_eq!(recorder.stop().unwrap(), path);
        assert_eq!(hound::WavReader::open(&path).unwrap().duration(), 480);
        std::fs::remove_file(&path).unwrap();

        let missing = path.join("missing").join("a.wav");
        assert!(AudioRecorder::start_file(missing, 48000).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_reported() {
        let mut recorder = AudioRecorder::start_file("/dev/full".into(), 48000).unwrap();
        for _ in 0..50 {
            recorder.push(&[0.5; 960]);
        }
        assert!(recorder.stop().is_err());
    }
}
