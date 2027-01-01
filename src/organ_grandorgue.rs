use anyhow::{Result, anyhow};
use flate2::read::GzDecoder;
use ini::inistr;
use rust_i18n::t;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, canonicalize};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::time::SystemTime;

use crate::organ::{
    ConversionTask, CoupleThrough, Coupler, CouplerKind, Enclosure, Manual, Organ, Pipe, PipeId, Rank,
    ReleaseSample, Stop, Switch, SwitchFunction, SwitchLogic, Tremulant, WindchestGroup,
    parse_length,
};
use crate::organ_cache::{self, NewFile};
use crate::organ_knobs::Knob;
use crate::wav_converter;

trait NonEmpty: Sized {
    fn non_empty_or(self, default: Option<Self>) -> Option<Self>;
}

impl NonEmpty for String {
    fn non_empty_or(self, default: Option<Self>) -> Option<Self> {
        if self.is_empty() { default } else { Some(self) }
    }
}

/// Infers a division prefix from a stop name. GrandOrgue organs don't
/// carry division metadata, but sample-set authors commonly prefix stop
/// names with an abbreviation like "HW Principal 8'" or "P Subbaß 16'".
/// Returns an empty string when no recognised prefix is found.
fn infer_division_from_name(name: &str) -> String {
    // Keep in sync with the labels in assets/web/app.js::DIVISION_LABELS
    // and organ_hauptwerk.rs::get_division_prefix. Longest-first so
    // "Pos" isn't shadowed by "P", "PT" not by "P", "GO" before "G".
    const PREFIXES: &[&str] = &[
        "HW", "SW", "Pos", "BW", "OW", "So", "SL", "PT", "GO", "Gt", "Ch", "Ped", "P",
    ];
    let trimmed = name.trim_start();
    for p in PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(p) {
            // Require a separator after the prefix so "Subbaß" doesn't
            // match "S" etc. This also excludes stops like "Principal"
            // from being bucketed under the "P" pedal prefix.
            if rest.starts_with(|c: char| c.is_whitespace() || c == '.' || c == ':') {
                return (*p).to_string();
            }
        }
    }
    String::new()
}

/// Helper to get a clean organ name from a file path
fn get_organ_name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

/// Helper to resolve definition content from bytes.
/// It attempts to detect if the content is GZIP or ZIP.
/// If valid compression is found, it decompresses and recurses.
/// If not, it checks for binary garbage before decoding as text.
fn resolve_definition_content(data: Vec<u8>) -> Result<String> {
    // GZIP Detection (Magic: 1F 8B)
    // Many legacy .organ files inside .orgue archives are actually Gzipped text files.
    if data.len() > 2 && data[0] == 0x1F && data[1] == 0x8B {
        log::info!("Detected GZIP compressed definition (Magic: 1F 8B). Decompressing...");
        let mut decoder = GzDecoder::new(&data[..]);
        let mut decompressed = Vec::new();
        // Decode to bytes first
        decoder.read_to_end(&mut decompressed)?;

        // RECURSION: The result might be a ZIP, or just plain text.
        // We recurse to let the standard logic decide.
        return resolve_definition_content(decompressed);
    }

    // ZIP Detection
    // We scan the first 2KB for the Local File Header signature (PK\x03\x04)
    let scan_limit = std::cmp::min(data.len(), 2048);
    let zip_signature = [0x50, 0x4B, 0x03, 0x04];

    let zip_offset = data[0..scan_limit]
        .windows(zip_signature.len())
        .position(|window| window == zip_signature);

    if let Some(offset) = zip_offset {
        log::info!(
            "Detected compressed organ definition (Zip) at offset {}. Unzipping...",
            offset
        );

        let mut cursor = Cursor::new(&data);
        cursor.set_position(offset as u64);

        // Try to open as Zip Archive
        match zip::ZipArchive::new(cursor) {
            Ok(mut archive) => {
                let mut candidate_index = None;
                let mut best_score = -1;
                let mut max_size = 0;

                // Priority Logic to find the actual definition file inside
                for i in 0..archive.len() {
                    let file = match archive.by_index(i) {
                        Ok(f) => f,
                        Err(_) => continue,
                    };

                    if file.is_dir() {
                        continue;
                    }

                    let Ok(name) = file.name() else {
                        continue;
                    };
                    let name_lower = name.replace('\\', "/").to_lowercase();

                    if name_lower.contains("__macosx")
                        || name_lower.starts_with('.')
                        || name_lower.contains("/.")
                    {
                        continue;
                    }

                    let path = Path::new(name.as_ref());
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();

                    let score = if ext == "organ" {
                        3 // Explicit match
                    } else if ext.is_empty() {
                        2 // Legacy files often have no extension
                    } else if ext == "txt" || ext == "ini" {
                        1 // Text fallback
                    } else if matches!(
                        ext.as_str(),
                        "bmp"
                            | "png"
                            | "jpg"
                            | "jpeg"
                            | "gif"
                            | "wav"
                            | "mp3"
                            | "flac"
                            | "cache"
                            | "exe"
                            | "dll"
                            | "rar"
                            | "zip"
                            | "7z"
                    ) {
                        -1 // Explicitly ignore media/binary
                    } else {
                        0
                    };

                    if score == -1 {
                        continue;
                    }

                    if score > best_score {
                        best_score = score;
                        candidate_index = Some(i);
                        max_size = file.size();
                    } else if score == best_score {
                        if file.size() > max_size {
                            max_size = file.size();
                            candidate_index = Some(i);
                        }
                    }
                }

                if let Some(idx) = candidate_index {
                    let mut file = archive.by_index(idx)?;
                    log::info!(
                        "Extracted inner definition file: {} (Size: {})",
                        String::from_utf8_lossy(file.name_raw()),
                        file.size()
                    );

                    let mut inner_buffer = Vec::new();
                    file.read_to_end(&mut inner_buffer)?;

                    // The extracted file might itself be a Gzip or Zip.
                    return resolve_definition_content(inner_buffer);
                } else {
                    log::warn!(
                        "Zip archive opened, but no valid definition file candidate found inside."
                    );
                }
            }
            Err(e) => {
                log::warn!(
                    "Found Zip signature but failed to read archive structure: {}",
                    e
                );
                // Fallthrough to text/binary check
            }
        }
    }

    // Binary Safety Check
    // If we failed to decompress, check if the data is binary before passing to INI parser.
    // Null bytes are a strong indicator of binary data (GrandOrgue ODFs are text).
    let check_len = std::cmp::min(data.len(), 8192);
    if data[0..check_len].contains(&0) {
        let snippet = &data[0..std::cmp::min(data.len(), 16)];
        return Err(anyhow!(
            "Definition file content appears to be binary/compressed (Start bytes: {:02X?}) but could not be unzipped. \
            It may be a format not supported by the internal decompressor (e.g. Rar, 7z) or encrypted.",
            snippet
        ));
    }

    // 4. Decode as Text
    Ok(Organ::bytes_to_string_tolerant(data))
}

/// Standard Folder Loader: Reads the file (or unzips it if it's a compressed .organ)
/// and points base_path to the folder.
pub fn load_grandorgue_dir(
    path: &Path,
    convert_to_16_bit: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
) -> Result<Organ> {
    let logical_path = Organ::normalize_path_preserve_symlinks(path)?;

    // Determine the root directory relative to the definition file
    let organ_base_path = if let Ok(physical_file) = canonicalize(path) {
        physical_file.parent().unwrap().to_path_buf()
    } else {
        logical_path.parent().unwrap().to_path_buf()
    };

    log::info!(
        "Loading GrandOrgue organ from directory: {:?}",
        logical_path
    );

    // Read raw bytes instead of string to handle potential compression
    let file_bytes = fs::read(&logical_path)?;
    let file_content = resolve_definition_content(file_bytes)?;

    let organ_name = get_organ_name(&logical_path);
    let cache_path = organ_cache::prepare_sample_folder(path)?;

    // For standard files, the provisioner is a no-op (files exist)
    let file_provisioner = |_tasks: &HashSet<ConversionTask>| -> Result<()> { Ok(()) };

    load_grandorgue_common(
        &organ_name,
        &file_content,
        organ_base_path,
        cache_path,
        convert_to_16_bit,
        original_tuning,
        target_sample_rate,
        progress_tx,
        file_provisioner,
    )
}

