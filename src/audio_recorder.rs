use anyhow::{Result, anyhow};
use flac_codec::encode::{FlacSampleWriter, Options};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

use crate::recordings::{RecordingFormat, create_recording_path};

const CHANNELS: u8 = 2;
const FLAC_BITS: u32 = 24;
/// Space for the table that lets players jump. It is only known at the end of the
/// recording and is left out if it doesn't fit. Enough for 10 hours.
const FLAC_PADDING: u32 = 64 * 1024;
/// From -0.2 to 1.0. About 190 kbit/s, where hardly anyone hears a difference.
const OGG_QUALITY: f32 = 0.6;

pub struct AudioRecorder {
    sender: mpsc::Sender<Vec<f32>>,
    thread_handle: Option<thread::JoinHandle<Result<()>>>,
    path: PathBuf,
}

impl AudioRecorder {
    pub fn start(organ_name: String, sample_rate: u32, format: RecordingFormat) -> Result<Self> {
        let path = create_recording_path(&organ_name, &format!(".{}", format.extension()))?;
        Self::start_file(path, sample_rate, format)
    }

    fn start_file(path: PathBuf, sample_rate: u32, format: RecordingFormat) -> Result<Self> {
        let file = BufWriter::new(File::create(&path)?);
        let (tx, rx) = mpsc::channel::<Vec<f32>>();

        let handle = thread::spawn(move || {
            match format {
                RecordingFormat::Wav => write_wav(file, sample_rate, rx)?,
                RecordingFormat::Flac => write_flac(file, sample_rate, rx)?,
                RecordingFormat::Ogg => write_ogg(file, sample_rate, rx)?,
            }
            log::info!("{} recording saved.", format.name());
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

    /// Returns the path of the finished file, or why it isn't complete. Waits until
    /// everything is written, so don't call it on the audio thread.
    pub fn stop(self) -> Result<PathBuf> {
        drop(self.sender);
        if let Some(h) = self.thread_handle {
            h.join().map_err(|_| anyhow!("The writer has crashed"))??;
        }
        Ok(self.path)
    }
}

fn write_wav(
    file: BufWriter<File>,
    sample_rate: u32,
    buffers: mpsc::Receiver<Vec<f32>>,
) -> Result<()> {
    let spec = hound::WavSpec {
        channels: CHANNELS as u16,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::new(file, spec)?;
    for buffer in buffers {
        for sample in buffer {
            writer.write_sample(sample)?;
        }
    }
    writer.finalize()?;
    Ok(())
}

fn write_flac(
    mut file: BufWriter<File>,
    sample_rate: u32,
    buffers: mpsc::Receiver<Vec<f32>>,
) -> Result<()> {
    let options = Options::default().padding(FLAC_PADDING)?;
    let mut writer =
        FlacSampleWriter::new(&mut file, options, sample_rate, FLAC_BITS, CHANNELS, None)?;
    for buffer in buffers {
        let samples: Vec<i32> = buffer.into_iter().map(to_flac_sample).collect();
        writer.write(&samples)?;
    }
    writer.finalize()?;
    // Dropping the file would hide that the disk is full
    file.flush()?;
    Ok(())
}

fn write_ogg(
    file: BufWriter<File>,
    sample_rate: u32,
    buffers: mpsc::Receiver<Vec<f32>>,
) -> Result<()> {
    let sample_rate = NonZeroU32::new(sample_rate).ok_or_else(|| anyhow!("No sample rate"))?;
    let channels = const { NonZeroU8::new(CHANNELS).unwrap() };
    let quality = VorbisBitrateManagementStrategy::QualityVbr {
        target_quality: OGG_QUALITY,
    };
    let mut encoder = VorbisEncoderBuilder::new(sample_rate, channels, file)?
        .bitrate_management_strategy(quality)
        .build()?;
    for buffer in buffers {
        let (left, right): (Vec<f32>, Vec<f32>) = buffer
            .chunks_exact(2)
            .map(|frame| (frame[0], frame[1]))
            .unzip();
        encoder.encode_audio_block([left, right])?;
    }
    encoder.finish()?.flush()?;
    Ok(())
}

/// FLAC only has whole numbers, so what is too loud for them is cut off.
fn to_flac_sample(sample: f32) -> i32 {
    const MAX: f32 = ((1 << (FLAC_BITS - 1)) - 1) as f32;
    (sample.clamp(-1.0, 1.0) * MAX).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use flac_codec::decode::FlacSampleReader;
    use flac_codec::metadata;

    fn get_test_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rp-rec-{}-{}", std::process::id(), name))
    }

    #[test]
    fn a_complete_file_is_only_reported_if_there_is_one() {
        let path = get_test_path("complete.wav");
        let mut recorder =
            AudioRecorder::start_file(path.clone(), 48000, RecordingFormat::Wav).unwrap();
        recorder.push(&[0.5; 960]);
        assert_eq!(recorder.stop().unwrap(), path);
        assert_eq!(hound::WavReader::open(&path).unwrap().duration(), 480);
        std::fs::remove_file(&path).unwrap();

        for format in [
            RecordingFormat::Wav,
            RecordingFormat::Flac,
            RecordingFormat::Ogg,
        ] {
            let missing = path.join("missing").join("a");
            assert!(AudioRecorder::start_file(missing, 48000, format).is_err());
        }
    }

    #[test]
    fn flac_keeps_the_sound_and_cuts_off_what_is_too_loud() {
        let path = get_test_path("sound.flac");
        let mut recorder =
            AudioRecorder::start_file(path.clone(), 44100, RecordingFormat::Flac).unwrap();
        // Not a whole number of FLAC blocks, in buffers that don't fit them either
        let sound: Vec<f32> = (0..20_000).map(|i| (i as f32 * 0.05).sin() * 1.5).collect();
        sound.chunks(512).for_each(|buffer| recorder.push(buffer));
        recorder.stop().unwrap();

        let info = metadata::info(&path).unwrap();
        assert_eq!((info.sample_rate, info.channels.get()), (44100, 2));
        assert_eq!(info.total_samples.unwrap().get(), 10_000);
        let mut samples = Vec::new();
        let mut reader = FlacSampleReader::open(&path).unwrap();
        reader.read_to_end(&mut samples).unwrap();
        assert_eq!(samples.len(), sound.len());
        for (sample, original) in samples.iter().zip(&sound) {
            let decoded = *sample as f32 / 8_388_607.0;
            assert!((decoded - original.clamp(-1.0, 1.0)).abs() < 1e-6);
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn ogg_sounds_the_same_and_has_the_same_length() {
        let path = get_test_path("sound.ogg");
        let mut recorder =
            AudioRecorder::start_file(path.clone(), 48000, RecordingFormat::Ogg).unwrap();
        // Another tone on each side
        let tone = |i: usize, hz: f32| (i as f32 / 48000.0 * hz * std::f32::consts::TAU).sin();
        let sound: Vec<f32> = (0..150_000)
            .flat_map(|i| [tone(i, 440.0) * 0.5, tone(i, 660.0) * 0.25])
            .collect();
        sound.chunks(512).for_each(|buffer| recorder.push(buffer));
        recorder.stop().unwrap();

        let mut decoder = vorbis_rs::VorbisDecoder::new(File::open(&path).unwrap()).unwrap();
        assert_eq!(decoder.sampling_frequency().get(), 48000);
        let mut decoded = Vec::new();
        while let Some(block) = decoder.decode_audio_block().unwrap() {
            let sides = block.samples();
            decoded.extend(sides[0].iter().zip(sides[1]).flat_map(|(l, r)| [*l, *r]));
        }
        assert_eq!(decoded.len(), sound.len());
        let differences = decoded.iter().zip(&sound).map(|(a, b)| (a - b).powi(2));
        let difference = (differences.sum::<f32>() / sound.len() as f32).sqrt();
        assert!(difference < 0.01, "{difference}");
        assert!(std::fs::metadata(&path).unwrap().len() < sound.len() as u64 / 2);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn players_can_jump_in_long_flac_recordings() {
        let path = get_test_path("long.flac");
        let mut recorder =
            AudioRecorder::start_file(path.clone(), 1000, RecordingFormat::Flac).unwrap();
        let minute = vec![0.0; 2 * 1000 * 60];
        (0..60).for_each(|_| recorder.push(&minute));
        recorder.stop().unwrap();
        let table: Option<metadata::SeekTable> =
            metadata::read_block(File::open(&path).unwrap()).unwrap();
        assert!(table.unwrap().points.len() >= 350);
        std::fs::remove_file(&path).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_reported() {
        for format in [
            RecordingFormat::Wav,
            RecordingFormat::Flac,
            RecordingFormat::Ogg,
        ] {
            let mut recorder =
                AudioRecorder::start_file("/dev/full".into(), 48000, format).unwrap();
            for i in 0..200 {
                let noise: Vec<f32> = (0..960).map(|n| ((n * n * (i + 7)) as f32).sin()).collect();
                recorder.push(&noise);
            }
            assert!(recorder.stop().is_err());
        }
    }
}
