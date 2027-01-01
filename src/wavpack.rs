//! Reads samples in WavPack format, which GrandOrgue uses in its organ packages. They keep the
//! name of the WAV file that they were made from, and everything else that was in it.

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use wavicle::block::{Block, BlockHeader, Blocks};
use wavicle::format::meta;

use crate::wav::WavFmt;

const HEADER_BYTES: usize = 32;

/// Reads how the samples were stored, without decoding them.
pub fn read_format(path: &Path) -> Result<WavFmt> {
    let mut reader = BufReader::new(File::open(path)?);
    loop {
        let mut block = vec![0; HEADER_BYTES];
        reader.read_exact(&mut block)?;
        let length = BlockHeader::parse(&block)?.block_len();
        block.resize(length, 0);
        reader.read_exact(&mut block[HEADER_BYTES..])?;
        for block in Blocks::new(&block) {
            if let Some(format) = find_format(&block?) {
                return Ok(format);
            }
        }
    }
}

/// Blocks without sound have no format.
fn find_format(block: &Block) -> Option<WavFmt> {
    let flags = block.header.flags;
    if block.header.block_samples == 0 {
        return None;
    }
    let mut parts = block.sub_blocks().flatten();
    let unusual_rate = || {
        let part = parts.find(|part| part.id == meta::SAMPLE_RATE)?;
        let bytes = part.data.get(..3)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]))
    };
    Some(WavFmt {
        audio_format: if flags.is_float() { 3 } else { 1 },
        num_channels: flags.output_channels() as u16,
        sample_rate: flags.sample_rate().or_else(unusual_rate)?,
        bits_per_sample: flags.bytes_per_sample() as u16 * 8,
    })
}

/// Restores the WAV file that was compressed, with its loops and markers.
pub fn restore_wav(path: &Path) -> Result<Vec<u8>> {
    let file = fs::read(path)?;
    restore(&file).with_context(|| format!("Can't read WavPack file {:?}", path))
}

fn restore(file: &[u8]) -> Result<Vec<u8>> {
    let mut length = 0;
    let (mut format, mut frame_count) = (None, None);
    let (mut start, mut end) = (Vec::new(), Vec::new());
    // Tags can follow
    while length == 0 || file[length..].starts_with(b"wvpk") {
        let block = Blocks::new(&file[length..])
            .next()
            .ok_or_else(|| anyhow!("Empty file"))??;
        length += block.header.block_len();
        if format.is_none() {
            format = find_format(&block);
            frame_count = block.header.total_samples;
        }
        for part in block.sub_blocks() {
            let part = part?;
            match part.id {
                meta::RIFF_HEADER => start.extend_from_slice(part.data),
                meta::RIFF_TRAILER => end.extend_from_slice(part.data),
                _ => {}
            }
        }
    }
    let format = format.ok_or_else(|| anyhow!("No sound"))?;
    let samples = wavicle::decode_stream(&file[..length])?.samples;
    let decoded_count = samples.len() / usize::from(format.num_channels);
    if let Some(count) = frame_count
        && count != decoded_count as u64
    {
        return Err(anyhow!("Only {} of {} frames", decoded_count, count));
    }
    let bytes_per_sample = usize::from(format.bits_per_sample / 8);
    let data_size = u32::try_from(samples.len() * bytes_per_sample)?;

    // Other programs leave out the header, or the original wasn't a WAV file
    let is_wav = start.len() > 12
        && [b"RIFF", b"RF64", b"BW64"].contains(&start.first_chunk().unwrap_or(&[0; 4]))
        && start[..start.len() - 4].ends_with(b"data");
    if !is_wav {
        start = make_header(&format, data_size);
        end.clear();
    }
    // The large variants only differ in where the sizes are
    start[..4].copy_from_slice(b"RIFF");
    let size_position = start.len() - 4;
    start[size_position..].copy_from_slice(&data_size.to_le_bytes());
    // Chunks start at even positions, but this byte isn't kept
    if data_size % 2 == 1 && !end.is_empty() && end[0] != 0 {
        end.insert(0, 0);
    }

    let mut wav = start;
    wav.reserve(data_size as usize + end.len());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes()[..bytes_per_sample]);
    }
    wav.extend(end);
    Ok(wav)
}