/// Whether a path from an organ definition can't lead out of the folder it is joined to.
/// An archive could otherwise write files anywhere.
fn stays_inside(relative_path: &Path) -> bool {
    relative_path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Zip Loader: Extracts definition, finds samples, extracts samples, then loads.
pub fn load_grandorgue_zip(
    zip_path: &Path,
    convert_to_16_bit: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
) -> Result<Organ> {
    let opened = SystemTime::now();
    let zip_file = fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(zip_file)?;

    let organ_name = get_organ_name(zip_path);

    // Find definition file
    let definition_filename = {
        let mut found = None;
        for i in 0..archive.len() {
            let file = archive.by_index(i)?;
            if let Ok(name) = file.name()
                && name.to_lowercase().ends_with(".organ")
            {
                found = Some(name.to_string());
                break;
            }
        }
        found.ok_or_else(|| anyhow!("No .organ definition file found inside {:?}", zip_path))?
    };

    println!(
        "Loading GrandOrgue organ from Archive: {:?} (Def: {})",
        zip_path, definition_filename
    );

    // Read definition content
    let definition_content = {
        let mut file = archive.by_name(&definition_filename)?;
        let mut buffer = Vec::new();
        file.read_to_end(&mut buffer)?;

        // Use helper to resolve content (handles if the inner .organ file is itself a zip)
        resolve_definition_content(buffer)?
    };

    // Create extraction root
    let cache_path = organ_cache::prepare_sample_folder(zip_path)?;
    let extracted_source_path = cache_path.join("extracted_source");
    fs::create_dir_all(&extracted_source_path)?;

    // Prepare Closure
    // We clone the path so the closure owns its own copy, allowing the original to be moved later.
    let source_path_for_closure = extracted_source_path.clone();
    let archive_path = zip_path.to_path_buf();
    let archive_mutex = Mutex::new(archive);

    let zip_provisioner = move |tasks: &HashSet<ConversionTask>| -> Result<()> {
        let mut archive = archive_mutex
            .lock()
            .map_err(|_| anyhow!("Failed to lock zip archive"))?;
        let total = tasks.len();

        if let Some(tx) = progress_tx {
            let _ = tx.send((0.0, t!("gui.progress_extract_samples").to_string()));
        }

        for (i, task) in tasks.iter().enumerate() {
            let entry_name = task.relative_path.to_string_lossy().replace('\\', "/");
            if !stays_inside(&task.relative_path) {
                log::warn!("Sample outside of the archive ignored: {}", entry_name);
                continue;
            }
            let dest_path = source_path_for_closure.join(&task.relative_path);

            // Skip if already extracted
            if organ_cache::is_up_to_date(&dest_path, &archive_path) {
                continue;
            }

            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent)?;
            }

            // Try Strict Lookup
            let mut extracted = false;
            // Create a scope so 'file' is dropped immediately after use
            if let Ok(mut file) = archive.by_name(&entry_name) {
                let mut out = NewFile::create(&dest_path, opened)?;
                std::io::copy(&mut file, &mut out)?;
                out.finish()?;
                extracted = true;
            }

            // Fuzzy Lookup (only if strict failed)
            // The strict borrow is now gone, so we can iterate safely.
            if !extracted {
                let len = archive.len();
                for idx in 0..len {
                    // Open file once
                    let mut file = archive.by_index(idx)?;
                    if file
                        .name()
                        .is_ok_and(|name| name.eq_ignore_ascii_case(&entry_name))
                    {
                        let mut out = NewFile::create(&dest_path, opened)?;
                        // We use the same file handle we just checked
                        std::io::copy(&mut file, &mut out)?;
                        out.finish()?;
                        extracted = true;
                        break;
                    }
                }
            }

            if !extracted {
                log::warn!("Sample not found in zip: {}", entry_name);
            }

            if let Some(tx) = progress_tx {
                if i % 20 == 0 {
                    let _ = tx.send((
                        i as f32 / total as f32,
                        t!("gui.progress_extract_samples").to_string(),
                    ));
                }
            }
        }
        Ok(())
    };

    // Call common loader
    load_grandorgue_common(
        &organ_name,
        &definition_content,
        extracted_source_path,
        cache_path,
        convert_to_16_bit,
        original_tuning,
        target_sample_rate,
        progress_tx,
        zip_provisioner,
    )
}

/// The internal logic that parses INI, calls the provisioner, and builds the struct.
#[allow(clippy::too_many_arguments)]
fn load_grandorgue_common<F>(
    organ_name: &str,
    file_content: &str,
    base_path: PathBuf, // Extracted source folder OR original folder
    cache_path: PathBuf,
    convert_to_16_bit: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    provision_samples_fn: F,
) -> Result<Organ>
where
    F: Fn(&HashSet<ConversionTask>) -> Result<()>,
{
    if let Some(tx) = progress_tx {
        let _ = tx.send((0.0, t!("gui.progress_parse_ini").to_string()));
    }

    // Sanitize # comments
    let safe_content = file_content.replace('#', "__HASH__");
    let conf = inistr!(&safe_content);

    let mut organ = Organ {
        base_path: base_path.clone(),
        cache_path: cache_path.clone(),
        name: organ_name.to_string(),
        sample_cache: None,
        metadata_cache: None,
        ..Default::default()
    };

    // --- PHASE 1: Collect all required tasks ---
    let mut conversion_tasks: HashSet<ConversionTask> = HashSet::new();

    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();
        let is_rank_def = section_lower.starts_with("rank");
        let is_stop_def = section_lower.starts_with("stop");

        let has_pipes = if is_stop_def {
            props
                .get("Pipe001")
                .or_else(|| props.get("pipe001"))
                .is_some()
        } else {
            false
        };

        if !is_rank_def && !has_pipes {
            continue;
        }

        let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
            props
                .get(key_upper)
                .or_else(|| props.get(key_lower))
                .and_then(|opt| opt.as_deref())
                .map(|s| s.to_string())
                .unwrap_or_else(|| default.to_string())
                .trim()
                .replace("__HASH__", "#")
                .to_string()
        };

        let pipe_count: usize = get_prop("NumberOfLogicalPipes", "numberoflogicalpipes", "0")
            .parse()
            .unwrap_or(0);

        for i in 1..=pipe_count {
            let pipe_key_prefix_upper = format!("Pipe{:03}", i);
            let pipe_key_prefix_lower = format!("pipe{:03}", i);

            if let Some(attack_path_str) =
                get_prop(&pipe_key_prefix_upper, &pipe_key_prefix_lower, "").non_empty_or(None)
            {
                if attack_path_str.starts_with("REF:") {
                    continue;
                }

                let mut pitch_tuning_cents: f32 = get_prop(
                    &format!("{}PitchTuning", pipe_key_prefix_upper),
                    &format!("{}pitchtuning", pipe_key_prefix_lower),
                    "0.0",
                )
                .parse()
                .unwrap_or(0.0);

                if !attack_path_str.contains("BlankLoop") {
                    let attack_path_str = attack_path_str.replace('\\', "/");
                    if original_tuning && pitch_tuning_cents.abs() <= 20.0 {
                        pitch_tuning_cents = 0.0;
                    }

                    conversion_tasks.insert(ConversionTask {
                        relative_path: PathBuf::from(&attack_path_str),
                        tuning_cents_int: (pitch_tuning_cents * 100.0) as i32,
                        to_16bit: convert_to_16_bit,
                    });
                }

                let release_count: usize = get_prop(
                    &format!("{}ReleaseCount", pipe_key_prefix_upper),
                    &format!("{}releasecount", pipe_key_prefix_lower),
                    "0",
                )
                .parse()
                .unwrap_or(0);
                for r_idx in 1..=release_count {
                    let rel_key_upper = format!("{}Release{:03}", pipe_key_prefix_upper, r_idx);
                    let rel_key_lower = format!("{}release{:03}", pipe_key_prefix_lower, r_idx);
                    if let Some(rel_path_str) =
                        get_prop(&rel_key_upper, &rel_key_lower, "").non_empty_or(None)
                    {
                        if rel_path_str.starts_with("REF:") {
                            continue;
                        }

                        conversion_tasks.insert(ConversionTask {
                            relative_path: PathBuf::from(rel_path_str.replace('\\', "/")),
                            tuning_cents_int: (pitch_tuning_cents * 100.0) as i32,
                            to_16bit: convert_to_16_bit,
                        });
                    }
                }
            }
        }
    }

    // Provision Samples (Extract from Zip if needed)
    // If loading from disk, this does nothing. If Zip, this extracts only the files found above.
    provision_samples_fn(&conversion_tasks)?;

    // At this point, files exist physically at `base_path` (either original dir or cache/extracted_source)
    Organ::process_tasks_parallel(
        &organ.base_path,
        &organ.cache_path,
        conversion_tasks,
        target_sample_rate,
        progress_tx,
    )?;

    // Assembly
    if let Some(tx) = progress_tx {
        let _ = tx.send((1.0, t!("gui.progress_assemble_organ").to_string()));
    }

    let mut stops_map: HashMap<String, Stop> = HashMap::new();
    let mut ranks_map: HashMap<String, Rank> = HashMap::new();
    let mut windchest_groups_map: HashMap<String, WindchestGroup> = HashMap::new();
    let mut tremulants_map: HashMap<String, Tremulant> = HashMap::new();

    // Build Tremulants
    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();
        if section_lower.starts_with("tremulant") {
            let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
                props
                    .get(key_upper)
                    .or_else(|| props.get(key_lower))
                    .and_then(|opt| opt.as_deref())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| default.to_string())
                    .trim()
                    .replace("__HASH__", "#")
                    .to_string()
            };

            let id_str = section_name
                .trim_start_matches("tremulant")
                .trim_start_matches("Tremulant")
                .to_string();
            let name = get_prop("Name", "name", "");
            let period: f32 = get_prop("Period", "period", "250").parse().unwrap_or(250.0);
            let start_rate: f32 = get_prop("StartRate", "startrate", "0")
                .parse()
                .unwrap_or(0.0);
            let stop_rate: f32 = get_prop("StopRate", "stoprate", "0").parse().unwrap_or(0.0);
            let amp_mod_depth: f32 = get_prop("AmpModDepth", "ampmoddepth", "0")
                .parse()
                .unwrap_or(0.0);

            let switch_count: usize = get_prop("SwitchCount", "switchcount", "0")
                .parse()
                .unwrap_or(0);
            let mut switch_ids = Vec::new();
            for i in 1..=switch_count {
                if let Some(sw_id) =
                    get_prop(&format!("Switch{:03}", i), &format!("switch{:03}", i), "")
                        .non_empty_or(None)
                {
                    switch_ids.push(sw_id);
                }
            }
            log::info!(
                "Loaded Tremulant '{}' (ID: {}) with {} switches.",
                name,
                id_str,
                switch_ids.len()
            );

            tremulants_map.insert(
                id_str.clone(),
                Tremulant {
                    id_str,
                    name,
                    period,
                    start_rate,
                    stop_rate,
                    amp_mod_depth,
                    switch_ids,
                    recorded_rank_ids: HashSet::new(),
                },
            );
        }
    }

    // Build Windchest Groups
    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();
        if section_lower.starts_with("windchestgroup") {
            let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
                props
                    .get(key_upper)
                    .or_else(|| props.get(key_lower))
                    .and_then(|opt| opt.as_deref())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| default.to_string())
                    .trim()
                    .replace("__HASH__", "#")
                    .to_string()
            };

            let id_str = section_name
                .trim_start_matches("windchestgroup")
                .trim_start_matches("WindchestGroup")
                .to_string();
            let name = get_prop("Name", "name", "");

            let tremulant_count: usize = get_prop("NumberOfTremulants", "numberoftremulants", "0")
                .parse()
                .unwrap_or(0);
            let mut tremulant_ids = Vec::new();
            for i in 1..=tremulant_count {
                if let Some(trem_id) = get_prop(
                    &format!("Tremulant{:03}", i),
                    &format!("tremulant{:03}", i),
                    "",
                )
                .non_empty_or(None)
                {
                    tremulant_ids.push(trem_id);
                }
            }

            log::info!(
                "Loaded Windchest Group '{}' (ID: {}) with {} tremulants.",
                name,
                id_str,
                tremulant_ids.len()
            );

            windchest_groups_map.insert(
                id_str.clone(),
                WindchestGroup {
                    id_str,
                    name,
                    tremulant_ids,
                    ..Default::default()
                },
            );
        }
    }

    // Build Ranks
    let console = PipeConsole::new(&conf);
    let mut references: Vec<(String, u8, String)> = Vec::new();
    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();

        let is_explicit_rank = section_lower.starts_with("rank");
        let is_stop_as_rank = section_lower.starts_with("stop")
            && (props.get("Pipe001").is_some() || props.get("pipe001").is_some());

        if !is_explicit_rank && !is_stop_as_rank {
            continue;
        }

        let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
            props
                .get(key_upper)
                .or_else(|| props.get(key_lower))
                .and_then(|opt| opt.as_deref())
                .map(|s| s.to_string())
                .unwrap_or_else(|| default.to_string())
                .trim()
                .replace("__HASH__", "#")
                .to_string()
        };

        let is_percussive = get_prop("Percussive", "percussive", "N").eq_ignore_ascii_case("Y");

        let number = section_lower
            .trim_start_matches("rank")
            .trim_start_matches("stop");
        let id_str = if is_explicit_rank {
            number.to_string()
        } else {
            to_own_rank_id(number)
        };

        let name = get_prop("Name", "name", "");
        let first_midi_note = read_number(
            props,
            "FirstMidiNoteNumber",
            match is_explicit_rank {
                true => 36,
                false => console.find_first_note(number, props),
            },
        );

        let pipe_count: usize = get_prop("NumberOfLogicalPipes", "numberoflogicalpipes", "0")
            .parse()
            .unwrap_or(0);
        let gain_db: f32 = get_prop("AmplitudeLevel", "amplitudelevel", "100.0")
            .parse::<f32>()
            .unwrap_or(100.0);
        let gain_db = if gain_db > 0.0 {
            20.0 * (gain_db / 100.0).log10()
        } else {
            -96.0
        };

        let windchest_group_id =
            get_prop("WindchestGroup", "windchestgroup", "").non_empty_or(None);

        let harmonic_number = get_prop("HarmonicNumber", "harmonicnumber", "");
        let length = parse_length(&get_prop(
            "Pipe001HarmonicNumber",
            "pipe001harmonicnumber",
            &harmonic_number,
        ));

        let tracker_delay_ms: u32 = 0;
        let mut pipes = HashMap::new();

        for i in 1..=pipe_count {
            let pipe_key_prefix_upper = format!("Pipe{:03}", i);
            let pipe_key_prefix_lower = format!("pipe{:03}", i);
            let Ok(midi_note) = u8::try_from(usize::from(first_midi_note) + i - 1) else {
                break;
            };

            if let Some(attack_path_str) =
                get_prop(&pipe_key_prefix_upper, &pipe_key_prefix_lower, "").non_empty_or(None)
            {
                if let Some(reference) = attack_path_str.strip_prefix("REF:") {
                    references.push((id_str.clone(), midi_note, reference.to_string()));
                    continue;
                }

                let attack_path_str = attack_path_str.replace('\\', "/");
                let attack_sample_path_relative = PathBuf::from(&attack_path_str);
                let mut pitch_tuning_cents: f32 = get_prop(
                    &format!("{}PitchTuning", pipe_key_prefix_upper),
                    &format!("{}pitchtuning", pipe_key_prefix_lower),
                    "0.0",
                )
                .parse()
                .unwrap_or(0.0);
                if original_tuning && pitch_tuning_cents.abs() <= 20.0 {
                    pitch_tuning_cents = 0.0;
                }

                let final_attack_path = match wav_converter::process_sample_file(
                    &attack_sample_path_relative,
                    &organ.base_path,
                    &organ.cache_path,
                    pitch_tuning_cents,
                    convert_to_16_bit,
                    target_sample_rate,
                ) {
                    Ok(path) => path,
                    Err(e) => {
                        log::warn!(
                            "GrandOrgue: Skipping Pipe {:?} due to sample error: {}",
                            attack_sample_path_relative,
                            e
                        );
                        continue;
                    }
                };

                let release_count: usize = get_prop(
                    &format!("{}ReleaseCount", pipe_key_prefix_upper),
                    &format!("{}releasecount", pipe_key_prefix_lower),
                    "0",
                )
                .parse()
                .unwrap_or(0);
                let mut releases = Vec::new();
                for r_idx in 1..=release_count {
                    let rel_key_upper = format!("{}Release{:03}", pipe_key_prefix_upper, r_idx);
                    let rel_key_lower = format!("{}release{:03}", pipe_key_prefix_lower, r_idx);

                    if let Some(rel_path_str) =
                        get_prop(&rel_key_upper, &rel_key_lower, "").non_empty_or(None)
                    {
                        if rel_path_str.starts_with("REF:") {
                            continue;
                        }

                        let rel_path_clean = rel_path_str.replace('\\', "/");
                        let rel_path_buf = PathBuf::from(&rel_path_clean);

                        let is_self_reference = rel_path_clean == attack_path_str;

                        if is_self_reference {
                            if let Ok(Some(extracted_path)) =
                                wav_converter::try_extract_release_sample(
                                    &rel_path_buf,
                                    &organ.base_path,
                                    &organ.cache_path,
                                    pitch_tuning_cents,
                                    convert_to_16_bit,
                                    target_sample_rate,
                                )
                            {
                                let max_time: i64 = get_prop(
                                    &format!("{}MaxKeyPressTime", rel_key_upper),
                                    &format!("{}maxkeypresstime", rel_key_lower),
                                    "-1",
                                )
                                .parse()
                                .unwrap_or(-1);
                                releases.push(ReleaseSample {
                                    path: extracted_path,
                                    max_key_press_time_ms: max_time,
                                    preloaded_bytes: None,
                                });
                            }
                        } else {
                            match wav_converter::process_sample_file(
                                &rel_path_buf,
                                &organ.base_path,
                                &organ.cache_path,
                                pitch_tuning_cents,
                                convert_to_16_bit,
                                target_sample_rate,
                            ) {
                                Ok(final_rel_path) => {
                                    let max_time: i64 = get_prop(
                                        &format!("{}MaxKeyPressTime", rel_key_upper),
                                        &format!("{}maxkeypresstime", rel_key_lower),
                                        "-1",
                                    )
                                    .parse()
                                    .unwrap_or(-1);
                                    releases.push(ReleaseSample {
                                        path: final_rel_path,
                                        max_key_press_time_ms: max_time,
                                        preloaded_bytes: None,
                                    });
                                }
                                Err(e) => {
                                    log::warn!(
                                        "GrandOrgue: Skipping release sample {:?} due to error: {}",
                                        rel_path_buf,
                                        e
                                    );
                                }
                            }
                        }
                    }
                }

                releases.sort_by_key(|r| {
                    if r.max_key_press_time_ms == -1 {
                        i64::MAX
                    } else {
                        r.max_key_press_time_ms
                    }
                });

                if releases.is_empty() {
                    log::info!(
                        "GrandOrgue: No release samples defined for Pipe {:?}. Checking for embedded releases...",
                        attack_sample_path_relative
                    );
                    if let Ok(Some(extracted_path)) = wav_converter::try_extract_release_sample(
                        &attack_sample_path_relative,
                        &organ.base_path,
                        &organ.cache_path,
                        pitch_tuning_cents,
                        convert_to_16_bit,
                        target_sample_rate,
                    ) {
                        log::info!(
                            "Found embedded release sample for Pipe MIDI Note {}",
                            midi_note
                        );
                        releases.push(ReleaseSample {
                            path: extracted_path,
                            max_key_press_time_ms: -1,
                            preloaded_bytes: None,
                        });
                    }
                }

                pipes.insert(
                    midi_note,
                    Pipe {
                        id: PipeId::new(),
                        attack_sample_path: final_attack_path,
                        gain_db: 0.0,
                        pitch_tuning_cents: 0.0,
                        releases,
                        preloaded_bytes: None,
                        with_tremulant: None,
                    },
                );
            }
        }
        let division_id = String::new();
        ranks_map.insert(
            id_str.clone(),
            Rank {
                name,
                id_str,
                division_id,
                first_midi_note,
                pipe_count,
                gain_db,
                tracker_delay_ms,
                windchest_group_id,
                enclosures: Default::default(),
                microphone: None,
                pipes,
                is_percussive,
                length,
                probes: Default::default(),
            },
        );
    }

    log::info!("Scanning for Key Action noise pairs to merge...");

    let mut noise_pairs: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();

    for rank in ranks_map.values() {
        if rank.name.contains("Key action") {
            let name_lower = rank.name.to_lowercase();
            let base_name = if name_lower.ends_with(" attack") {
                rank.name[..rank.name.len() - 7].trim().to_string()
            } else if name_lower.ends_with(" release") {
                rank.name[..rank.name.len() - 8].trim().to_string()
            } else {
                rank.name.clone()
            };

            let entry = noise_pairs.entry(base_name).or_insert((None, None));
            if name_lower.contains("attack") {
                entry.0 = Some(rank.id_str.clone());
            } else if name_lower.contains("release") {
                entry.1 = Some(rank.id_str.clone());
            }
        }
    }

    let mut ranks_to_remove = Vec::new();

    for (base_name, (attack_id_opt, release_id_opt)) in noise_pairs {
        if let (Some(attack_id), Some(release_id)) = (attack_id_opt, release_id_opt) {
            log::info!(
                "Merging Noise Ranks: '{}' <- '{}' (Base: {})",
                attack_id,
                release_id,
                base_name
            );

            if let Some(mut release_rank) = ranks_map.remove(&release_id) {
                if let Some(attack_rank) = ranks_map.get_mut(&attack_id) {
                    attack_rank.name = base_name;

                    for (note, release_pipe) in release_rank.pipes.drain() {
                        if let Some(attack_pipe) = attack_rank.pipes.get_mut(&note) {
                            attack_pipe.releases.extend(release_pipe.releases);

                            attack_pipe.releases.sort_by_key(|r| {
                                if r.max_key_press_time_ms == -1 {
                                    i64::MAX
                                } else {
                                    r.max_key_press_time_ms
                                }
                            });
                        }
                    }
                }
                ranks_to_remove.push(release_id);
            }
        }
    }

    let lent_ranks = console.resolve_references(references, &mut ranks_map);

    // Build Stops
    for (section_name, props) in conf.iter() {
        let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
            props
                .get(key_upper)
                .or_else(|| props.get(key_lower))
                .and_then(|opt| opt.as_deref())
                .map(|s| s.to_string())
                .unwrap_or_else(|| default.to_string())
                .trim()
                .replace("__HASH__", "#")
                .to_string()
        };

        if section_name.to_lowercase().starts_with("stop") {
            let id_str = section_name
                .trim_start_matches("stop")
                .trim_start_matches("Stop")
                .to_string();
            let mut name = get_prop("Name", "name", "");

            if name.is_empty() || name.to_lowercase().contains("noise") {
                continue;
            }

            let mut rank_ids = Vec::new();
            for part in console.list_rank_parts(&id_str, props) {
                // The release noises were merged into another rank
                let Some(own_rank) = ranks_map.get(&part.rank_id) else {
                    continue;
                };
                let (first_note, pipe_count) = (own_rank.first_midi_note, own_rank.pipe_count);
                let lent = lent_ranks.get(&part.rank_id).into_iter().flatten();
                for id in std::iter::once(&part.rank_id).chain(lent) {
                    let rank = &ranks_map[id];
                    let note_of_key = part.map_keys(first_note, pipe_count, rank);
                    if rank.is_whole(&note_of_key) {
                        rank_ids.push(id.clone());
                        continue;
                    }
                    let borrowed_id = format!("{} for stop {}, {}", id, id_str, rank_ids.len() + 1);
                    let borrowed = rank.borrow_pipes(borrowed_id.clone(), &note_of_key);
                    ranks_map.insert(borrowed_id.clone(), borrowed);
                    rank_ids.push(borrowed_id);
                }
            }

            if rank_ids.len() == 1 {
                if let Some(rank) = ranks_map.get(&rank_ids[0]) {
                    if rank.is_percussive {
                        name = rank.name.clone();
                    }
                }
            }
            if !rank_ids.is_empty() {
                let division_id = infer_division_from_name(&name);
                let is_key_noise = name.to_lowercase().contains("key action");
                stops_map.insert(
                    id_str.clone(),
                    Stop {
                        name,
                        id_str,
                        rank_ids,
                        division_id,
                        is_key_noise,
                        ..Default::default()
                    },
                );
            }
        }
    }

    let mut stops: Vec<Stop> = stops_map.into_values().collect();
    stops.sort_by(|a, b| a.id_str.cmp(&b.id_str));
    organ.stops = stops;
    organ.ranks = ranks_map;
    organ.windchest_groups = windchest_groups_map;
    organ.tremulants = tremulants_map;
    load_console(&conf, &mut organ);
    organ.link_enclosures();

    Ok(organ)
}