/// A header that ends with the size of the sound.
fn make_header(format: &WavFmt, data_size: u32) -> Vec<u8> {
    let bytes_per_frame = format.num_channels * (format.bits_per_sample / 8);
    let mut header = Vec::new();
    header.extend(b"RIFF");
    header.extend(data_size.saturating_add(36).to_le_bytes());
    header.extend(b"WAVEfmt ");
    header.extend(16u32.to_le_bytes());
    header.extend(format.audio_format.to_le_bytes());
    header.extend(format.num_channels.to_le_bytes());
    header.extend(format.sample_rate.to_le_bytes());
    header.extend((format.sample_rate * u32::from(bytes_per_frame)).to_le_bytes());
    header.extend(bytes_per_frame.to_le_bytes());
    header.extend(format.bits_per_sample.to_le_bytes());
    header.extend(b"data");
    header.extend(data_size.to_le_bytes());
    header
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavicle::EncodeParams;

    const FORMAT: WavFmt = WavFmt {
        audio_format: 1,
        num_channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 24,
    };

    fn make_samples() -> Vec<i32> {
        let wave = |i: i32| (f64::from(i) * 0.05).sin() * 8_000_000.0;
        (0..3000).map(|i| wave(i) as i32).collect()
    }

    fn encode(samples: &[i32]) -> Vec<u8> {
        let params = EncodeParams {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 24,
        };
        wavicle::encode_int(params, samples).unwrap()
    }

    fn make_wav(samples: &[i32], end: &[u8]) -> Vec<u8> {
        let mut wav = make_header(&FORMAT, samples.len() as u32 * 3);
        for sample in samples {
            wav.extend(&sample.to_le_bytes()[..3]);
        }
        wav.extend(end);
        wav
    }

    /// Adds a part to the first block
    fn add_part(file: &mut Vec<u8>, id: u8, data: &[u8]) {
        assert!(data.len() % 2 == 0);
        let part = [&[id, (data.len() / 2) as u8], data].concat();
        let size = u32::from_le_bytes(file[4..8].try_into().unwrap()) + part.len() as u32;
        file[4..8].copy_from_slice(&size.to_le_bytes());
        file.splice(HEADER_BYTES..HEADER_BYTES, part);
    }

    #[test]
    fn restores_the_original_wav_file() {
        let samples = make_samples();
        let wav = make_wav(&samples, b"smpl\x04\0\0\0loop");
        let mut file = encode(&samples);
        add_part(&mut file, meta::RIFF_TRAILER, b"smpl\x04\0\0\0loop");
        add_part(&mut file, meta::RIFF_HEADER, &wav[..44]);
        assert!(restore(&file).unwrap() == wav);

        for tag in ["TAG", "APETAGEX and more than the size of a header"] {
            let file = [&file, tag.as_bytes()].concat();
            assert!(restore(&file).unwrap() == wav);
        }
    }

    #[test]
    fn keeps_the_markers_of_large_wav_files() {
        let samples = make_samples();
        let wav = make_wav(&samples, b"smpl\x04\0\0\0loop");
        let mut header = wav[..44].to_vec();
        header[..4].copy_from_slice(b"RF64");
        header[40..].fill(0xff);
        let mut file = encode(&samples);
        add_part(&mut file, meta::RIFF_TRAILER, b"smpl\x04\0\0\0loop");
        add_part(&mut file, meta::RIFF_HEADER, &header);
        assert!(restore(&file).unwrap() == wav);
    }

    #[test]
    fn restores_the_byte_after_an_odd_number_of_bytes() {
        let params = EncodeParams {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 24,
        };
        let mut file = wavicle::encode_int(params, &[1, 2, 3]).unwrap();
        let header = make_header(&FORMAT, 9);
        add_part(&mut file, meta::RIFF_TRAILER, b"smpl\x04\0\0\0loop");
        add_part(&mut file, meta::RIFF_HEADER, &header);
        assert!(
            restore(&file)
                .unwrap()
                .ends_with(b"\x03\0\0\0smpl\x04\0\0\0loop")
        );
    }

    #[test]
    fn makes_a_header_if_there_is_none() {
        let samples = make_samples();
        assert!(restore(&encode(&samples)).unwrap() == make_wav(&samples, b""));
    }

    #[test]
    fn refuses_damaged_files() {
        let mut file = encode(&make_samples());
        assert!(restore(&file[..file.len() / 2]).is_err());
        assert!(restore(b"").is_err());

        // Cut off between two blocks
        let long: Vec<i32> = (0..400_000).map(|i| i % 1000).collect();
        let long = encode(&long);
        let first = BlockHeader::parse(&long).unwrap().block_len();
        assert!(first < long.len() && restore(&long).is_ok());
        assert!(restore(&long[..first]).is_err());

        let middle = file.len() / 2;
        file[middle] ^= 0xff;
        assert!(restore(&file).is_err());
    }
}