type IniProps = HashMap<String, Option<String>>;

/// Reads a property, whose name may have been turned into lower case by the parser.
fn read_prop(props: &IniProps, key: &str) -> Option<String> {
    props
        .get(key)
        .or_else(|| props.get(&key.to_lowercase()))
        .and_then(|value| value.as_deref())
        .map(|value| value.trim().replace("__HASH__", "#"))
        .filter(|value| !value.is_empty())
}

fn read_number<T: std::str::FromStr>(props: &IniProps, key: &str, default: T) -> T {
    read_prop(props, key)
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn read_bool(props: &IniProps, key: &str, default: bool) -> bool {
    read_prop(props, key).map_or(default, |value| {
        value.eq_ignore_ascii_case("Y") || value.eq_ignore_ascii_case("true")
    })
}

/// Reads a reference to another section as an ID. The number may be written
/// without its leading zeros ("Stop011=99" means "[Stop099]").
fn read_id(props: &IniProps, key: &str) -> Option<String> {
    let number: usize = read_prop(props, key)?.parse().ok()?;
    Some(format!("{:03}", number))
}

/// Reads a numbered list of references, e.g. "Stop001=..." to "Stop011=...".
fn read_id_list(props: &IniProps, count_key: &str, prefix: &str) -> Vec<String> {
    (1..=read_number(props, count_key, 0usize))
        .filter_map(|i| read_id(props, &format!("{}{:03}", prefix, i)))
        .collect()
}

/// The ID of a rank that is defined inside of a stop. Its number could also be that of another rank.
fn to_own_rank_id(stop_number: &str) -> String {
    format!("Stop{}", stop_number)
}

/// The pipes of a rank that a stop plays, and the keys that play them.
struct RankPart {
    rank_id: String,
    /// Counted from 1
    first_pipe: usize,
    pipe_count: Option<usize>,
    first_key: i32,
    key_count: usize,
}

impl RankPart {
    /// The note of the pipe that each key plays, if the rank has it. The numbers of the pipes
    /// start at the first note, also in a rank with pipes that are lent to this one.
    fn map_keys(&self, first_note: u8, pipe_count: usize, rank: &Rank) -> BTreeMap<u8, u8> {
        let count = self.pipe_count.unwrap_or(pipe_count).min(self.key_count);
        let first_note = usize::from(first_note) + self.first_pipe.max(1) - 1;
        let notes = (0..count).filter_map(|i| {
            let key = u8::try_from(self.first_key + i as i32).ok()?;
            Some((key, u8::try_from(first_note + i).ok()?))
        });
        notes
            .filter(|(_, note)| rank.pipes.contains_key(note))
            .collect()
    }
}

/// What the manuals and stops say about the place of the pipes.
struct PipeConsole<'a> {
    stops: HashMap<String, &'a IniProps>,
    stops_of_manual: HashMap<usize, Vec<String>>,
    /// The note of logical key 1 on the manual of each stop
    first_note_of_stop: HashMap<String, i32>,
}

impl<'a> PipeConsole<'a> {
    fn new(conf: &'a HashMap<String, IniProps>) -> Self {
        let mut stops_of_manual = HashMap::new();
        let mut first_note_of_stop = HashMap::new();
        for (manual_id, props) in numbered_sections(conf, "manual") {
            let first_note: i32 = read_number(props, "FirstAccessibleKeyMIDINoteNumber", 36);
            let first_key: i32 = read_number(props, "FirstAccessibleKeyLogicalKeyNumber", 1);
            let stop_ids = read_id_list(props, "NumberOfStops", "Stop");
            for stop_id in &stop_ids {
                first_note_of_stop
                    .entry(stop_id.clone())
                    .or_insert(first_note - first_key + 1);
            }
            stops_of_manual.insert(manual_id.parse().unwrap_or(0), stop_ids);
        }
        Self {
            stops: numbered_sections(conf, "stop").into_iter().collect(),
            stops_of_manual,
            first_note_of_stop,
        }
    }

    /// The note of the first key that the stop has a pipe for.
    fn find_first_key(&self, stop_id: &str, props: &IniProps) -> i32 {
        let first_note = self.first_note_of_stop.get(stop_id).copied().unwrap_or(36);
        first_note + read_number(props, "FirstAccessiblePipeLogicalKeyNumber", 1) - 1
    }

    /// The note of the first pipe in a stop with a rank of its own, which may not say it.
    fn find_first_note(&self, stop_id: &str, props: &IniProps) -> u8 {
        let first_pipe = read_number(props, "FirstAccessiblePipeLogicalPipeNumber", 1);
        let note = self.find_first_key(stop_id, props) - first_pipe + 1;
        note.clamp(0, 127) as u8
    }

    fn list_rank_parts(&self, stop_id: &str, props: &IniProps) -> Vec<RankPart> {
        let first_key = self.find_first_key(stop_id, props);
        let key_count = read_number(props, "NumberOfAccessiblePipes", 192);
        let rank_count = read_number(props, "NumberOfRanks", 0usize);
        if rank_count == 0 {
            if !is_rank(props) {
                return Vec::new();
            }
            return vec![RankPart {
                rank_id: to_own_rank_id(stop_id),
                first_pipe: read_number(props, "FirstAccessiblePipeLogicalPipeNumber", 1),
                pipe_count: None,
                first_key,
                key_count,
            }];
        }
        let parts = (1..=rank_count).filter_map(|i| {
            let read = |name: &str| {
                read_prop(props, &format!("Rank{:03}{}", i, name))?
                    .parse()
                    .ok()
            };
            let skipped = read("FirstAccessibleKeyNumber").unwrap_or(1usize).max(1) - 1;
            Some(RankPart {
                rank_id: read_id(props, &format!("Rank{:03}", i))?,
                first_pipe: read("FirstPipeNumber").unwrap_or(1),
                pipe_count: read("PipeCount"),
                first_key: first_key + skipped as i32,
                key_count: key_count.saturating_sub(skipped),
            })
        });
        parts.collect()
    }

    /// Finds the pipe that is meant by e.g. "1:5:13": pipe 13 of the fifth stop of manual 1.
    /// Returns its rank and its number, counted from 1.
    fn find_reference(&self, reference: &str) -> Option<(String, usize)> {
        let mut numbers = reference.split(':').map(|n| n.trim().parse::<usize>().ok());
        let (manual, stop, pipe) = (numbers.next()??, numbers.next()??, numbers.next()??);
        let stop_id = self
            .stops_of_manual
            .get(&manual)?
            .get(stop.checked_sub(1)?)?;
        let parts = self.list_rank_parts(stop_id, self.stops.get(stop_id)?);
        Some((parts.into_iter().next()?.rank_id, pipe))
    }

    /// Finds the pipes that ranks take from others: the rank, the note and the reference. They
    /// keep their own volume and swell box, so they get ranks of their own. Returns their IDs for
    /// each rank that takes pipes.
    fn resolve_references(
        &self,
        references: Vec<(String, u8, String)>,
        ranks: &mut HashMap<String, Rank>,
    ) -> HashMap<String, Vec<String>> {
        let mut links: HashMap<(String, u8), (String, u8)> = HashMap::new();
        for (rank_id, note, reference) in references {
            let source = self.find_reference(&reference).and_then(|(id, number)| {
                let first_note = usize::from(ranks.get(&id)?.first_midi_note);
                let source_note = first_note + number.checked_sub(1)?;
                Some((id, u8::try_from(source_note).ok()?))
            });
            if let Some(source) = source {
                links.insert((rank_id, note), source);
            } else {
                log::warn!(
                    "GrandOrgue: Rank {} refers to missing pipe {}",
                    rank_id,
                    reference
                );
            }
        }

        let mut taken: BTreeMap<(&str, &str), BTreeMap<u8, u8>> = BTreeMap::new();
        for ((rank_id, note), source) in &links {
            // A reference can lead to another one, or in a circle
            let sources = std::iter::successors(Some(source), |source| links.get(*source));
            let has_pipe = |(id, note): &&(String, u8)| ranks[id].pipes.contains_key(note);
            if let Some((id, source_note)) = sources.take(links.len()).find(has_pipe) {
                let notes = taken.entry((rank_id, id)).or_default();
                notes.insert(*note, *source_note);
            }
        }
        let mut lent: HashMap<String, Vec<String>> = HashMap::new();
        for ((rank_id, source_id), notes) in taken {
            let id = format!("{} for {}", source_id, rank_id);
            let rank = ranks[source_id].borrow_pipes(id.clone(), &notes);
            ranks.insert(id.clone(), rank);
            lent.entry(rank_id.to_string()).or_default().push(id);
        }
        lent
    }
}

/// Whether a section has pipes of its own.
fn is_rank(props: &IniProps) -> bool {
    props.contains_key("Pipe001") || props.contains_key("pipe001")
}

/// Returns the sections called `<kind><number>` with their IDs, sorted by ID.
fn numbered_sections<'a>(
    conf: &'a HashMap<String, IniProps>,
    kind: &str,
) -> Vec<(String, &'a IniProps)> {
    let mut sections: Vec<_> = conf
        .iter()
        .filter_map(|(section_name, props)| {
            let section_lower = section_name.to_lowercase();
            let number = section_lower.strip_prefix(kind)?.parse::<usize>().ok()?;
            Some((format!("{:03}", number), props))
        })
        .collect();
    sections.sort_by(|a, b| a.0.cmp(&b.0));
    sections
}

fn read_switch_logic(props: &IniProps) -> SwitchLogic {
    let function = match read_prop(props, "Function")
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "and" => SwitchFunction::And,
        "or" => SwitchFunction::Or,
        "not" => SwitchFunction::Not,
        "nand" => SwitchFunction::Nand,
        "nor" => SwitchFunction::Nor,
        "xor" => SwitchFunction::Xor,
        _ => {
            return SwitchLogic::Input {
                default_on: read_bool(props, "DefaultToEngaged", false),
            };
        }
    };
    let switch_ids = if function == SwitchFunction::Not {
        // "Not" has exactly one switch and no count
        read_id(props, "Switch001").into_iter().collect()
    } else {
        read_id_list(props, "SwitchCount", "Switch")
    };
    SwitchLogic::Follows {
        function,
        switch_ids,
    }
}

/// Where the main window shows a stop or switch. `column_count` is that of the whole console,
/// with one half on each side of the player.
fn read_knob(props: &IniProps, column_count: i32) -> Option<Knob> {
    // Columns and rows are about as far apart as the knobs are wide
    const SPACING: i32 = 80;
    const MANUALS_WIDTH: i32 = 800;
    // Rows from here on are above the manuals and have their own columns
    const FIRST_EXTRA_ROW: i32 = 100;
    if !read_bool(props, "Displayed", false) {
        return None;
    }
    let read = |key| read_prop(props, key)?.trim().parse::<i32>().ok();
    if let (Some(x), Some(y)) = (read("PositionX"), read("PositionY")) {
        return Some(Knob { page: 0, x, y });
    }
    let (column, row) = (read("DispDrawstopCol")?, read("DispDrawstopRow")?);
    let is_extra = row >= FIRST_EXTRA_ROW;
    let is_right = !is_extra && column > column_count / 2;
    Some(Knob {
        page: is_extra.into(),
        x: column * SPACING + if is_right { MANUALS_WIDTH } else { 0 },
        y: row * SPACING,
    })
}

/// The knob of a stop, or else of the first switch it follows that has one.
fn find_knob(
    props: &IniProps,
    control: &SwitchLogic,
    switches: &HashMap<String, &IniProps>,
    column_count: i32,
) -> Option<Knob> {
    read_knob(props, column_count).or_else(|| match control {
        SwitchLogic::Follows { switch_ids, .. } => switch_ids
            .iter()
            .find_map(|id| read_knob(switches.get(id)?, column_count)),
        SwitchLogic::Input { .. } => None,
    })
}

/// Loads the parts of the console: manuals, couplers, switches and enclosures,
/// and links the stops and windchest groups to them.
fn load_console(conf: &HashMap<String, IniProps>, organ: &mut Organ) {
    let mut sections = conf.iter();
    let organ_section = sections.find(|(name, _)| name.eq_ignore_ascii_case("organ"));
    let has_pedals =
        organ_section.is_some_and(|(_, props)| read_bool(props, "HasPedals", false));
    let general_count = organ_section.map_or(0, |(_, p)| read_number(p, "NumberOfGenerals", 0u8));
    let column_count = organ_section.map_or(0, |(_, p)| read_number(p, "DispDrawstopCols", 0));
    organ.general_labels = (1..=general_count).map(|n| n.to_string()).collect();

    for (id_str, props) in numbered_sections(conf, "switch") {
        organ.switches.insert(
            id_str.clone(),
            Switch {
                name: read_prop(props, "Name").unwrap_or_default(),
                id_str,
                control: read_switch_logic(props),
            },
        );
    }

    for (id_str, props) in numbered_sections(conf, "enclosure") {
        organ.enclosures.push(Enclosure {
            name: read_prop(props, "Name").unwrap_or_default(),
            id_str,
            min_level_percent: read_number(props, "AmpMinimumLevel", 0u8).min(100),
            is_added: false,
        });
    }

    for (id_str, props) in numbered_sections(conf, "windchestgroup") {
        if let Some(group) = organ.windchest_groups.get_mut(&id_str) {
            group.enclosure_ids = read_id_list(props, "NumberOfEnclosures", "Enclosure");
        }
    }

    let coupler_sections: HashMap<String, &IniProps> =
        numbered_sections(conf, "coupler").into_iter().collect();
    let mut manual_of_stop: HashMap<String, String> = HashMap::new();

    for (manual_id, props) in numbered_sections(conf, "manual") {
        for stop_id in read_id_list(props, "NumberOfStops", "Stop") {
            manual_of_stop
                .entry(stop_id)
                .or_insert_with(|| manual_id.clone());
        }

        for coupler_id in read_id_list(props, "NumberOfCouplers", "Coupler") {
            let Some(coupler_props) = coupler_sections.get(&coupler_id) else {
                log::warn!(
                    "GrandOrgue: Manual {} refers to missing Coupler {}",
                    manual_id,
                    coupler_id
                );
                continue;
            };
            organ
                .couplers
                .push(read_coupler(coupler_id, &manual_id, coupler_props));
        }

        organ.manuals.push(Manual {
            name: read_prop(props, "Name").unwrap_or_default(),
            is_pedal: has_pedals && manual_id == "000",
            id_str: manual_id,
            first_midi_note: read_number(props, "FirstAccessibleKeyMIDINoteNumber", 36),
            key_count: read_number(props, "NumberOfAccessibleKeys", 0),
            divisional_count: read_number(props, "NumberOfDivisionals", 0),
            ..Default::default()
        });
    }

    let stop_sections: HashMap<String, &IniProps> =
        numbered_sections(conf, "stop").into_iter().collect();
    let switch_sections: HashMap<String, &IniProps> =
        numbered_sections(conf, "switch").into_iter().collect();
    for stop in &mut organ.stops {
        stop.manual_id = manual_of_stop.get(&stop.id_str).cloned();
        if let Some(props) = stop_sections.get(&stop.id_str) {
            stop.control = read_switch_logic(props);
            stop.knob = find_knob(props, &stop.control, &switch_sections, column_count);
        }
    }

    log::info!(
        "Loaded console: {} manuals, {} couplers, {} enclosures, {} switches.",
        organ.manuals.len(),
        organ.couplers.len(),
        organ.enclosures.len(),
        organ.switches.len()
    );
}

fn read_coupler(id_str: String, manual_id: &str, props: &IniProps) -> Coupler {
    let through = |direction: &str| {
        read_bool(
            props,
            &format!("CoupleToSubsequent{}Couplers", direction),
            false,
        )
    };
    Coupler {
        name: read_prop(props, "Name").unwrap_or_default(),
        id_str,
        manual_id: manual_id.to_string(),
        destination_manual_id: read_id(props, "DestinationManual")
            .unwrap_or_else(|| manual_id.to_string()),
        key_shift: read_number(props, "DestinationKeyshift", 0),
        unison_off: read_bool(props, "UnisonOff", false),
        kind: match read_prop(props, "CouplerType")
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "bass" => CouplerKind::Bass,
            "melody" => CouplerKind::Melody,
            _ => CouplerKind::Normal,
        },
        couples_through: CoupleThrough {
            unison_intermanual: through("UnisonIntermanual"),
            upward_intermanual: through("UpwardIntermanual"),
            downward_intermanual: through("DownwardIntermanual"),
            upward_intramanual: through("UpwardIntramanual"),
            downward_intramanual: through("DownwardIntramanual"),
        },
        first_midi_note: read_number(props, "FirstMIDINoteNumber", 0),
        key_count: read_number(props, "NumberOfKeys", 127),
        control: read_switch_logic(props),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(id: &str) -> Stop {
        Stop {
            id_str: id.to_string(),
            ..Default::default()
        }
    }

    fn follows(function: SwitchFunction, ids: &[&str]) -> SwitchLogic {
        SwitchLogic::Follows {
            function,
            switch_ids: ids.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn loads_manuals_couplers_and_enclosures() {
        let conf = inistr!(
            r#"
[Organ]
HasPedals=Y
NumberOfGenerals=3
[Manual000]
Name=Pedal
NumberOfAccessibleKeys=32
FirstAccessibleKeyMIDINoteNumber=36
NumberOfStops=2
Stop001=001
Stop002=99
NumberOfCouplers=1
Coupler001=001
[Manual001]
Name=Great
NumberOfAccessibleKeys=61
NumberOfDivisionals=6
NumberOfStops=1
Stop001=002
NumberOfCouplers=1
Coupler001=2
[Coupler001]
Name=Pedal to Great
DestinationManual=1
DestinationKeyshift=0
Function=And
SwitchCount=1
Switch001=003
[Coupler002]
Name=Sub octave
DestinationManual=1
DestinationKeyshift=-12
CouplerType=Bass
CoupleToSubsequentUnisonIntermanualCouplers=Y
[Stop001]
Function=And
SwitchCount=2
Switch001=2
Switch002=001
[Stop002]
DefaultToEngaged=Y
[Switch001]
Name=Blower
DefaultToEngaged=Y
[Switch002]
Name=Principal
[Switch003]
Function=Not
Switch001=001
[Panel001Switch001]
Name=Must not be loaded
[Enclosure001]
Name=Swell
AmpMinimumLevel=60
[WindchestGroup001]
NumberOfEnclosures=1
Enclosure001=001
"#
        );
        let mut organ = Organ {
            stops: vec![stop("001"), stop("002"), stop("099")],
            windchest_groups: HashMap::from([("001".to_string(), WindchestGroup::default())]),
            ..Default::default()
        };
        load_console(&conf, &mut organ);

        let manuals: Vec<_> = organ
            .manuals
            .iter()
            .map(|m| (m.name.as_str(), m.is_pedal, m.key_count))
            .collect();
        assert_eq!(organ.general_labels, ["1", "2", "3"]);
        assert_eq!(organ.manuals[0].divisional_count, 0);
        assert_eq!(organ.manuals[1].divisional_count, 6);
        assert_eq!(manuals, [("Pedal", true, 32), ("Great", false, 61)]);

        let coupler = &organ.couplers[0];
        assert_eq!(coupler.manual_id, "000");
        assert_eq!(coupler.destination_manual_id, "001");
        assert_eq!(coupler.control, follows(SwitchFunction::And, &["003"]));
        let coupler = &organ.couplers[1];
        assert_eq!(coupler.key_shift, -12);
        assert_eq!(coupler.kind, CouplerKind::Bass);
        assert!(coupler.couples_through.unison_intermanual);
        assert!(!coupler.couples_through.upward_intermanual);

        let stop_manuals: Vec<_> = organ.stops.iter().map(|s| s.manual_id.as_deref()).collect();
        assert_eq!(stop_manuals, [Some("000"), Some("001"), Some("000")]);
        assert_eq!(
            organ.stops[0].control,
            follows(SwitchFunction::And, &["002", "001"])
        );
        assert_eq!(
            organ.stops[1].control,
            SwitchLogic::Input { default_on: true }
        );

        assert_eq!(organ.switches.len(), 3);
        assert_eq!(
            organ.switches["003"].control,
            follows(SwitchFunction::Not, &["001"])
        );
        assert_eq!(organ.enclosures[0].min_level_percent, 60);
        assert_eq!(organ.windchest_groups["001"].enclosure_ids, ["001"]);

        // Windchest groups are sometimes given without the leading zeros
        for (id, group) in [("a", "1"), ("b", "002")] {
            let rank = Rank {
                windchest_group_id: Some(group.to_string()),
                ..Default::default()
            };
            organ.ranks.insert(id.to_string(), rank);
        }
        organ.link_enclosures();
        assert_eq!(*organ.ranks["a"].enclosures, [0]);
        assert!(organ.ranks["b"].enclosures.is_empty());

        // A tremulant belongs to a keyboard if it only changes stops of that one
        let group = organ.windchest_groups.get_mut("001").unwrap();
        group.tremulant_ids = vec!["005".to_string()];
        assert!(organ.find_tremulant_manual("005").is_none());
        organ.stops[1].rank_ids = vec!["a".to_string()];
        assert_eq!(organ.find_tremulant_manual("005").unwrap().name, "Great");
        assert!(organ.find_tremulant_manual("006").is_none());
        organ.stops[0].rank_ids = vec!["b".to_string(), "a".to_string()];
        assert!(organ.find_tremulant_manual("005").is_none());
        organ.stops[0].is_key_noise = true;
        assert_eq!(organ.find_tremulant_manual("005").unwrap().name, "Great");
    }

    #[test]
    fn reads_the_first_section_after_a_byte_order_mark() {
        let text = Organ::bytes_to_string_tolerant(b"\xef\xbb\xbf[Organ]\nHasPedals=Y".to_vec());
        let conf = inistr!(&text);
        assert_eq!(conf["organ"]["haspedals"].as_deref(), Some("Y"));
    }

    #[test]
    fn archives_only_write_into_their_folder() {
        for path in ["a.wav", "Pedal/Subbass 16/036-C.wav", "./a.wav"] {
            assert!(stays_inside(Path::new(path)), "{path}");
        }
        for path in ["../a.wav", "Pedal/../../a.wav", "/tmp/a.wav"] {
            assert!(!stays_inside(Path::new(path)), "{path}");
        }
    }
    #[test]
    fn finds_the_knob_of_a_stop() {
        let conf = inistr!(
            r#"
[Stop001]
Function=And
SwitchCount=2
Switch001=001
Switch002=002
[Stop002]
Displayed=Y
DispDrawstopCol=2
DispDrawstopRow=3
[Stop004]
Displayed=Y
DispDrawstopCol=3
DispDrawstopRow=1
[Stop005]
Displayed=Y
DispDrawstopCol=3
DispDrawstopRow=100
[Stop003]
Displayed=N
PositionX=5
PositionY=5
[Switch001]
Displayed=N
[Switch002]
Displayed=Y
PositionX=286
PositionY=59
"#
        );
        let switches: HashMap<_, _> = numbered_sections(&conf, "switch").into_iter().collect();
        let knobs: Vec<_> = numbered_sections(&conf, "stop")
            .into_iter()
            .map(|(_, props)| find_knob(props, &read_switch_logic(props), &switches, 4))
            .collect();
        let knob = |x, y| Some(Knob { page: 0, x, y });
        let above_manuals = Some(Knob {
            page: 1,
            x: 240,
            y: 8000,
        });
        assert_eq!(
            knobs,
            [
                knob(286, 59),
                knob(160, 240),
                None,
                knob(1040, 80),
                above_manuals
            ]
        );
    }

    #[test]
    fn a_stop_plays_its_pipes_with_the_right_keys() {
        let conf = inistr!(
            r#"
[Manual001]
FirstAccessibleKeyMIDINoteNumber=36
FirstAccessibleKeyLogicalKeyNumber=1
NumberOfStops=4
Stop001=001
Stop002=002
Stop003=003
Stop004=004
[Stop001]
Name=Aeoline
FirstAccessiblePipeLogicalKeyNumber=1
NumberOfAccessiblePipes=56
NumberOfRanks=1
Rank001=001
[Stop002]
Name=Vox coelestis with the lowest octave of the Aeoline
FirstAccessiblePipeLogicalKeyNumber=1
NumberOfAccessiblePipes=56
NumberOfRanks=2
Rank001=001
Rank001FirstPipeNumber=1
Rank001PipeCount=12
Rank001FirstAccessibleKeyNumber=1
Rank002=002
Rank002FirstPipeNumber=1
Rank002PipeCount=44
Rank002FirstAccessibleKeyNumber=13
[Stop003]
Name=Octave of the Aeoline, without the last pipes
FirstAccessiblePipeLogicalKeyNumber=1
NumberOfAccessiblePipes=40
NumberOfRanks=1
Rank001=001
Rank001FirstPipeNumber=13
[Stop004]
Name=From the second octave
FirstAccessiblePipeLogicalKeyNumber=13
FirstAccessiblePipeLogicalPipeNumber=1
NumberOfAccessiblePipes=44
NumberOfLogicalPipes=44
Pipe001=REF:1:2:1
"#
        );
        let console = PipeConsole::new(&conf);
        let sections: HashMap<String, &IniProps> =
            numbered_sections(&conf, "stop").into_iter().collect();
        let rank = |first_note: u8, count: u8| Rank {
            first_midi_note: first_note,
            pipe_count: count.into(),
            pipes: (first_note..first_note + count)
                .map(|note| (note, Pipe::new_test(note)))
                .collect(),
            ..Default::default()
        };
        let keys = |stop: &str, part: usize, rank: &Rank| {
            console.list_rank_parts(stop, sections[stop])[part].map_keys(
                rank.first_midi_note,
                rank.pipe_count,
                rank,
            )
        };
        let (aeoline, celeste) = (rank(36, 56), rank(48, 44));

        assert!(aeoline.is_whole(&keys("001", 0, &aeoline)));
        let lowest = keys("002", 0, &aeoline);
        assert_eq!(lowest, (36..48).map(|key| (key, key)).collect());
        assert!(celeste.is_whole(&keys("002", 1, &celeste)));
        let octave = keys("003", 0, &aeoline);
        assert_eq!(octave, (36..76).map(|key| (key, key + 12)).collect());

        assert_eq!(console.find_first_note("004", sections["004"]), 48);
        assert!(celeste.is_whole(&keys("004", 0, &celeste)));
    }

    #[test]
    fn finds_the_pipes_that_ranks_share() {
        let conf = inistr!(
            r#"
[Manual000]
NumberOfStops=1
Stop001=003
[Manual001]
NumberOfStops=2
Stop001=001
Stop002=002
[Stop001]
NumberOfRanks=1
Rank001=007
[Stop002]
Pipe001=REF:001:001:013
[Stop003]
Pipe001=REF:001:002:001
"#
        );
        let own = |first_note: u8| Rank {
            first_midi_note: first_note,
            ..Default::default()
        };
        let principal = Rank {
            pipes: HashMap::from([(48, Pipe::new_test(48))]),
            gain_db: -6.0,
            windchest_group_id: Some("002".into()),
            ..own(36)
        };
        let id = principal.pipes[&48].id;
        let mut ranks = HashMap::from([
            ("007".to_string(), principal),
            ("Stop002".to_string(), own(36)),
            ("Stop003".to_string(), own(36)),
        ]);
        // The first one leads to the second one
        let references = [
            ("Stop003", 36, "001:002:001"),
            ("Stop002", 36, "001:001:013"),
            ("Stop002", 37, "001:009:001"),
            ("Stop002", 38, "001:001:000"),
            // A circle
            ("Stop002", 39, "000:001:005"),
            ("Stop003", 40, "001:002:004"),
        ];
        let references =
            references.map(|(rank, note, to)| (rank.to_string(), note, to.to_string()));
        let lent = PipeConsole::new(&conf).resolve_references(references.into(), &mut ranks);

        assert_eq!(lent["Stop002"], ["007 for Stop002"]);
        assert_eq!(lent["Stop003"], ["007 for Stop003"]);
        for rank_id in ["007 for Stop002", "007 for Stop003"] {
            let rank = &ranks[rank_id];
            assert_eq!(rank.pipes.len(), 1);
            assert_eq!(rank.pipes[&36].id, id);
            assert_eq!(rank.gain_db, -6.0);
            assert_eq!(rank.windchest_group_id.as_deref(), Some("002"));
        }
    }
}
