use anyhow::{Context, Result, anyhow};
use quick_xml::de::Deserializer;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use rust_i18n::t;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::{self, canonicalize};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::organ::{
    ConversionTask, CoupleThrough, Coupler, Enclosure, Manual, Organ, Pipe, PipeId, Rank,
    ReleaseSample, Stop, SwitchFunction, SwitchLogic, Tremulant, TremulantRecording, parse_length,
};
use crate::organ_cache;
use crate::organ_combinations::{
    CombinationReader, Stage, XmlCombination, XmlCombinationElement, XmlControl, strip_number,
};
use crate::organ_knobs::Knob;
use crate::organ_microphones::{find_groups, take_microphones};
use crate::organ_pallets::{Link, Pallets, split_by_key};
use crate::wav_converter;

// XML Helper Definitions

fn default_string() -> String {
    "".to_string()
}
fn default_i64() -> i64 {
    -1
}
fn default_u8() -> u8 {
    0
}

/// Reads an integer, treating an empty or malformed value like a missing one
/// so that a blank optional field doesn't discard the whole element.
fn i64_or_default<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    let value = String::deserialize(deserializer)?;
    Ok(value.trim().parse().unwrap_or_else(|_| default_i64()))
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlV7Object {
    a: Option<String>,
    b: Option<String>,
    c: Option<String>,
    d: Option<String>,
    e: Option<String>,
    f: Option<String>,
    g: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlDivision {
    #[serde(rename = "DivisionID", alias = "a", default = "default_string")]
    id: String,
    #[serde(rename = "Name", alias = "b", default = "default_string")]
    name: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlKeyboard {
    #[serde(rename = "KeyboardID")]
    id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
    #[serde(rename = "AccessibleForInput", default = "default_string")]
    accessible_for_input: String,
    #[serde(
        rename = "Hint_PrimaryAssociatedDivisionID",
        default = "default_string"
    )]
    primary_division_id: String,
    /// Which of the player's keyboards it is meant for, 1 = pedal
    #[serde(
        rename = "DefaultInputOutputKeyboardAsgnCode",
        default = "default_string"
    )]
    assignment_code: String,
}

/// Connects the keys of a keyboard to a division or to another keyboard.
/// With a condition switch it's a coupler.
#[derive(Debug, Deserialize, PartialEq)]
struct XmlKeyAction {
    #[serde(rename = "SourceKeyboardID")]
    source_keyboard_id: String,
    #[serde(rename = "DestIsKeyboardNotDivision", default = "default_string")]
    dest_is_keyboard: String,
    #[serde(rename = "DestKeyboardID", default = "default_string")]
    dest_keyboard_id: String,
    #[serde(rename = "DestDivisionID", default = "default_string")]
    dest_division_id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
    #[serde(rename = "ConditionSwitchLinkIfEngaged", default = "default_string")]
    link_if_engaged: String,
    /// 1 = every key
    #[serde(rename = "ActionTypeCode", default = "default_string")]
    type_code: String,
    /// 1 = plays the destination
    #[serde(rename = "ActionEffectCode", default = "default_string")]
    effect_code: String,
    #[serde(rename = "MIDINoteNumberIncrement", default = "default_string")]
    key_shift: String,
    #[serde(rename = "ConditionSwitchID", default = "default_string")]
    condition_switch_id: String,
    #[serde(
        rename = "MIDINoteNumOfFirstSourceKey",
        default = "default_i64",
        deserialize_with = "i64_or_default"
    )]
    first_midi_note: i64,
    #[serde(
        rename = "NumberOfKeys",
        default = "default_i64",
        deserialize_with = "i64_or_default"
    )]
    key_count: i64,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlGeneral {
    #[serde(
        rename = "Name",
        alias = "Identification_Name",
        default = "default_string"
    )]
    name: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlStop {
    #[serde(rename = "StopID")]
    id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
    #[serde(rename = "DivisionID", default = "default_string")]
    division_id: String,
    #[serde(rename = "ControllingSwitchID", default)]
    switch_id: String,
    #[serde(rename = "Hint_PrimaryAssociatedRankID", default)]
    main_rank_id: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlStopRank {
    #[serde(rename = "StopID")]
    stop_id: String,
    #[serde(rename = "RankID")]
    rank_id: String,
    #[serde(
        rename = "MIDINoteNumOfFirstMappedDivisionInputNode",
        default = "default_string"
    )]
    first_key: String,
    #[serde(
        rename = "NumberOfMappedDivisionInputNodes",
        default = "default_string"
    )]
    key_count: String,
    #[serde(
        rename = "MIDINoteNumIncrementFromDivisionToRank",
        default = "default_string"
    )]
    increment: String,
    /// Plays the other rank while it is on
    #[serde(rename = "SwitchIDToSwitchToAlternateRank", default)]
    alternate_switch_id: String,
    #[serde(rename = "AlternateRankID", default)]
    alternate_rank_id: String,
}

impl XmlStopRank {
    /// The note of the pipe that each key plays.
    fn map_keys(&self, rank: &Rank) -> BTreeMap<u8, u8> {
        let increment: i16 = self.increment.trim().parse().unwrap_or(0);
        let first_key: i16 = self.first_key.trim().parse().unwrap_or(0);
        let key_count: i16 = self.key_count.trim().parse().unwrap_or(128);
        let keys = first_key..first_key.saturating_add(key_count);
        let notes = rank.pipes.keys().copied();
        let notes = notes.map(|note| (i16::from(note) - increment, note));
        let notes = notes.filter(|(key, _)| keys.contains(key));
        notes
            .filter_map(|(key, note)| Some((u8::try_from(key).ok()?, note)))
            .collect()
    }
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlRank {
    #[serde(rename = "RankID")]
    id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
    #[serde(rename = "DivisionID", default = "default_string")]
    division_id: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlPipe {
    #[serde(rename = "PipeID", default = "default_string")]
    id: String,
    #[serde(rename = "RankID", default = "default_string")]
    rank_id: String,
    #[serde(rename = "NormalMIDINoteNumber", default = "default_u8")]
    midi_note: u8,
    /// Opens the pipe
    #[serde(rename = "ControllingPalletSwitchID", default)]
    pallet_id: String,
    /// 64 divided by the length of the rank in feet
    #[serde(rename = "Pitch_Tempered_RankBasePitch64ftHarmonicNum", default)]
    harmonic_number: String,
}

/// The switch of a key of a division.
#[derive(Debug, Deserialize)]
struct XmlDivisionInput {
    #[serde(rename = "DivisionID", default)]
    division_id: String,
    #[serde(rename = "SwitchID", default)]
    switch_id: String,
    #[serde(rename = "NormalMIDINoteNumber", default)]
    midi_note: u8,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlEnclosure {
    #[serde(rename = "EnclosureID")]
    id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
}

#[derive(Debug, Deserialize)]
struct XmlSwitch {
    #[serde(rename = "SwitchID", default)]
    id: String,
    #[serde(rename = "Disp_ImageSetInstanceID", default)]
    image_id: String,
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "Latching", default)]
    latching: String,
    #[serde(rename = "Clickable", default)]
    clickable: String,
    #[serde(rename = "DefaultToEngaged", default)]
    default_on: String,
}

/// Where the console shows a picture, such as the knob of a switch.
#[derive(Debug, Deserialize)]
struct XmlImage {
    #[serde(rename = "ImageSetInstanceID", default)]
    id: String,
    #[serde(rename = "DisplayPageID", default)]
    page: String,
    #[serde(rename = "LeftXPosPixels", default)]
    x: String,
    #[serde(rename = "TopYPosPixels", default)]
    y: String,
}

#[derive(Debug, Deserialize)]
struct XmlSwitchLinkage {
    #[serde(rename = "SourceSwitchID", default)]
    source_id: String,
    #[serde(rename = "DestSwitchID", default)]
    destination_id: String,
    #[serde(rename = "ConditionSwitchID", default)]
    condition_id: String,
    #[serde(rename = "ConditionSwitchLinkIfEngaged", default)]
    condition_if_engaged: String,
    /// "N" = the opposite of the source
    #[serde(rename = "SourceSwitchLinkIfEngaged", default)]
    link_if_engaged: String,
    /// 1 = turns the destination on
    #[serde(rename = "EngageLinkActionCode", default)]
    action_code: String,
}

impl XmlSwitchLinkage {
    /// Whether the destination is on if the source is.
    fn turns_on(&self) -> bool {
        self.link_if_engaged != "N" && matches!(&*self.action_code, "" | "1")
    }
}

/// A switch that follows a control, for example to start a stop with a delay.
#[derive(Debug, Deserialize)]
struct XmlStageSwitch {
    #[serde(rename = "ContinuousControlID", default)]
    control_id: String,
    #[serde(rename = "ContinuousControlValue", default)]
    value: String,
    #[serde(rename = "ControlledSwitchID", default)]
    switch_id: String,
}

#[derive(Debug, Deserialize)]
struct XmlControlLinkage {
    #[serde(rename = "SourceControlID", default)]
    source_id: String,
    #[serde(rename = "DestControlID", default)]
    destination_id: String,
    #[serde(rename = "ConditionSwitchID", default)]
    condition_id: String,
}

#[derive(Debug, Deserialize)]
struct XmlTremulant {
    #[serde(rename = "TremulantID", default)]
    id: String,
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "ControllingSwitchID", default)]
    switch_id: String,
    #[serde(rename = "FrequencyWhenEngagedHz", default)]
    frequency: String,
}

/// A control that follows two others.
#[derive(Debug, Deserialize)]
struct XmlControlDoubleLinkage {
    #[serde(rename = "FirstSourceControl_ID", default)]
    first_id: String,
    #[serde(rename = "SecondSourceControl_ID", default)]
    second_id: String,
    #[serde(rename = "DestControl_ID", default)]
    destination_id: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlEnclosurePipe {
    #[serde(rename = "EnclosureID")]
    enclosure_id: String,
    #[serde(rename = "PipeID")]
    pipe_id: String,
    #[serde(rename = "FiltParamWhenClsd_OverallAttnDb", default = "default_string")]
    closed_attenuation_db: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlLayer {
    #[serde(rename = "LayerID")]
    id: String,
    #[serde(rename = "PipeID")]
    pipe_id: String,
    /// Sets the volume
    #[serde(rename = "AmpLvl_ScalingContinuousControlID", default)]
    volume_control_id: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlSample {
    #[serde(rename = "SampleID")]
    id: String,
    #[serde(rename = "SampleFilename", default = "default_string")]
    path: String,
    #[serde(rename = "InstallationPackageID", default = "default_string")]
    installation_package_id: String,
    pitch_exact_sample_pitch: Option<f32>,
    pitch_normal_midi_note_number: Option<u8>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlAttackSample {
    #[serde(rename = "LayerID")]
    layer_id: String,
    #[serde(rename = "SampleID")]
    sample_id: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlReleaseSample {
    #[serde(rename = "LayerID")]
    layer_id: String,
    #[serde(
        rename = "ReleaseSelCriteria_LatestKeyReleaseTimeMs",
        default = "default_i64",
        deserialize_with = "i64_or_default"
    )]
    latest_key_release_time_ms: i64,
    // Separate field instead of a serde alias, which rejects elements that have both
    #[serde(
        rename = "MaxKeypressTimeMilliseconds",
        default = "default_i64",
        deserialize_with = "i64_or_default"
    )]
    max_keypress_time_ms: i64,
    #[serde(rename = "SampleID")]
    sample_id: String,
}

impl XmlReleaseSample {
    /// Longest key press this release is meant for, or -1 for the default release.
    fn max_key_press_time_ms(&self) -> i64 {
        if self.latest_key_release_time_ms != default_i64() {
            self.latest_key_release_time_ms
        } else {
            self.max_keypress_time_ms
        }
    }
}

/// Determine the organ root directory by checking for the existence
/// of the 'OrganInstallationPackages' sibling directory.
fn detect_hauptwerk_organ_root(xml_path: &Path) -> Result<PathBuf> {
    // Helper to validate and resolve the Packages directory
    let resolve_packages = |root: &Path| -> Option<PathBuf> {
        let packages_link = root.join("OrganInstallationPackages");
        if packages_link.exists() {
            // Resolve the 'OrganInstallationPackages' directory itself.
            // If it is a symlink, this gets the physical path on the external drive.
            // If it is a real directory, it gets the absolute path.
            if let Ok(canonical_packages) = canonicalize(&packages_link) {
                // We return the parent of the physical packages folder as the true root.
                return canonical_packages.parent().map(|p| p.to_path_buf());
            }
            // Fallback for weird permissions, though unlikely if exists() returned true
            return Some(root.to_path_buf());
        }
        None
    };

    // Strategy 1: Check relative to the Logical Path
    let logical_path = Organ::normalize_path_preserve_symlinks(xml_path)?;
    if let Some(parent) = logical_path.parent() {
        if let Some(root) = parent.parent() {
            if let Some(valid_root) = resolve_packages(root) {
                log::info!("Located sample data root: {:?}", valid_root);
                return Ok(valid_root);
            }
        }
    }

    // Strategy 2: Check relative to the Canonical Path
    if let Ok(physical_path) = canonicalize(xml_path) {
        if let Some(parent) = physical_path.parent() {
            if let Some(root) = parent.parent() {
                if let Some(valid_root) = resolve_packages(root) {
                    log::info!(
                        "Located sample data root via canonical path: {:?}",
                        valid_root
                    );
                    return Ok(valid_root);
                }
            }
        }
    }

    // Failure: We can't find the data directory.
    Err(anyhow!(
        "Invalid Hauptwerk file structure. Could not locate 'OrganInstallationPackages' sibling directory for {:?}",
        xml_path
    ))
}

/// Deserializes a single XML element that was captured as a string.
fn parse_snippet<'a, T: Deserialize<'a>>(xml: &'a str) -> Result<T> {
    let mut reader = quick_xml::reader::NsReader::from_str(xml);
    // read_element_raw() already trimmed the values. Trimming here would also
    // strip the spaces around entities, which split a value into several events.
    reader.config_mut().trim_text(false);
    reader.config_mut().expand_empty_elements = true;
    let mut deserializer = Deserializer::borrowing(reader);
    T::deserialize(&mut deserializer).map_err(|e| anyhow::anyhow!("{}", e))
}

/// Copies the element opened by `start_event`, up to its end tag, into a string.
fn read_element_raw<R: BufRead>(
    reader: &mut Reader<R>,
    start_event: &BytesStart,
    tag_name: &str,
) -> Result<String> {
    let mut depth = 1;
    let mut xml = String::from("<");
    xml.push_str(tag_name);

    for attr in start_event.attributes() {
        let attr = attr?;
        xml.push(' ');
        xml.push_str(attr.key.as_ref());
        xml.push_str("=\"");
        xml.push_str(&attr.value);
        xml.push_str("\"");
    }
    xml.push('>');

    let mut buf = Vec::new();
    // Text and entities of the current value, trimmed once it is complete
    let mut value = String::new();
    loop {
        let event = reader.read_event_into(&mut buf)?;
        if !matches!(event, Event::Text(_) | Event::GeneralRef(_)) {
            xml.push_str(value.trim_ascii());
            value.clear();
        }
        match event {
            Event::Start(e) => {
                depth += 1;
                xml.push('<');
                xml.push_str(e.name().as_ref());
                for attr in e.attributes() {
                    let attr = attr?;
                    xml.push(' ');
                    xml.push_str(attr.key.as_ref());
                    xml.push_str("=\"");
                    xml.push_str(&attr.value);
                    xml.push_str("\"");
                }
                xml.push('>');
            }
            Event::End(e) => {
                depth -= 1;
                xml.push_str("</");
                xml.push_str(e.name().as_ref());
                xml.push('>');
                if depth == 0 {
                    return Ok(xml);
                }
            }
            Event::Empty(e) => {
                xml.push('<');
                xml.push_str(e.name().as_ref());
                for attr in e.attributes() {
                    let attr = attr?;
                    xml.push(' ');
                    xml.push_str(attr.key.as_ref());
                    xml.push_str("=\"");
                    xml.push_str(&attr.value);
                    xml.push_str("\"");
                }
                xml.push_str("/>");
            }
            Event::Text(e) => value.push_str(&e),
            // Entities such as "&#xDF;" arrive separately from the surrounding text
            Event::GeneralRef(e) => {
                let name = &*e;
                let is_known = match e.resolve_char_ref() {
                    Ok(Some(_)) => true,
                    Ok(None) => resolve_predefined_entity(name).is_some(),
                    Err(_) => false,
                };
                // Escape unknown entities so they stay as text. Left as they
                // are, they would make the whole element fail to parse.
                value.push_str(if is_known { "&" } else { "&amp;" });
                value.push_str(name);
                value.push(';');
            }
            Event::CData(e) => {
                xml.push_str("<![CDATA[");
                xml.push_str(&e);
                xml.push_str("]]>");
            }
            Event::Eof => return Err(anyhow!("Unexpected EOF while reading {}", tag_name)),
            _ => {}
        }
        buf.clear();
    }
}

/// Replaces characters that aren't valid UTF-8, for which the reader would refuse the whole file.
fn read_xml(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("Failed to open {:?}", path))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Loads and parses a Hauptwerk (.Organ_Hauptwerk_xml) file.
pub fn load_hauptwerk(
    path: &Path,
    convert_to_16_bit: bool,
    pre_cache: bool,
    _original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
) -> Result<Organ> {
    log::info!("Loading Hauptwerk organ from: {:?}", path);
    let organ_root_path = detect_hauptwerk_organ_root(path)?;

    let xml = read_xml(path)?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);
    reader.config_mut().expand_empty_elements = false;

    if let Some(tx) = progress_tx {
        let _ = tx.send((0.0, t!("gui.progress_parse_xml").to_string()));
    }

    let organ_name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(".Organ_Hauptwerk_xml", "");
    let cache_path = organ_cache::prepare_sample_folder(path)?;

    let mut organ = Organ {
        base_path: organ_root_path.to_path_buf(),
        cache_path: cache_path.clone(),
        name: organ_name.clone(),
        sample_cache: if pre_cache {
            Some(HashMap::new())
        } else {
            None
        },
        metadata_cache: if pre_cache {
            Some(HashMap::new())
        } else {
            None
        },
        ..Default::default()
    };

    let mut xml_stops = Vec::new();
    let mut xml_ranks = Vec::new();
    let mut xml_stop_ranks = Vec::new();
    let mut xml_pipes = Vec::new();
    let mut xml_layers = Vec::new();
    let mut xml_attack_samples = Vec::new();
    let mut xml_release_samples = Vec::new();
    let mut xml_samples = Vec::new();
    let mut xml_divisions = Vec::new();
    let mut xml_keyboards: Vec<XmlKeyboard> = Vec::new();
    let mut xml_key_actions: Vec<XmlKeyAction> = Vec::new();
    let mut xml_enclosures: Vec<XmlEnclosure> = Vec::new();
    let mut xml_enclosure_pipes: Vec<XmlEnclosurePipe> = Vec::new();
    let mut xml_switches: Vec<XmlSwitch> = Vec::new();
    let mut xml_images: Vec<XmlImage> = Vec::new();
    let mut xml_switch_linkages: Vec<XmlSwitchLinkage> = Vec::new();
    let mut xml_stage_switches: Vec<XmlStageSwitch> = Vec::new();
    let mut xml_control_linkages: Vec<XmlControlLinkage> = Vec::new();
    let mut xml_control_double_linkages: Vec<XmlControlDoubleLinkage> = Vec::new();
    let mut xml_controls: Vec<XmlControl> = Vec::new();
    let mut xml_tremulants: Vec<XmlTremulant> = Vec::new();
    let mut xml_division_inputs: Vec<XmlDivisionInput> = Vec::new();
    let mut xml_combinations: Vec<XmlCombination> = Vec::new();
    let mut xml_combination_elements: Vec<XmlCombinationElement> = Vec::new();
    let mut organ_defined_name = String::new();

    let mut buf = Vec::new();
    let mut current_object_type = String::new();

    fn deserialize_empty_item<T: for<'de> Deserialize<'de>>(
        empty_event: &BytesStart,
        tag_name: &str,
    ) -> Result<T> {
        let mut xml = String::from("<");
        xml.push_str(tag_name);
        for attr in empty_event.attributes() {
            let attr = attr?;
            xml.push(' ');
            xml.push_str(attr.key.as_ref());
            xml.push_str("=\"");
            xml.push_str(&attr.value);
            xml.push_str("\"");
        }
        xml.push_str("/>");
        parse_snippet(&xml).map_err(|e| anyhow::anyhow!("DeError: {} | XML: {}", e, xml))
    }

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();
                let local = name.local_name();
                let tag_name = local.as_ref();

                match tag_name {
                    "ObjectList" => {
                        if let Some(Ok(attr)) = e.attributes().find(|a| {
                            a.as_ref()
                                .map_or(false, |a| a.key.local_name().as_ref() == "ObjectType")
                        }) {
                            current_object_type = attr.value.to_string();
                        }
                    }
                    "Stop" if current_object_type == "Stop" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(s) = parse_snippet(&raw) {
                                xml_stops.push(s);
                            }
                        }
                    }
                    "Rank" if current_object_type == "Rank" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(r) = parse_snippet(&raw) {
                                xml_ranks.push(r);
                            }
                        }
                    }
                    "StopRank" if current_object_type == "StopRank" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(sr) = parse_snippet(&raw) {
                                xml_stop_ranks.push(sr);
                            }
                        }
                    }
                    "Pipe_SoundEngine01" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(p) = parse_snippet(&raw) {
                                xml_pipes.push(p);
                            }
                        }
                    }
                    "Pipe_SoundEngine01_Layer" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(l) = parse_snippet(&raw) {
                                xml_layers.push(l);
                            }
                        }
                    }
                    "Pipe_SoundEngine01_AttackSample" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(a) = parse_snippet(&raw) {
                                xml_attack_samples.push(a);
                            }
                        }
                    }
                    "Pipe_SoundEngine01_ReleaseSample" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(r) = parse_snippet(&raw) {
                                xml_release_samples.push(r);
                            }
                        }
                    }
                    "Sample" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            match parse_snippet::<XmlSample>(&raw) {
                                Ok(s) => xml_samples.push(s),
                                Err(e) => eprintln!("Sample Parse Err: {}", e),
                            }
                        }
                    }
                    "Division" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(d) = parse_snippet(&raw) {
                                xml_divisions.push(d);
                            }
                        }
                    }
                    "Keyboard" if current_object_type == "Keyboard" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(k) = parse_snippet(&raw) {
                                xml_keyboards.push(k);
                            }
                        }
                    }
                    "KeyAction" if current_object_type == "KeyAction" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(a) = parse_snippet(&raw) {
                                xml_key_actions.push(a);
                            }
                        }
                    }
                    "Enclosure" if current_object_type == "Enclosure" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(e) = parse_snippet(&raw) {
                                xml_enclosures.push(e);
                            }
                        }
                    }
                    "EnclosurePipe" if current_object_type == "EnclosurePipe" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(p) = parse_snippet(&raw) {
                                xml_enclosure_pipes.push(p);
                            }
                        }
                    }
                    "Switch" if current_object_type == "Switch" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(s) = parse_snippet(&raw) {
                                xml_switches.push(s);
                            }
                        }
                    }
                    "ImageSetInstance" if current_object_type == "ImageSetInstance" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_images.push(parsed);
                            }
                        }
                    }
                    "SwitchLinkage" if current_object_type == "SwitchLinkage" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_switch_linkages.push(parsed);
                            }
                        }
                    }
                    "ContinuousControlStageSwitch"
                        if current_object_type == "ContinuousControlStageSwitch" =>
                    {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_stage_switches.push(parsed);
                            }
                        }
                    }
                    "ContinuousControlLinkage"
                        if current_object_type == "ContinuousControlLinkage" =>
                    {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_control_linkages.push(parsed);
                            }
                        }
                    }
                    "ContinuousControlDoubleLinkage"
                        if current_object_type == "ContinuousControlDoubleLinkage" =>
                    {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_control_double_linkages.push(parsed);
                            }
                        }
                    }
                    "DivisionInput" if current_object_type == "DivisionInput" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_division_inputs.push(parsed);
                            }
                        }
                    }
                    "ContinuousControl" if current_object_type == "ContinuousControl" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_controls.push(parsed);
                            }
                        }
                    }
                    "Tremulant" if current_object_type == "Tremulant" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_tremulants.push(parsed);
                            }
                        }
                    }
                    "Combination" if current_object_type == "Combination" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_combinations.push(parsed);
                            }
                        }
                    }
                    "CombinationElement" if current_object_type == "CombinationElement" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(parsed) = parse_snippet(&raw) {
                                xml_combination_elements.push(parsed);
                            }
                        }
                    }
                    "General" | "_General" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(g) = parse_snippet::<XmlGeneral>(&raw) {
                                if !g.name.is_empty() {
                                    organ_defined_name = g.name;
                                }
                            }
                        }
                    }
                    "o" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(obj) = parse_snippet::<XmlV7Object>(&raw) {
                                match current_object_type.as_str() {
                                    "Stop" => xml_stops.push(XmlStop {
                                        id: obj.a.unwrap_or_default(),
                                        name: obj.b.unwrap_or_default(),
                                        division_id: obj.c.unwrap_or_default(),
                                        switch_id: String::new(),
                                        main_rank_id: String::new(),
                                    }),
                                    "Rank" => xml_ranks.push(XmlRank {
                                        id: obj.a.unwrap_or_default(),
                                        name: obj.b.unwrap_or_default(),
                                        division_id: "".to_string(),
                                    }),
                                    "StopRank" => {
                                        if let (Some(sid), Some(rid)) = (obj.a, obj.d) {
                                            xml_stop_ranks.push(XmlStopRank {
                                                stop_id: sid,
                                                rank_id: rid,
                                                // Which letters have the keys is not known
                                                first_key: String::new(),
                                                key_count: String::new(),
                                                increment: String::new(),
                                                alternate_switch_id: String::new(),
                                                alternate_rank_id: String::new(),
                                            })
                                        }
                                    }
                                    "Pipe_SoundEngine01" => xml_pipes.push(XmlPipe {
                                        id: obj.a.unwrap_or_default(),
                                        rank_id: obj.b.unwrap_or_default(),
                                        midi_note: obj
                                            .d
                                            .as_deref()
                                            .unwrap_or("0")
                                            .parse()
                                            .unwrap_or(0),
                                        pallet_id: String::new(),
                                        harmonic_number: String::new(),
                                    }),
                                    "Pipe_SoundEngine01_Layer" => xml_layers.push(XmlLayer {
                                        id: obj.a.unwrap_or_default(),
                                        pipe_id: obj.b.unwrap_or_default(),
                                        volume_control_id: String::new(),
                                    }),
                                    "Pipe_SoundEngine01_AttackSample" => {
                                        xml_attack_samples.push(XmlAttackSample {
                                            layer_id: obj.b.unwrap_or_default(),
                                            sample_id: obj.c.unwrap_or_default(),
                                        })
                                    }
                                    "Pipe_SoundEngine01_ReleaseSample" => {
                                        xml_release_samples.push(XmlReleaseSample {
                                            layer_id: obj.b.unwrap_or_default(),
                                            sample_id: obj.c.unwrap_or_default(),
                                            latest_key_release_time_ms: -1,
                                            max_keypress_time_ms: -1,
                                        })
                                    }
                                    "Sample" => xml_samples.push(XmlSample {
                                        id: obj.a.unwrap_or_default(),
                                        installation_package_id: obj.b.unwrap_or_default(),
                                        path: obj.c.unwrap_or_default(),
                                        pitch_exact_sample_pitch: None,
                                        pitch_normal_midi_note_number: None,
                                    }),
                                    "Division" => xml_divisions.push(XmlDivision {
                                        id: obj.a.unwrap_or_default(),
                                        name: obj.b.unwrap_or_default(),
                                    }),
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.name();
                let local = name.local_name();
                let tag_name = local.as_ref();

                match tag_name {
                    "Stop" if current_object_type == "Stop" => {
                        if let Ok(s) = deserialize_empty_item::<XmlStop>(e, tag_name) {
                            xml_stops.push(s);
                        }
                    }
                    "Rank" if current_object_type == "Rank" => {
                        if let Ok(r) = deserialize_empty_item::<XmlRank>(e, tag_name) {
                            xml_ranks.push(r);
                        }
                    }
                    "StopRank" if current_object_type == "StopRank" => {
                        if let Ok(sr) = deserialize_empty_item::<XmlStopRank>(e, tag_name) {
                            xml_stop_ranks.push(sr);
                        }
                    }
                    "Pipe_SoundEngine01" => {
                        if let Ok(p) = deserialize_empty_item::<XmlPipe>(e, tag_name) {
                            xml_pipes.push(p);
                        }
                    }
                    "Pipe_SoundEngine01_Layer" => {
                        if let Ok(l) = deserialize_empty_item::<XmlLayer>(e, tag_name) {
                            xml_layers.push(l);
                        }
                    }
                    "Pipe_SoundEngine01_AttackSample" => {
                        if let Ok(a) = deserialize_empty_item::<XmlAttackSample>(e, tag_name) {
                            xml_attack_samples.push(a);
                        }
                    }
                    "Pipe_SoundEngine01_ReleaseSample" => {
                        if let Ok(r) = deserialize_empty_item::<XmlReleaseSample>(e, tag_name) {
                            xml_release_samples.push(r);
                        }
                    }
                    "Sample" => {
                        if let Ok(s) = deserialize_empty_item::<XmlSample>(e, tag_name) {
                            xml_samples.push(s);
                        }
                    }
                    "Division" => {
                        if let Ok(d) = deserialize_empty_item::<XmlDivision>(e, tag_name) {
                            xml_divisions.push(d);
                        }
                    }
                    "o" => {
                        if let Ok(obj) = deserialize_empty_item::<XmlV7Object>(e, tag_name) {
                            match current_object_type.as_str() {
                                "Stop" => xml_stops.push(XmlStop {
                                    id: obj.a.unwrap_or_default(),
                                    name: obj.b.unwrap_or_default(),
                                    division_id: obj.c.unwrap_or_default(),
                                    switch_id: String::new(),
                                    main_rank_id: String::new(),
                                }),
                                "Rank" => xml_ranks.push(XmlRank {
                                    id: obj.a.unwrap_or_default(),
                                    name: obj.b.unwrap_or_default(),
                                    division_id: "".to_string(),
                                }),
                                "StopRank" => {
                                    if let (Some(sid), Some(rid)) = (obj.a, obj.d) {
                                        xml_stop_ranks.push(XmlStopRank {
                                            stop_id: sid,
                                            rank_id: rid,
                                            // Which letters have the keys is not known
                                            first_key: String::new(),
                                            key_count: String::new(),
                                            increment: String::new(),
                                            alternate_switch_id: String::new(),
                                            alternate_rank_id: String::new(),
                                        })
                                    }
                                }
                                "Pipe_SoundEngine01" => xml_pipes.push(XmlPipe {
                                    id: obj.a.unwrap_or_default(),
                                    rank_id: obj.b.unwrap_or_default(),
                                    midi_note: obj.d.as_deref().unwrap_or("0").parse().unwrap_or(0),
                                    pallet_id: String::new(),
                                    harmonic_number: String::new(),
                                }),
                                "Pipe_SoundEngine01_Layer" => xml_layers.push(XmlLayer {
                                    id: obj.a.unwrap_or_default(),
                                    pipe_id: obj.b.unwrap_or_default(),
                                    volume_control_id: String::new(),
                                }),
                                "Pipe_SoundEngine01_AttackSample" => {
                                    xml_attack_samples.push(XmlAttackSample {
                                        layer_id: obj.b.unwrap_or_default(),
                                        sample_id: obj.c.unwrap_or_default(),
                                    })
                                }
                                "Pipe_SoundEngine01_ReleaseSample" => {
                                    xml_release_samples.push(XmlReleaseSample {
                                        layer_id: obj.b.unwrap_or_default(),
                                        sample_id: obj.c.unwrap_or_default(),
                                        latest_key_release_time_ms: -1,
                                        max_keypress_time_ms: -1,
                                    })
                                }
                                "Sample" => xml_samples.push(XmlSample {
                                    id: obj.a.unwrap_or_default(),
                                    installation_package_id: obj.b.unwrap_or_default(),
                                    path: obj.c.unwrap_or_default(),
                                    pitch_exact_sample_pitch: None,
                                    pitch_normal_midi_note_number: None,
                                }),
                                "Division" => xml_divisions.push(XmlDivision {
                                    id: obj.a.unwrap_or_default(),
                                    name: obj.b.unwrap_or_default(),
                                }),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(anyhow!("XML Parse Error: {}", e)),
            _ => {}
        }
        buf.clear();
    }

    println!(
        "Loaded: {} Stops, {} Ranks, {} StopRanks, {} Pipes",
        xml_stops.len(),
        xml_ranks.len(),
        xml_stop_ranks.len(),
        xml_pipes.len()
    );

    if !organ_defined_name.is_empty() {
        organ.name = organ_defined_name;
    }

    // Build Division Map (ID -> Name)
    let mut division_name_map: HashMap<String, String> = HashMap::new();
    for div in xml_divisions {
        division_name_map.insert(div.id, div.name);
    }

    let get_division_prefix = |div_id: &str| -> String {
        if let Some(name) = division_name_map.get(div_id) {
            let n = name.to_lowercase();
            if n.contains("pedal") || n.contains("pédale") || n.contains("pedale") {
                return "P".to_string();
            }
            if n.contains("hauptwerk") || n.contains("great") {
                return "HW".to_string();
            }
            if n.contains("grand orgue")
                || n.contains("grand'orgue")
                || n.contains("grand organo")
                || n.contains("grand'organo")
                || n.contains("grande organo")
                || n.contains("grand'organo")
            {
                return "GO".to_string();
            }
            if n.contains("schwell") || n.contains("swell") || n.contains("récit") || n.contains("recit") {
                return "SW".to_string();
            }
            if n.contains("positivo tergale") {
                return "PT".to_string();
            }
            if n.contains("positiv") || n.contains("positif") || n.contains("positivo") || n.contains("choir") {
                return "Pos".to_string();
            }
            if n.contains("brust") {
                return "BW".to_string();
            }
            if n.contains("ober") {
                return "OW".to_string();
            }
            if n.contains("solo") {
                return "So".to_string();
            }
            return name.chars().take(3).collect::<String>();
        }
        "".to_string()
    };

    let (manuals, manual_of_division) =
        read_manuals(xml_keyboards, &xml_key_actions, |division_id| {
            get_division_prefix(division_id) == "P"
        });
    organ.couplers = read_couplers(&xml_key_actions, &manual_of_division);
    organ.general_labels = read_general_labels(&xml_switches);
    organ.manuals = manuals;
    let knobs = KnobFinder::new(
        &xml_switches,
        &xml_images,
        &xml_switch_linkages,
        &xml_stage_switches,
        &xml_control_linkages,
    );

    let mut ranks_map: HashMap<String, Rank> = HashMap::new();
    for xr in xml_ranks {
        ranks_map.insert(
            xr.id.clone(),
            Rank {
                name: xr.name,
                id_str: xr.id,
                division_id: xr.division_id,
                pipe_count: 0,
                pipes: HashMap::new(),
                first_midi_note: 0,
                gain_db: 0.0,
                tracker_delay_ms: 0,
                windchest_group_id: None,
                enclosures: Default::default(),
                microphone: None,
                is_percussive: false,
                length: None,
                probes: Default::default(),
            },
        );
    }

    let pipe_map: HashMap<String, &XmlPipe> = xml_pipes.iter().map(|p| (p.id.clone(), p)).collect();
    let rank_of_pipe = |id: &str| pipe_map.get(id).map(|pipe| pipe.rank_id.as_str());
    let (enclosures, enclosures_of_rank) =
        read_enclosures(&xml_enclosures, &xml_enclosure_pipes, rank_of_pipe);
    organ.enclosures = enclosures;
    for (rank_id, enclosures) in enclosures_of_rank {
        if let Some(rank) = ranks_map.get_mut(&rank_id) {
            rank.enclosures = enclosures.into_iter().collect();
        }
    }
    for pipe in &xml_pipes {
        if let Some(rank) = ranks_map.get_mut(&pipe.rank_id)
            && rank.length.is_none()
        {
            rank.length = parse_length(&pipe.harmonic_number);
        }
    }
    let sample_map: HashMap<String, &XmlSample> = xml_samples
        .iter()
        .filter(|s| !s.path.is_empty())
        .map(|s| (s.id.clone(), s))
        .collect();
    let attack_map: HashMap<String, &XmlAttackSample> = xml_attack_samples
        .iter()
        .map(|a| (a.layer_id.clone(), a))
        .collect();
    let mut release_map: HashMap<String, Vec<&XmlReleaseSample>> = HashMap::new();
    for rel in &xml_release_samples {
        release_map
            .entry(rel.layer_id.clone())
            .or_default()
            .push(rel);
    }

    let mut conversion_tasks: HashSet<ConversionTask> = HashSet::new();
    let mut seen_pipes: HashSet<(String, u8)> = HashSet::new();

    for layer in &xml_layers {
        let Some(pipe_info) = pipe_map.get(&layer.pipe_id) else {
            continue;
        };
        if !ranks_map.contains_key(&pipe_info.rank_id) {
            continue;
        }

        if seen_pipes.contains(&(pipe_info.rank_id.clone(), pipe_info.midi_note)) {
            continue;
        }
        seen_pipes.insert((pipe_info.rank_id.clone(), pipe_info.midi_note));

        let Some(attack_link) = attack_map.get(&layer.id) else {
            continue;
        };
        let Some(attack_sample_info) = sample_map.get(&attack_link.sample_id) else {
            continue;
        };

        let target_midi_note = pipe_info.midi_note as f32;
        let original_midi_note = if let Some(pitch_hz) = attack_sample_info.pitch_exact_sample_pitch
        {
            if pitch_hz > 0.0 {
                12.0 * (pitch_hz / 440.0).log2() + 69.0
            } else {
                target_midi_note
            }
        } else if let Some(midi_note) = attack_sample_info.pitch_normal_midi_note_number {
            midi_note as f32
        } else {
            Organ::try_infer_midi_note_from_filename(&attack_sample_info.path)
                .unwrap_or(target_midi_note)
        };
        let tuning = (target_midi_note - original_midi_note) * 100.0;

        let path_str = format!(
            "OrganInstallationPackages/{:0>6}/{}",
            attack_sample_info.installation_package_id,
            attack_sample_info.path.replace('\\', "/")
        );
        conversion_tasks.insert(ConversionTask {
            relative_path: PathBuf::from(path_str),
            tuning_cents_int: (tuning * 100.0) as i32,
            to_16bit: convert_to_16_bit,
        });

        if let Some(xml_release_links) = release_map.get(&layer.id) {
            for release_link in xml_release_links {
                if let Some(rs) = sample_map.get(&release_link.sample_id) {
                    let path_str = format!(
                        "OrganInstallationPackages/{:0>6}/{}",
                        rs.installation_package_id,
                        rs.path.replace('\\', "/")
                    );
                    conversion_tasks.insert(ConversionTask {
                        relative_path: PathBuf::from(path_str),
                        tuning_cents_int: (tuning * 100.0) as i32,
                        to_16bit: convert_to_16_bit,
                    });
                }
            }
        }
    }

    Organ::process_tasks_parallel(
        &organ.base_path,
        &organ.cache_path,
        conversion_tasks,
        target_sample_rate,
        progress_tx,
    )?;

    if let Some(tx) = progress_tx {
        let _ = tx.send((1.0, t!("gui.progress_assemble_organ").to_string()));
    }

    for layer in &xml_layers {
        let Some(pipe_info) = pipe_map.get(&layer.pipe_id) else {
            log::warn!(
                "Layer {} references non-existent PipeID {}",
                layer.id,
                layer.pipe_id
            );
            continue;
        };

        let Some(rank) = ranks_map.get_mut(&pipe_info.rank_id) else {
            log::debug!(
                "Pipe {} references non-existent RankID {}",
                pipe_info.id,
                pipe_info.rank_id
            );
            continue;
        };

        if rank.pipes.contains_key(&pipe_info.midi_note) {
            continue;
        }

        let Some(attack_link) = attack_map.get(&layer.id) else {
            log::warn!("Layer {} has no attack sample link.", layer.id);
            continue;
        };

        let Some(attack_sample_info) = sample_map.get(&attack_link.sample_id) else {
            log::warn!(
                "Layer {} references non-existent SampleID {}",
                layer.id,
                attack_link.sample_id
            );
            continue;
        };

        let target_midi_note = pipe_info.midi_note as f32;

        let original_midi_note = if let Some(pitch_hz) = attack_sample_info.pitch_exact_sample_pitch
        {
            if pitch_hz > 0.0 {
                12.0 * (pitch_hz / 440.0).log2() + 69.0
            } else {
                target_midi_note
            }
        } else if let Some(midi_note) = attack_sample_info.pitch_normal_midi_note_number {
            midi_note as f32
        } else {
            if let Some(inferred_note) =
                Organ::try_infer_midi_note_from_filename(&attack_sample_info.path)
            {
                inferred_note
            } else {
                target_midi_note
            }
        };

        let final_pitch_tuning_cents = (target_midi_note - original_midi_note) * 100.0;

        let attack_path_str = format!(
            "OrganInstallationPackages/{:0>6}/{}",
            attack_sample_info.installation_package_id,
            attack_sample_info.path.replace('\\', "/")
        );
        let attack_sample_path_relative = PathBuf::from(&attack_path_str);

        let final_attack_path = match wav_converter::process_sample_file(
            &attack_sample_path_relative,
            &organ.base_path,
            &organ.cache_path,
            final_pitch_tuning_cents,
            convert_to_16_bit,
            target_sample_rate,
        ) {
            Ok(path) => path,
            Err(e) => {
                log::warn!(
                    "Skipping Pipe (LayerID {}) due to sample error: {:?} - {}",
                    layer.id,
                    attack_sample_path_relative,
                    e
                );
                continue;
            }
        };

        let mut releases = Vec::new();
        if let Some(xml_release_links) = release_map.get(&layer.id) {
            for release_link in xml_release_links {
                if let Some(release_sample_info) = sample_map.get(&release_link.sample_id) {
                    let rel_path_str = format!(
                        "OrganInstallationPackages/{:0>6}/{}",
                        release_sample_info.installation_package_id,
                        release_sample_info.path.replace('\\', "/")
                    );
                    let rel_path_buf = PathBuf::from(&rel_path_str);

                    let is_self_reference = release_sample_info.path == attack_sample_info.path
                        && release_sample_info.installation_package_id
                            == attack_sample_info.installation_package_id;

                    if is_self_reference {
                        if let Ok(Some(extracted_path)) = wav_converter::try_extract_release_sample(
                            &rel_path_buf,
                            &organ.base_path,
                            &organ.cache_path,
                            final_pitch_tuning_cents,
                            convert_to_16_bit,
                            target_sample_rate,
                        ) {
                            releases.push(ReleaseSample {
                                path: extracted_path,
                                max_key_press_time_ms: release_link.max_key_press_time_ms(),
                                preloaded_bytes: None,
                            });
                        }
                    } else {
                        match wav_converter::process_sample_file(
                            &rel_path_buf,
                            &organ.base_path,
                            &organ.cache_path,
                            final_pitch_tuning_cents,
                            convert_to_16_bit,
                            target_sample_rate,
                        ) {
                            Ok(final_rel_path) => {
                                releases.push(ReleaseSample {
                                    path: final_rel_path,
                                    max_key_press_time_ms: release_link.max_key_press_time_ms(),
                                    preloaded_bytes: None,
                                });
                            }
                            Err(e) => {
                                log::warn!(
                                    "Skipping release sample for LayerID {} due to error: {} - {}",
                                    layer.id,
                                    rel_path_str,
                                    e
                                );
                            }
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
            if let Ok(Some(extracted_path)) = wav_converter::try_extract_release_sample(
                &attack_sample_path_relative,
                &organ.base_path,
                &organ.cache_path,
                final_pitch_tuning_cents,
                convert_to_16_bit,
                target_sample_rate,
            ) {
                releases.push(ReleaseSample {
                    path: extracted_path,
                    max_key_press_time_ms: -1,
                    preloaded_bytes: None,
                });
            }
        }

        rank.pipes.insert(
            pipe_info.midi_note,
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

    for rank in ranks_map.values_mut() {
        rank.pipe_count = rank.pipes.len();
        if let Some(first_key) = rank.pipes.keys().next() {
            rank.first_midi_note = *first_key;
        }
    }

    let to_ids = |xs: &XmlStop| (xs.id.clone(), xs.switch_id.clone());
    let switch_of_stop: HashMap<String, String> = xml_stops.iter().map(to_ids).collect();

    // Organs without a list of the ranks of their stops
    let mut traced_ranks: HashMap<String, Vec<String>> = HashMap::new();
    // Without the parts that are made for single stops
    let named_ranks: Vec<String> = ranks_map.keys().cloned().collect();
    let tremulant_switches = find_tremulant_switches(
        &xml_tremulants,
        &xml_switches,
        &xml_stage_switches,
        &xml_control_linkages,
    );
    let alternate_switches =
        add_followers(&tremulant_switches, &xml_switches, &xml_switch_linkages);
    let stop_to_ranks_map = link_ranks(&xml_stop_ranks, &alternate_switches, &mut ranks_map);
    if stop_to_ranks_map.is_empty() {
        let (played, shaken) = find_played_keys(
            &xml_stops,
            &xml_pipes,
            &xml_switch_linkages,
            &xml_division_inputs,
            &xml_switches,
            tremulant_switches,
        );
        let ranks_of_stops: Vec<Vec<&str>> = played
            .values()
            .map(|of_stop| of_stop.keys().copied().collect())
            .collect();
        let groups = find_microphone_groups(
            &xml_controls,
            &xml_control_linkages,
            &xml_control_double_linkages,
            &xml_layers,
            &pipe_map,
            &ranks_of_stops,
        );
        for (rank_id, group) in groups {
            if let Some(rank) = ranks_map.get_mut(&rank_id) {
                rank.microphone = Some(group);
            }
        }
        add_tremulant_recordings(&played, &shaken, &mut ranks_map);
        traced_ranks = choose_ranks(&xml_stops, &played, &mut ranks_map);
    }
    // A stop without ranks can still be silent, but then nothing has to be guessed
    let is_traced = !traced_ranks.is_empty();
    organ.microphones = take_microphones(&xml_controls, traced_ranks.values(), &mut ranks_map);

    let mut stops_filtered = 0;
    let mut stops_map: HashMap<String, Stop> = HashMap::new();

    let tokenize = |s: &str| -> (Vec<String>, Vec<String>) {
        let mut words = Vec::new();
        let mut pitches = Vec::new();
        for part in s.split(|c: char| !c.is_alphanumeric() && c != '/' && c != '.') {
            let clean = part.trim().to_lowercase();
            if clean.is_empty() {
                continue;
            }
            let is_pitch = clean.chars().any(|c| c.is_digit(10))
                && (clean.contains('\'') || clean.len() < 5 || clean.contains('/'));
            if is_pitch {
                pitches.push(clean);
            } else {
                words.push(clean);
            }
        }
        (words, pitches)
    };

    let parse_id = |id: &str| -> i32 {
        id.chars()
            .filter(|c| c.is_digit(10))
            .collect::<String>()
            .parse()
            .unwrap_or(999999)
    };

    for xs in xml_stops {
        if xs.name.contains("Key action") || xs.name.contains("noise") || xs.name.is_empty() {
            stops_filtered += 1;
            continue;
        }

        let mut rank_ids = stop_to_ranks_map.get(&xs.id).cloned().unwrap_or_default();
        let mut linkage_method = "Explicit".to_string();

        if is_traced {
            rank_ids = traced_ranks.get(&xs.id).cloned().unwrap_or_default();
            linkage_method = "Pallets".to_string();
        } else if rank_ids.is_empty() && ranks_map.contains_key(&xs.id) {
            rank_ids.push(xs.id.clone());
            linkage_method = "ID Match".to_string();
        }

        let has_pipes = rank_ids.iter().any(|rid| {
            ranks_map
                .get(rid)
                .map(|r| !r.pipes.is_empty())
                .unwrap_or(false)
        });

        if !is_traced && (rank_ids.is_empty() || !has_pipes) {
            let (stop_words, stop_pitches) = tokenize(&xs.name);
            let stop_id_num = parse_id(&xs.id);

            let mut best_score = 0;
            let mut best_id_match = String::new();
            let mut min_distance = i32::MAX;

            for rank in named_ranks.iter().filter_map(|id| ranks_map.get(id)) {
                if rank.pipes.is_empty() {
                    continue;
                }

                if !xs.division_id.is_empty() && !rank.division_id.is_empty() {
                    if xs.division_id != rank.division_id {
                        continue;
                    }
                }

                let (rank_words, rank_pitches) = tokenize(&rank.name);

                let pitch_mismatch = stop_pitches.iter().any(|sp| !rank_pitches.contains(sp));
                if !stop_pitches.is_empty() && pitch_mismatch {
                    continue;
                }

                let mut score = 0;

                if !xs.division_id.is_empty() && xs.division_id == rank.division_id {
                    score += 50;
                }

                for sw in &stop_words {
                    if rank_words.contains(sw) {
                        score += 2;
                        if sw.len() <= 2 {
                            score += 10;
                        }
                    }
                }

                if xs.name.to_lowercase() == rank.name.to_lowercase() {
                    score += 20;
                }
                if rank.name.contains(&xs.id) {
                    score += 5;
                }

                if score > 0 {
                    let rank_id_num = parse_id(&rank.id_str);
                    let distance = (stop_id_num - rank_id_num).abs();

                    if score > best_score {
                        best_score = score;
                        best_id_match = rank.id_str.clone();
                        min_distance = distance;
                    } else if score == best_score {
                        if distance < min_distance {
                            best_id_match = rank.id_str.clone();
                            min_distance = distance;
                        }
                    }
                }
            }

            if !best_id_match.is_empty() {
                rank_ids = vec![best_id_match];
                linkage_method = format!("Smart Score (Best: {})", best_score);
            }
        }

        if !is_traced && rank_ids.len() > 1 {
            rank_ids = keep_one_recording(rank_ids, &xs.id, &mut ranks_map);
        }

        let final_has_pipes = rank_ids.iter().any(|rid| {
            ranks_map
                .get(rid)
                .map(|r| !r.pipes.is_empty())
                .unwrap_or(false)
        });

        let prefix = get_division_prefix(&xs.division_id);
        let mut final_name = xs.name.clone();

        if !prefix.is_empty() {
            let name_lower = final_name.to_lowercase();
            let prefix_lower = prefix.to_lowercase();

            if !name_lower.starts_with(&prefix_lower) {
                final_name = format!("{} {}", prefix, final_name);
            }
        }

        if !final_has_pipes {
            log::warn!(
                "-> WARNING: Stop '{}' (ID: {}, Div: {}) is Silent. (Method: {})",
                final_name,
                xs.id,
                xs.division_id,
                linkage_method
            );
        } else {
            log::info!(
                "-> SUCCESS: Stop '{}' (Div: {}) linked via [{}] to {} rank(s).",
                final_name,
                xs.division_id,
                linkage_method,
                rank_ids.len()
            );
        }

        stops_map.insert(
            xs.id.clone(),
            Stop {
                name: final_name,
                id_str: xs.id,
                rank_ids,
                division_id: prefix,
                manual_id: manual_of_division.get(&xs.division_id).cloned(),
                knob: knobs.find(&xs.switch_id),
                ..Default::default()
            },
        );
    }
    log::info!("--- Filtered {} stops ---", stops_filtered);

    let mut stops: Vec<Stop> = stops_map.into_values().collect();
    stops.sort_by_key(|s| s.id_str.parse::<u32>().unwrap_or(0));

    // Other recordings of the same pipes would only take up memory
    let played: HashSet<&String> = stops.iter().flat_map(|stop| &stop.rank_ids).collect();
    ranks_map.retain(|id, _| played.contains(id));

    organ.stops = stops;
    organ.ranks = ranks_map;
    organ.tremulants = read_tremulants(&xml_tremulants, &xml_switches, &organ.ranks);

    let mut links: HashMap<&str, Vec<&str>> = HashMap::new();
    for link in &xml_switch_linkages {
        if link.turns_on() {
            let destinations = links.entry(&link.source_id).or_default();
            destinations.push(&link.destination_id);
        }
    }
    let stages = xml_stage_switches.iter().map(|stage| Stage {
        control_id: &stage.control_id,
        value: &stage.value,
        switch_id: &stage.switch_id,
    });
    let stages: Vec<_> = stages.collect();
    let combinations = CombinationReader::new(
        &organ,
        &xml_combinations,
        &xml_combination_elements,
        &switch_of_stop,
        &links,
    );
    let crescendos = combinations.read_crescendos(&stages, &xml_controls);
    let fixed = combinations.read_fixed();
    // They have names instead of numbers on the console
    let first = organ.general_labels.len() + 1;
    let numbers = (first..).take(fixed.len());
    organ.general_labels.extend(numbers.map(|n| n.to_string()));
    organ.fixed_combinations = fixed;
    organ.crescendos = crescendos;

    log::debug!(
        "Final maps: {} stops, {} ranks.",
        organ.stops.len(),
        organ.ranks.len()
    );
    Ok(organ)
}

/// Returns the swell boxes and the indices of those that each rank is in. All pipes
/// of a rank are treated the same. A closed box also dulls the sound, which isn't
/// imitated.
fn read_enclosures<'a>(
    xml_enclosures: &[XmlEnclosure],
    xml_enclosure_pipes: &[XmlEnclosurePipe],
    rank_of_pipe: impl Fn(&str) -> Option<&'a str>,
) -> (Vec<Enclosure>, HashMap<String, BTreeSet<usize>>) {
    let mut enclosures: Vec<Enclosure> = xml_enclosures
        .iter()
        .map(|xml| Enclosure {
            name: xml.name.clone(),
            id_str: xml.id.clone(),
            min_level_percent: 100,
            is_added: false,
        })
        .collect();
    let mut enclosures_of_rank: HashMap<String, BTreeSet<usize>> = HashMap::new();
    for pipe in xml_enclosure_pipes {
        let index = enclosures
            .iter()
            .position(|enclosure| enclosure.id_str == pipe.enclosure_id);
        let (Some(index), Some(rank_id)) = (index, rank_of_pipe(&pipe.pipe_id)) else {
            continue;
        };
        let attenuation_db: f32 = pipe.closed_attenuation_db.trim().parse().unwrap_or(0.0);
        let closed_percent = 100.0 * 10f32.powf(-attenuation_db.abs() / 20.0);
        let enclosure = &mut enclosures[index];
        enclosure.min_level_percent = enclosure
            .min_level_percent
            .min(closed_percent.round() as u8);
        enclosures_of_rank
            .entry(rank_id.to_string())
            .or_default()
            .insert(index);
    }
    (enclosures, enclosures_of_rank)
}

/// Returns the key actions that a switch turns on or off. The rules of the other kinds
/// (bass, melody, silencing) aren't known well enough to play them.
fn read_couplers(
    key_actions: &[XmlKeyAction],
    manual_of_division: &HashMap<String, String>,
) -> Vec<Coupler> {
    let mut couplers = Vec::new();
    for action in key_actions {
        if action.condition_switch_id.is_empty() {
            continue;
        }
        let is_known = |code: &str| code.is_empty() || code == "1";
        if action.link_if_engaged == "N"
            || !is_known(&action.type_code)
            || !is_known(&action.effect_code)
        {
            log::warn!("Hauptwerk: Coupler '{}' isn't supported", action.name);
            continue;
        }
        let to_keyboard = action.dest_is_keyboard == "Y";
        let destination = if to_keyboard {
            Some(&action.dest_keyboard_id)
        } else {
            manual_of_division.get(&action.dest_division_id)
        };
        let Some(destination) = destination else {
            log::warn!("Hauptwerk: Coupler '{}' has no keyboard", action.name);
            continue;
        };
        // A coupled keyboard does all that it does when it is played
        let is_played = to_keyboard && *destination != action.source_keyboard_id;
        let key_shift = action.key_shift.trim().parse().unwrap_or(0);
        couplers.push(Coupler {
            name: action.name.clone(),
            // Key actions have no ID, and their order can change with an update of the organ
            id_str: format!(
                "{}-{}-{}-{}",
                action.source_keyboard_id, destination, key_shift, action.condition_switch_id
            ),
            manual_id: action.source_keyboard_id.clone(),
            destination_manual_id: destination.clone(),
            key_shift,
            couples_through: CoupleThrough {
                unison_intermanual: is_played,
                upward_intermanual: is_played,
                downward_intermanual: is_played,
                upward_intramanual: is_played,
                downward_intramanual: is_played,
            },
            first_midi_note: u8::try_from(action.first_midi_note).unwrap_or(0),
            key_count: usize::try_from(action.key_count).unwrap_or(128),
            control: SwitchLogic::Follows {
                function: SwitchFunction::And,
                switch_ids: vec![action.condition_switch_id.clone()],
            },
            ..Default::default()
        });
    }
    couplers
}

/// Follows the switch of a stop back to the knob that the player pulls.
struct KnobFinder<'a> {
    knobs: HashMap<&'a str, Knob>,
    /// What a switch or control depends on. Both have their own numbers.
    sources: HashMap<Source<'a>, Vec<Source<'a>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source<'a> {
    Switch(&'a str),
    Control(&'a str),
}

impl<'a> KnobFinder<'a> {
    fn new(
        switches: &'a [XmlSwitch],
        images: &'a [XmlImage],
        linkages: &'a [XmlSwitchLinkage],
        stage_switches: &'a [XmlStageSwitch],
        control_linkages: &'a [XmlControlLinkage],
    ) -> Self {
        let knob_of_image: HashMap<&str, Knob> = images
            .iter()
            .filter_map(|image| {
                let knob = Knob {
                    page: image.page.parse().ok()?,
                    x: image.x.parse().ok()?,
                    y: image.y.parse().ok()?,
                };
                Some((image.id.as_str(), knob))
            })
            .collect();
        let knobs = switches
            .iter()
            .filter(|switch| switch.clickable == "Y")
            .filter_map(|s| Some((s.id.as_str(), *knob_of_image.get(s.image_id.as_str())?)))
            .collect();

        let mut sources: HashMap<Source, Vec<Source>> = HashMap::new();
        let mut add = |to, from| sources.entry(to).or_default().push(from);
        for link in linkages {
            add(
                Source::Switch(&link.destination_id),
                Source::Switch(&link.source_id),
            );
        }
        for stage in stage_switches {
            add(
                Source::Switch(&stage.switch_id),
                Source::Control(&stage.control_id),
            );
        }
        for link in control_linkages {
            add(
                Source::Control(&link.destination_id),
                Source::Switch(&link.condition_id),
            );
        }
        Self { knobs, sources }
    }

    /// The nearest knob, as switches further away may act on many stops.
    fn find(&self, switch_id: &str) -> Option<Knob> {
        let mut seen = HashSet::new();
        let mut waiting = VecDeque::from([Source::Switch(switch_id)]);
        while let Some(source) = waiting.pop_front() {
            if !seen.insert(source) {
                continue;
            }
            if let Source::Switch(id) = source {
                if let Some(knob) = self.knobs.get(id) {
                    return Some(*knob);
                }
            }
            waiting.extend(self.sources.get(&source).into_iter().flatten());
        }
        None
    }
}

/// The format has no generals, only push buttons with names like "61. Piston A". The same
/// one for the hand and the foot counts once.
fn read_general_labels(switches: &[XmlSwitch]) -> Vec<String> {
    const WORDS: [&str; 6] = ["button", "piston", "general", "thumb", "toe", "foot"];
    let label_of = |switch: &XmlSwitch| {
        let number_end = switch.name.find(". ").map_or(0, |dot| dot + 2);
        let has_number = switch.name[..number_end].starts_with(|c: char| c.is_ascii_digit());
        let name = &switch.name[if has_number { number_end } else { 0 }..];
        let (words, label) = name.trim().rsplit_once(' ')?;
        let is_word = |word: &str| WORDS.contains(&word.to_lowercase().as_str());
        let is_letter = label.len() == 1 && label.starts_with(|c: char| c.is_ascii_uppercase());
        let is_label = is_letter || label.parse().is_ok_and(|n: u8| (1..=99).contains(&n));
        let is_push_button = switch.clickable == "Y" && switch.latching == "N";
        (is_push_button && is_label && words.split_whitespace().all(is_word))
            .then(|| label.to_string())
    };
    let mut labels: Vec<String> = switches.iter().filter_map(label_of).collect();
    // Numbers first, then letters
    labels.sort_by_key(|label| (label.parse::<u8>().unwrap_or(u8::MAX), label.clone()));
    labels.dedup();
    labels
}

/// Which ranks the same microphones have recorded, by the control that sets their volume.
fn find_microphone_groups(
    controls: &[XmlControl],
    linkages: &[XmlControlLinkage],
    double_linkages: &[XmlControlDoubleLinkage],
    layers: &[XmlLayer],
    pipes: &HashMap<String, &XmlPipe>,
    ranks_of_stops: &[Vec<&str>],
) -> HashMap<String, usize> {
    let mut sources: HashMap<&str, Vec<&str>> = HashMap::new();
    for link in linkages {
        let of_control = sources.entry(&link.destination_id).or_default();
        of_control.push(&link.source_id);
    }
    for link in double_linkages {
        let of_control = sources.entry(&link.destination_id).or_default();
        of_control.extend([&*link.first_id, &*link.second_id]);
    }
    let mut controls_of_rank: HashMap<&str, HashSet<&str>> = HashMap::new();
    for layer in layers.iter().filter(|l| !l.volume_control_id.is_empty()) {
        if let Some(pipe) = pipes.get(&layer.pipe_id) {
            let of_rank = controls_of_rank.entry(&pipe.rank_id).or_default();
            of_rank.insert(&layer.volume_control_id);
        }
    }
    find_groups(controls, &sources, &controls_of_rank, ranks_of_stops)
}

/// Pipes are often recorded in several places and with a real tremulant. Prefers the direct
/// sound without it.
fn score_recording(rank_name: &str) -> i32 {
    let name = rank_name.to_lowercase();
    let has_one_of = |words: &[&str]| words.iter().any(|word| name.contains(word));
    let mut score = 0;
    if has_one_of(&["front", "direct", "main", "dry"]) {
        score += 100;
    }
    if has_one_of(&["rear", "diffuse", "surround", "wet"]) {
        score -= 100;
    }
    if name.contains("trem") {
        score -= 20;
    }
    score
}
/// The keys of each stop that open the pipes of each rank, with the notes of the pipes.
type PlayedKeys<'a> = HashMap<&'a str, HashMap<&'a str, Vec<(u8, u8)>>>;

/// A pipe that a key of a stop opens only while a tremulant is on.
#[derive(Debug, PartialEq)]
struct ShakenPipe<'a> {
    stop_id: &'a str,
    key: u8,
    tremulant_id: &'a str,
    rank_id: &'a str,
    note: u8,
}

/// Switches that are on while one of these tremulants is on, with their IDs.
type TremulantSwitches<'a> = HashMap<&'a str, Vec<&'a str>>;

/// Finds the switches of the tremulants. The knob often moves a control, so that the recordings
/// fade into each other, and the control turns on the switch.
fn find_tremulant_switches<'a>(
    tremulants: &'a [XmlTremulant],
    switches: &[XmlSwitch],
    stage_switches: &'a [XmlStageSwitch],
    control_linkages: &'a [XmlControlLinkage],
) -> TremulantSwitches<'a> {
    let on_by_default = list_on_by_default(switches);
    let mut found = TremulantSwitches::new();
    for tremulant in tremulants {
        // What is normally on plays as if it had no tremulant
        if tremulant.switch_id.is_empty() || on_by_default.contains(&*tremulant.switch_id) {
            continue;
        }
        let links = control_linkages.iter();
        let controls: HashSet<&str> = links
            .filter(|link| link.condition_id == tremulant.switch_id)
            .map(|link| &*link.destination_id)
            .collect();
        let stages = stage_switches.iter();
        // The one for the pipes without tremulant follows the same knob
        let stages = stages.filter(|stage| {
            controls.contains(&*stage.control_id) && !on_by_default.contains(&*stage.switch_id)
        });
        let own = std::iter::once(&*tremulant.switch_id);
        for switch_id in own.chain(stages.map(|stage| &*stage.switch_id)) {
            let ids = found.entry(switch_id).or_default();
            if !ids.contains(&&*tremulant.id) {
                ids.push(&tremulant.id);
            }
        }
    }
    found
}

fn list_on_by_default(switches: &[XmlSwitch]) -> HashSet<&str> {
    let on_by_default = switches.iter().filter(|switch| switch.default_on == "Y");
    on_by_default.map(|switch| &*switch.id).collect()
}

/// Adds the switches that these turn on through others.
fn add_followers<'a>(
    tremulant_switches: &TremulantSwitches<'a>,
    switches: &[XmlSwitch],
    linkages: &'a [XmlSwitchLinkage],
) -> TremulantSwitches<'a> {
    let on_by_default = list_on_by_default(switches);
    let mut followers: HashMap<&str, Vec<&'a str>> = HashMap::new();
    for link in linkages {
        let is_follower = link.turns_on()
            && link.condition_id.is_empty()
            && !on_by_default.contains(&*link.destination_id);
        if is_follower {
            let of_switch = followers.entry(&link.source_id).or_default();
            of_switch.push(&link.destination_id);
        }
    }
    let mut found = tremulant_switches.clone();
    let to_pairs = |(switch, ids): (&&'a str, &Vec<&'a str>)| -> Vec<(&'a str, &'a str)> {
        ids.iter().map(|id| (*switch, *id)).collect()
    };
    let mut waiting: Vec<(&str, &str)> = found.iter().flat_map(to_pairs).collect();
    while let Some((switch_id, tremulant_id)) = waiting.pop() {
        for follower in followers.get(switch_id).into_iter().flatten() {
            let ids = found.entry(*follower).or_default();
            if !ids.contains(&tremulant_id) {
                ids.push(tremulant_id);
                waiting.push((*follower, tremulant_id));
            }
        }
    }
    found
}

/// How well a recording with tremulant fits a pipe, the lowest is the best.
type Fit = (bool, i32, u32);

/// Gives pipes the recording that the same key of their stop plays while a tremulant is on.
fn add_tremulant_recordings(
    played: &PlayedKeys,
    shaken: &[ShakenPipe],
    ranks: &mut HashMap<String, Rank>,
) {
    let place_of = |rank: &Rank| score_recording(&rank.name.to_lowercase().replace("trem", ""));
    let mut candidates: HashMap<(&str, u8), Vec<(Fit, &ShakenPipe)>> = HashMap::new();
    for recording in shaken {
        let shaken_rank = ranks.get(recording.rank_id);
        let has_sample = |rank: &&Rank| rank.pipes.contains_key(&recording.note);
        let Some(shaken_rank) = shaken_rank.filter(has_sample) else {
            continue;
        };
        let number = recording.rank_id.parse().unwrap_or(u32::MAX);
        for (rank_id, notes) in played.get(recording.stop_id).into_iter().flatten() {
            let rank = ranks.get(*rank_id);
            let Some(rank) = rank.filter(|rank| rank.microphone == shaken_rank.microphone) else {
                continue;
            };
            let of_key = notes.iter().filter(|(key, _)| *key == recording.key);
            let of_key: BTreeSet<u8> = of_key.map(|(_, note)| *note).collect();
            // Without known microphones, the names tell which recordings belong together
            let distance = (place_of(rank) - place_of(shaken_rank)).abs();
            for note in &of_key {
                let is_other_note = *note != recording.note;
                // A key with several pipes has a recording of each
                if !is_other_note || of_key.len() == 1 {
                    let of_pipe = candidates.entry((*rank_id, *note)).or_default();
                    of_pipe.push(((is_other_note, distance, number), recording));
                }
            }
        }
    }
    for ((rank_id, note), of_pipe) in candidates {
        let Some((_, best)) = of_pipe.iter().min_by_key(|(fit, r)| (*fit, r.note)) else {
            continue;
        };
        let same = of_pipe.iter().map(|(_, recording)| recording);
        let same = same.filter(|r| r.rank_id == best.rank_id && r.note == best.note);
        let tremulant_ids: BTreeSet<&str> = same.map(|r| r.tremulant_id).collect();
        let recording = ranks
            .get(best.rank_id)
            .and_then(|r| r.pipes.get(&best.note));
        let recording = recording.map(|pipe| to_recording(pipe, &tremulant_ids));
        let pipe = ranks.get_mut(rank_id).and_then(|r| r.pipes.get_mut(&note));
        if let (Some(pipe), Some(recording)) = (pipe, recording) {
            pipe.with_tremulant = Some(recording);
        }
    }
}

fn to_recording<'a>(
    pipe: &Pipe,
    tremulant_ids: impl IntoIterator<Item = &'a &'a str>,
) -> Box<TremulantRecording> {
    Box::new(TremulantRecording {
        tremulant_ids: tremulant_ids.into_iter().map(|id| id.to_string()).collect(),
        pipe: pipe.clone(),
    })
}

/// Returns the tremulants that pipes were recorded with. Calculated ones aren't supported.
fn read_tremulants(
    tremulants: &[XmlTremulant],
    switches: &[XmlSwitch],
    ranks: &HashMap<String, Rank>,
) -> HashMap<String, Tremulant> {
    let mut ranks_of: HashMap<&str, HashSet<String>> = HashMap::new();
    for rank in ranks.values() {
        let pipes = rank.pipes.values();
        for recording in pipes.filter_map(|pipe| pipe.with_tremulant.as_ref()) {
            for id in &recording.tremulant_ids {
                let of_tremulant = ranks_of.entry(id).or_default();
                of_tremulant.insert(rank.id_str.clone());
            }
        }
    }
    let to_tremulant = |tremulant: &XmlTremulant| {
        let recorded_rank_ids = ranks_of.remove(&*tremulant.id)?;
        let knob = switches.iter().find(|s| s.id == tremulant.switch_id);
        let name = knob.map(|knob| strip_number(&knob.name));
        let name = name.filter(|name| !name.is_empty());
        let frequency = tremulant.frequency.trim().parse::<f32>().unwrap_or(0.0);
        let tremulant = Tremulant {
            name: name.unwrap_or(strip_number(&tremulant.name)).to_string(),
            id_str: tremulant.id.clone(),
            period: if frequency > 0.0 {
                1000.0 / frequency
            } else {
                0.0
            },
            switch_ids: vec![tremulant.switch_id.clone()],
            recorded_rank_ids,
            ..Default::default()
        };
        Some((tremulant.id_str.clone(), tremulant))
    };
    tremulants.iter().filter_map(to_tremulant).collect()
}

/// The keys of each stop with the notes of the pipes that they play, by stop and rank. Found
/// through the switches of the pipes.
fn find_played_keys<'a>(
    stops: &'a [XmlStop],
    pipes: &'a [XmlPipe],
    linkages: &'a [XmlSwitchLinkage],
    division_inputs: &'a [XmlDivisionInput],
    switches: &'a [XmlSwitch],
    tremulant_switches: TremulantSwitches<'a>,
) -> (PlayedKeys<'a>, Vec<ShakenPipe<'a>>) {
    let mut pallets = Pallets {
        tremulants: tremulant_switches,
        ..Default::default()
    };
    for link in linkages {
        if link.turns_on() {
            let is_needed = !link.condition_id.is_empty() && link.condition_if_engaged != "N";
            let links = pallets.links.entry(&link.destination_id).or_default();
            links.push(Link {
                source: &link.source_id,
                condition: is_needed.then_some(&*link.condition_id),
            });
        }
    }
    for stop in stops.iter().filter(|stop| !stop.switch_id.is_empty()) {
        let of_switch = pallets.stops.entry(&stop.switch_id).or_default();
        of_switch.push((&stop.id, &stop.division_id));
    }
    for key in division_inputs {
        let of_switch = pallets.keys.entry(&key.switch_id).or_default();
        of_switch.push((&key.division_id, key.midi_note));
    }
    pallets.always_on = list_on_by_default(switches);

    let mut search = pallets.search();
    let mut played: PlayedKeys = HashMap::new();
    let mut shaken = Vec::new();
    let mut players_of: HashMap<&str, _> = HashMap::new();
    for pipe in pipes.iter().filter(|pipe| !pipe.pallet_id.is_empty()) {
        let (players, with_tremulant) = players_of.entry(&pipe.pallet_id).or_insert_with(|| {
            let players = search.find_players(&pipe.pallet_id);
            (players, search.find_tremulant_players(&pipe.pallet_id))
        });
        let to_shaken = |((stop_id, key), tremulant_id): &((&'a str, u8), &'a str)| ShakenPipe {
            stop_id: *stop_id,
            key: *key,
            tremulant_id: *tremulant_id,
            rank_id: &pipe.rank_id,
            note: pipe.midi_note,
        };
        shaken.extend(with_tremulant.iter().map(to_shaken));
        for (stop_id, key) in players {
            let ranks = played.entry(stop_id).or_default();
            let notes = ranks.entry(&pipe.rank_id).or_default();
            notes.push((*key, pipe.midi_note));
        }
    }
    (played, shaken)
}

/// Returns the ranks that the organ names for each stop. A stop that plays only some of the pipes,
/// or plays them with other keys, gets a rank of its own with them.
fn link_ranks(
    stop_ranks: &[XmlStopRank],
    tremulant_switches: &TremulantSwitches,
    ranks: &mut HashMap<String, Rank>,
) -> HashMap<String, Vec<String>> {
    let mut ranks_of_stop: HashMap<String, Vec<String>> = HashMap::new();
    for stop_rank in stop_ranks {
        let ids = ranks_of_stop.entry(stop_rank.stop_id.clone()).or_default();
        let mut id = stop_rank.rank_id.clone();
        if let Some(rank) = ranks.get(&id) {
            let note_of_key = stop_rank.map_keys(rank);
            // Other stops can play the same rank without the tremulant
            let tremulant_ids = tremulant_switches.get(&*stop_rank.alternate_switch_id);
            let alternate = ranks.get(&stop_rank.alternate_rank_id);
            let with_tremulant = tremulant_ids.zip(alternate);
            if with_tremulant.is_some() || !rank.is_whole(&note_of_key) {
                id = format!("{} for stop {}, {}", id, stop_rank.stop_id, ids.len() + 1);
                let mut borrowed = rank.borrow_pipes(id.clone(), &note_of_key);
                if let Some((tremulant_ids, alternate)) = with_tremulant {
                    for (key, pipe) in &mut borrowed.pipes {
                        let recording = alternate.pipes.get(&note_of_key[key]);
                        pipe.with_tremulant = recording.map(|r| to_recording(r, tremulant_ids));
                    }
                }
                ranks.insert(id.clone(), borrowed);
            }
        }
        ids.push(id);
    }
    ranks_of_stop
}

/// Keeps the best recording for each key. Ranks that are played by the same keys are usually
/// recordings of the same pipes from other places.
fn keep_one_recording(
    mut rank_ids: Vec<String>,
    stop_id: &str,
    ranks: &mut HashMap<String, Rank>,
) -> Vec<String> {
    let name_of = |id: &String| ranks.get(id).map(|rank| rank.name.as_str());
    let score_of = |id: &String| name_of(id).map_or(-9999, score_recording);
    rank_ids.sort_by_key(|id| std::cmp::Reverse(score_of(id)));

    let mut covered: HashSet<u8> = HashSet::new();
    let mut kept = Vec::new();
    for mut id in rank_ids {
        let Some(rank) = ranks.get(&id) else {
            continue;
        };
        let keys = rank.pipes.keys().filter(|key| !covered.contains(key));
        let note_of_key: BTreeMap<u8, u8> = keys.map(|key| (*key, *key)).collect();
        if note_of_key.is_empty() {
            continue;
        }
        covered.extend(note_of_key.keys());
        if !rank.is_whole(&note_of_key) {
            id = format!("{} for other keys of stop {}", id, stop_id);
            let rest = rank.borrow_pipes(id.clone(), &note_of_key);
            ranks.insert(id.clone(), rest);
        }
        kept.push(id);
    }
    kept
}

/// Chooses the ranks of the stops. A stop that borrows pipes of another one gets a rank of its
/// own with them.
fn choose_ranks(
    stops: &[XmlStop],
    played: &PlayedKeys,
    ranks: &mut HashMap<String, Rank>,
) -> HashMap<String, Vec<String>> {
    let found: HashSet<&str> = played.values().flat_map(|r| r.keys().copied()).collect();
    let mut ranks_of_stop = HashMap::new();
    for stop in stops {
        let Some(of_stop) = played.get(&*stop.id) else {
            // Its switches lead nowhere, but the organ can still name its rank
            let main_rank = ranks.get(&stop.main_rank_id);
            let has_pipes = main_rank.is_some_and(|rank| !rank.pipes.is_empty());
            if has_pipes && !played.is_empty() && !found.contains(&*stop.main_rank_id) {
                ranks_of_stop.insert(stop.id.clone(), vec![stop.main_rank_id.clone()]);
            }
            continue;
        };
        // One recording of each pipe and place. Others only fill in for keys that it has no
        // samples for.
        let mut candidates: Vec<&Rank> = of_stop.keys().filter_map(|id| ranks.get(*id)).collect();
        candidates.sort_by_key(|rank| {
            let is_main = rank.id_str == stop.main_rank_id;
            let number = rank.id_str.parse::<u32>().unwrap_or(u32::MAX);
            std::cmp::Reverse((
                is_main,
                score_recording(&rank.name),
                std::cmp::Reverse(number),
            ))
        });
        // Without a place it could be another recording of any of them
        let has_places = candidates.iter().all(|rank| rank.microphone.is_some());
        let mut covered_by: HashMap<Option<usize>, HashSet<u8>> = HashMap::new();
        let mut ids: Vec<String> = Vec::new();
        let mut borrowed: Vec<Rank> = Vec::new();
        for rank in candidates {
            let place = rank.microphone.filter(|_| has_places);
            let covered = covered_by.entry(place).or_default();
            let mut notes = of_stop[&*rank.id_str].clone();
            notes.retain(|(key, note)| !covered.contains(key) && rank.pipes.contains_key(note));
            covered.extend(notes.iter().map(|(key, _)| *key));
            let lists = split_by_key(&notes);
            if lists.len() == 1 && rank.is_whole(&lists[0]) {
                ids.push(rank.id_str.clone());
                continue;
            }
            for (number, notes) in lists.iter().enumerate() {
                let id = format!("{} for stop {}, {}", rank.id_str, stop.id, number + 1);
                ids.push(id.clone());
                borrowed.push(rank.borrow_pipes(id, notes));
            }
        }
        ranks_of_stop.insert(stop.id.clone(), ids);
        ranks.extend(borrowed.into_iter().map(|rank| (rank.id_str.clone(), rank)));
    }
    ranks_of_stop
}

/// Returns the playable keyboards, the pedal first, and the keyboard of each division.
fn read_manuals(
    keyboards: Vec<XmlKeyboard>,
    key_actions: &[XmlKeyAction],
    is_pedal_division: impl Fn(&str) -> bool,
) -> (Vec<Manual>, HashMap<String, String>) {
    let mut manuals = Vec::new();
    let mut manual_of_division: HashMap<String, String> = HashMap::new();
    let mut hints = Vec::new();

    for keyboard in keyboards {
        if keyboard.accessible_for_input == "N" {
            continue;
        }
        let actions: Vec<_> = key_actions
            .iter()
            .filter(|a| {
                a.source_keyboard_id == keyboard.id
                    && a.dest_is_keyboard != "Y"
                    && a.condition_switch_id.is_empty()
                    && !a.dest_division_id.is_empty()
            })
            .collect();
        for action in &actions {
            manual_of_division
                .entry(action.dest_division_id.clone())
                .or_insert_with(|| keyboard.id.clone());
        }

        let own_division = actions
            .first()
            .map_or(&keyboard.primary_division_id, |a| &a.dest_division_id);
        manuals.push(Manual {
            is_pedal: keyboard.assignment_code == "1" || is_pedal_division(own_division),
            first_midi_note: actions
                .first()
                .and_then(|a| u8::try_from(a.first_midi_note).ok())
                .unwrap_or(36),
            key_count: actions
                .first()
                .and_then(|a| usize::try_from(a.key_count).ok())
                .unwrap_or(0),
            name: keyboard.name,
            id_str: keyboard.id.clone(),
            ..Default::default()
        });
        hints.push((keyboard.primary_division_id, keyboard.id));
    }

    // What the keys really play counts more than the hint
    for (division_id, keyboard_id) in hints {
        if !division_id.is_empty() {
            manual_of_division.entry(division_id).or_insert(keyboard_id);
        }
    }

    manuals.sort_by_key(|m| (!m.is_pedal, m.id_str.parse::<u32>().unwrap_or(u32::MAX)));
    (manuals, manual_of_division)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files_with_invalid_characters() {
        let path = std::env::temp_dir().join(format!("rusty-pipes-xml-{}", std::process::id()));
        fs::write(&path, b"<Stop><Name>Holzfl\xf6te</Name></Stop><Stop/>").unwrap();
        let xml = read_xml(&path);
        fs::remove_file(&path).unwrap();
        let mut reader = Reader::from_str(xml.as_ref().unwrap());
        let mut stops = 0;
        loop {
            match reader.read_event().unwrap() {
                Event::Eof => break,
                Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "Stop" => stops += 1,
                _ => {}
            }
        }
        assert_eq!(stops, 2);
    }

    fn parse_keyboard(id: u8, name: &str, fields: &str) -> XmlKeyboard {
        parse_element(&format!(
            "<Keyboard><KeyboardID>{id}</KeyboardID><Name>{name}</Name>{fields}</Keyboard>"
        ))
    }

    fn parse_key_action(keyboard: u8, division: u8, fields: &str) -> XmlKeyAction {
        parse_element(&format!(
            "<KeyAction><SourceKeyboardID>{keyboard}</SourceKeyboardID>\
             <DestDivisionID>{division}</DestDivisionID>{fields}</KeyAction>"
        ))
    }

    #[test]
    fn reads_keyboards_and_their_divisions() {
        let keyboards = vec![
            parse_keyboard(1, "Great", ""),
            parse_keyboard(2, "Swell", ""),
            parse_keyboard(3, "Pedal", "<AccessibleForInput>Y</AccessibleForInput>"),
            parse_keyboard(4, "Internal", "<AccessibleForInput>N</AccessibleForInput>"),
        ];
        let key_actions = [
            parse_key_action(1, 20, "<ConditionSwitchID>145</ConditionSwitchID>"),
            parse_key_action(1, 10, "<ConditionSwitchID/><NumberOfKeys>61</NumberOfKeys>"),
            parse_key_action(2, 20, ""),
            parse_key_action(3, 30, "<NumberOfKeys>32</NumberOfKeys>"),
            parse_key_action(4, 40, ""),
        ];
        let (manuals, manual_of_division) = read_manuals(keyboards, &key_actions, |id| id == "30");

        let summary: Vec<_> = manuals
            .iter()
            .map(|m| (m.name.as_str(), m.is_pedal, m.key_count))
            .collect();
        assert_eq!(
            summary,
            [
                ("Pedal", true, 32),
                ("Great", false, 61),
                ("Swell", false, 0)
            ]
        );
        // The coupler from Great to division 20 doesn't make it a division of Great
        assert_eq!(manual_of_division["20"], "2");
        assert_eq!(manual_of_division["10"], "1");
        assert!(!manual_of_division.contains_key("40"));
    }

    #[test]
    fn traces_pipes_to_stops_and_borrows_them() {
        let link = |from: &str, to: &str, condition: &str, if_engaged: &str| -> XmlSwitchLinkage {
            parse_element(&format!(
                "<SwitchLinkage><SourceSwitchID>{from}</SourceSwitchID>\
                 <DestSwitchID>{to}</DestSwitchID><ConditionSwitchID>{condition}</ConditionSwitchID>\
                 <ConditionSwitchLinkIfEngaged>{if_engaged}</ConditionSwitchLinkIfEngaged>\
                 </SwitchLinkage>"
            ))
        };
        let stop = |id: u8, name: &str| -> XmlStop {
            parse_element(&format!(
                "<Stop><StopID>{id}</StopID><Name>{name}</Name><DivisionID>1</DivisionID>\
                 <ControllingSwitchID>stop {id}</ControllingSwitchID></Stop>"
            ))
        };
        let pipe = |rank: u8, note: u8| -> XmlPipe {
            parse_element(&format!(
                "<Pipe><PipeID>{rank}{note}</PipeID><RankID>{rank}</RankID>\
                 <NormalMIDINoteNumber>{note}</NormalMIDINoteNumber>\
                 <ControllingPalletSwitchID>pallet {note}</ControllingPalletSwitchID></Pipe>"
            ))
        };
        let key = |note: u8| -> XmlDivisionInput {
            parse_element(&format!(
                "<DivisionInput><DivisionID>1</DivisionID><SwitchID>key {note}</SwitchID>\
                 <NormalMIDINoteNumber>{note}</NormalMIDINoteNumber></DivisionInput>"
            ))
        };
        let rank = |id: &str, name: &str| {
            let to_pipe = |note| {
                let pipe = Pipe {
                    attack_sample_path: format!("{id} {note}").into(),
                    ..Pipe::new_test(note)
                };
                (note, pipe)
            };
            let rank = Rank {
                name: name.into(),
                id_str: id.into(),
                pipes: [36, 48].map(to_pipe).into(),
                ..Default::default()
            };
            (id.to_string(), rank)
        };
        let mut ranks = HashMap::from([rank("5", "Violon (rear)"), rank("6", "Violon (front)")]);
        let links = [
            link("key 36", "pallet 36", "stop 1", "Y"),
            // The pipe of the second octave is only closed by something else
            link("route 48", "pallet 48", "120", "N"),
            link("key 48", "route 48", "stop 1", "Y"),
            link("key 36", "route 48", "stop 2", "Y"),
        ];
        let stops = [
            stop(1, "Violon 16'"),
            stop(2, "Cello 8'"),
            stop(3, "Posaune 16'"),
        ];
        let pipes = [pipe(5, 36), pipe(5, 48), pipe(6, 36), pipe(6, 48)];
        let keys = [key(36), key(48)];
        let (played, _) = find_played_keys(&stops, &pipes, &links, &keys, &[], HashMap::new());
        let traced = choose_ranks(&stops, &played, &mut ranks);

        assert_eq!(traced["1"], ["6"]);
        assert!(!traced.contains_key("3"));
        let cello = &ranks[&traced["2"][0]];
        assert_eq!(cello.pipes.len(), 1);
        assert_eq!(cello.pipes[&36].attack_sample_path, Path::new("6 48"));

        // The rear recording fills in for a missing sample of the front one
        ranks.get_mut("6").unwrap().pipes.remove(&48);
        let traced = choose_ranks(&stops, &played, &mut ranks);
        let paths = |stop: &str, key: u8| -> Vec<&Path> {
            let pipes = traced[stop]
                .iter()
                .filter_map(|id| ranks[id].pipes.get(&key));
            pipes.map(|pipe| &*pipe.attack_sample_path).collect()
        };
        assert_eq!(paths("1", 36), [Path::new("6 36")]);
        assert_eq!(paths("1", 48), [Path::new("5 48")]);
        assert_eq!(paths("2", 36), [Path::new("5 48")]);
    }

    fn tremulants() -> [XmlTremulant; 1] {
        [parse_element(
            "<Tremulant><TremulantID>1</TremulantID><Name>1. Tremulant</Name>\
             <ControllingSwitchID>knob</ControllingSwitchID>\
             <FrequencyWhenEngagedHz>4</FrequencyWhenEngagedHz></Tremulant>",
        )]
    }

    fn rank_with_pipes(id: &str, notes: &[u8], microphone: Option<usize>) -> (String, Rank) {
        let to_pipe = |note: &u8| {
            let pipe = Pipe {
                attack_sample_path: format!("{id} {note}").into(),
                ..Pipe::new_test(*note)
            };
            (*note, pipe)
        };
        let rank = Rank {
            id_str: id.into(),
            pipes: notes.iter().map(to_pipe).collect(),
            microphone,
            ..Default::default()
        };
        (id.to_string(), rank)
    }

    fn recording_of(rank: &Rank, note: u8) -> Option<&Path> {
        let recording = rank.pipes[&note].with_tremulant.as_ref()?;
        assert_eq!(recording.tremulant_ids, ["1"]);
        Some(&recording.pipe.attack_sample_path)
    }

    #[test]
    fn finds_the_recordings_behind_the_knob_of_a_tremulant() {
        let switch = |id: &str, name: &str, default_on: &str| -> XmlSwitch {
            parse_element(&format!(
                "<Switch><SwitchID>{id}</SwitchID><Name>{name}</Name>\
                 <DefaultToEngaged>{default_on}</DefaultToEngaged></Switch>"
            ))
        };
        let stage = |control: &str, switch: &str| -> XmlStageSwitch {
            parse_element(&format!(
                "<Stage><ContinuousControlID>{control}</ContinuousControlID>\
                 <ControlledSwitchID>{switch}</ControlledSwitchID></Stage>"
            ))
        };
        let control_link = |to: &str| -> XmlControlLinkage {
            parse_element(&format!(
                "<Link><SourceControlID>full</SourceControlID><DestControlID>{to}</DestControlID>\
                 <ConditionSwitchID>knob</ConditionSwitchID></Link>"
            ))
        };
        let link = |from: &str, to: &str, condition: &str| -> XmlSwitchLinkage {
            parse_element(&format!(
                "<SwitchLinkage><SourceSwitchID>{from}</SourceSwitchID>\
                 <DestSwitchID>{to}</DestSwitchID>\
                 <ConditionSwitchID>{condition}</ConditionSwitchID></SwitchLinkage>"
            ))
        };
        let pipe = |rank: &str, note: u8, pallet: &str| -> XmlPipe {
            parse_element(&format!(
                "<Pipe><PipeID>{rank}{note}</PipeID><RankID>{rank}</RankID>\
                 <NormalMIDINoteNumber>{note}</NormalMIDINoteNumber>\
                 <ControllingPalletSwitchID>{pallet} {note}</ControllingPalletSwitchID></Pipe>"
            ))
        };
        let key = |note: u8| -> XmlDivisionInput {
            parse_element(&format!(
                "<DivisionInput><DivisionID>1</DivisionID><SwitchID>key {note}</SwitchID>\
                 <NormalMIDINoteNumber>{note}</NormalMIDINoteNumber></DivisionInput>"
            ))
        };
        let tremulants = tremulants();
        let switches = [
            switch("knob", "110. Tremolo II", "N"),
            switch("shaking", "", "N"),
            switch("still", "", "Y"),
        ];
        let stages = [stage("trem", "shaking"), stage("normal", "still")];
        let control_links = [control_link("trem"), control_link("normal")];
        let found = find_tremulant_switches(&tremulants, &switches, &stages, &control_links);
        let expected = [("knob", vec!["1"]), ("shaking", vec!["1"])];
        assert_eq!(found, HashMap::from(expected));

        let stops: [XmlStop; 1] = [parse_element(
            "<Stop><StopID>1</StopID><Name>Oboe 8'</Name><DivisionID>1</DivisionID>\
             <ControllingSwitchID>stop</ControllingSwitchID></Stop>",
        )];
        let links = [
            link("key 36", "route 36", "stop"),
            link("key 48", "route 48", "stop"),
            link("route 36", "pallet 36", "still"),
            link("route 48", "pallet 48", "still"),
            link("route 48", "trem pallet 48", "shaking"),
        ];
        let pipes = [
            pipe("close", 36, "pallet"),
            pipe("close", 48, "pallet"),
            pipe("rear", 48, "pallet"),
            pipe("close trem", 48, "trem pallet"),
            pipe("rear trem", 48, "trem pallet"),
        ];
        let keys = [key(36), key(48)];
        let (played, shaken) = find_played_keys(&stops, &pipes, &links, &keys, &switches, found);
        let mut ranks = HashMap::from([
            rank_with_pipes("close", &[36, 48], Some(0)),
            rank_with_pipes("rear", &[48], Some(1)),
            rank_with_pipes("close trem", &[48], Some(0)),
            rank_with_pipes("rear trem", &[48], Some(1)),
        ]);
        add_tremulant_recordings(&played, &shaken, &mut ranks);
        assert_eq!(recording_of(&ranks["close"], 36), None);
        assert_eq!(
            recording_of(&ranks["close"], 48),
            Some(Path::new("close trem 48"))
        );
        assert_eq!(
            recording_of(&ranks["rear"], 48),
            Some(Path::new("rear trem 48"))
        );
        let mut chosen = choose_ranks(&stops, &played, &mut ranks)
            .remove("1")
            .unwrap();
        chosen.sort();
        assert_eq!(chosen, ["close", "rear"]);

        let tremulants = read_tremulants(&tremulants, &switches, &ranks);
        assert_eq!(tremulants["1"].name, "Tremolo II");
        assert_eq!(tremulants["1"].period, 250.0);
        let recorded = HashSet::from(["close".to_string(), "rear".to_string()]);
        assert_eq!(tremulants["1"].recorded_rank_ids, recorded);
        ranks.retain(|id, _| id.ends_with("trem"));
        assert!(read_tremulants(&self::tremulants(), &switches, &ranks).is_empty());
    }

    #[test]
    fn plays_the_alternate_rank_only_for_the_stop_that_names_it() {
        let stop_rank = |stop: u8, switch: &str| -> XmlStopRank {
            parse_element(&format!(
                "<StopRank><StopID>{stop}</StopID><RankID>2</RankID>\
                 <SwitchIDToSwitchToAlternateRank>{switch}</SwitchIDToSwitchToAlternateRank>\
                 <AlternateRankID>3</AlternateRankID></StopRank>"
            ))
        };
        let tremulants = tremulants();
        let linkages = [parse_element(
            "<SwitchLinkage><SourceSwitchID>knob</SourceSwitchID>\
             <DestSwitchID>follower</DestSwitchID></SwitchLinkage>",
        )];
        let switches = find_tremulant_switches(&tremulants, &[], &[], &[]);
        let switches = add_followers(&switches, &[], &linkages);
        let mut ranks = HashMap::from([
            rank_with_pipes("2", &[36, 48], None),
            rank_with_pipes("3", &[48], None),
        ]);
        let stop_ranks = [
            stop_rank(1, "follower"),
            stop_rank(2, "something else"),
            stop_rank(3, "knob"),
        ];
        let linked = link_ranks(&stop_ranks, &switches, &mut ranks);
        assert_eq!(linked["2"], ["2"]);
        assert_eq!(recording_of(&ranks["2"], 48), None);
        for stop in ["1", "3"] {
            let rank = &ranks[&linked[stop][0]];
            assert_eq!(recording_of(rank, 36), None);
            assert_eq!(recording_of(rank, 48), Some(Path::new("3 48")));
            assert_eq!(rank.pipes[&48].id, ranks["2"].pipes[&48].id);
        }
    }

    #[test]
    fn a_tremulant_that_is_normally_on_changes_nothing() {
        let switches: [XmlSwitch; 1] = [parse_element(
            "<Switch><SwitchID>knob</SwitchID><DefaultToEngaged>Y</DefaultToEngaged></Switch>",
        )];
        let tremulants = tremulants();
        assert!(find_tremulant_switches(&tremulants, &switches, &[], &[]).is_empty());
    }

    #[test]
    fn gives_each_pipe_the_recording_that_fits_it_best() {
        let named = |id: &str, name: &str, notes: &[u8]| {
            let (id, rank) = rank_with_pipes(id, notes, None);
            let name = name.to_string();
            (id, Rank { name, ..rank })
        };
        let mut ranks = HashMap::from([
            named("1", "Oboe front", &[36, 43]),
            named("2", "Oboe rear", &[36, 43]),
            named("3", "Oboe rear tremmed", &[36, 43]),
            named("4", "Oboe front tremmed", &[36, 43]),
        ]);
        // A key that plays two pipes of the rank
        let notes = vec![(36, 36), (36, 43)];
        let of_stop = HashMap::from([("1", notes.clone()), ("2", notes)]);
        let played = HashMap::from([("stop", of_stop)]);
        let mut shaken = Vec::new();
        for (rank_id, note) in [("3", 43), ("3", 36), ("4", 43), ("4", 36)] {
            for tremulant_id in ["2", "1"] {
                shaken.push(ShakenPipe {
                    stop_id: "stop",
                    key: 36,
                    tremulant_id,
                    rank_id,
                    note,
                });
            }
        }
        add_tremulant_recordings(&played, &shaken, &mut ranks);
        for (rank_id, from) in [("1", "4"), ("2", "3")] {
            for note in [36, 43] {
                let recording = ranks[rank_id].pipes[&note].with_tremulant.as_ref().unwrap();
                assert_eq!(recording.tremulant_ids, ["1", "2"]);
                let path = format!("{from} {note}");
                assert_eq!(recording.pipe.attack_sample_path, Path::new(&path));
            }
        }
    }

    #[test]
    fn knows_the_pedalboard_by_its_code() {
        let code = |n: u8| {
            format!("<DefaultInputOutputKeyboardAsgnCode>{n}</DefaultInputOutputKeyboardAsgnCode>")
        };
        let keyboards = vec![
            parse_keyboard(1, "I Manual", &code(2)),
            parse_keyboard(2, "Ped", &code(1)),
        ];
        let (manuals, _) = read_manuals(keyboards, &[], |_| false);
        let summary = manuals.iter().map(|m| (m.name.as_str(), m.is_pedal));
        assert!(summary.eq([("Ped", true), ("I Manual", false)]));
    }

    #[test]
    fn finds_generals_among_the_push_buttons() {
        let switch = |name: &str, latching: &str| -> XmlSwitch {
            parse_element(&format!(
                "<Switch><Name>{name}</Name><Latching>{latching}</Latching>\
                 <Clickable>Y</Clickable></Switch>"
            ))
        };
        let mut switches: Vec<_> = [
            "61. Piston B",
            "62. Piston A",
            "53. Piston III/P",
            "59. Piston Previous",
            "69. Button Setter",
            "77. Button A",
            "70. Button 10",
            "71. Button 2",
            "General 3",
            "Hauptwerk 4",
            "5",
        ]
        .map(|name| switch(name, "N"))
        .into();
        switches.push(switch("Button C", "Y"));
        assert_eq!(read_general_labels(&switches), ["2", "3", "10", "A", "B"]);
    }

    #[test]
    fn reads_swell_boxes() {
        let enclosures = [XmlEnclosure {
            id: "1".into(),
            name: "Swell".into(),
        }];
        let pipes = ["11", "12", "99"].map(|pipe_id| XmlEnclosurePipe {
            enclosure_id: "1".into(),
            pipe_id: pipe_id.into(),
            closed_attenuation_db: "8".into(),
        });
        let (enclosures, of_rank) = read_enclosures(&enclosures, &pipes, |pipe_id| {
            pipe_id.starts_with('1').then_some("rank")
        });
        assert_eq!(enclosures[0].min_level_percent, 40);
        assert_eq!(
            of_rank,
            HashMap::from([("rank".to_string(), BTreeSet::from([0]))])
        );
    }

    #[test]
    fn reads_couplers() {
        let switch = "<ConditionSwitchID>145</ConditionSwitchID>";
        let octave = format!("{switch}<MIDINoteNumberIncrement>12</MIDINoteNumberIncrement>");
        let inverted =
            format!("{switch}<ConditionSwitchLinkIfEngaged>N</ConditionSwitchLinkIfEngaged>");
        let key_actions = [
            parse_key_action(1, 10, ""),
            parse_key_action(1, 20, &format!("{switch}<NumberOfKeys>61</NumberOfKeys>")),
            parse_key_action(2, 20, &octave),
            parse_key_action(2, 10, &inverted),
            parse_key_action(2, 99, switch),
        ];
        let manual_of_division =
            HashMap::from([("10", "1"), ("20", "2")].map(|(d, m)| (d.to_string(), m.to_string())));
        let summary: Vec<_> = read_couplers(&key_actions, &manual_of_division)
            .into_iter()
            .map(|c| (c.id_str, c.key_shift, c.key_count))
            .collect();
        assert_eq!(
            summary,
            [
                ("1-2-0-145".to_string(), 0, 61),
                ("2-2-12-145".to_string(), 12, 128)
            ]
        );
    }

    #[test]
    fn uses_the_division_hint_without_key_actions() {
        let hint = "<Hint_PrimaryAssociatedDivisionID>7</Hint_PrimaryAssociatedDivisionID>";
        let (manuals, manual_of_division) =
            read_manuals(vec![parse_keyboard(1, "", hint)], &[], |_| false);
        assert_eq!(manuals.len(), 1);
        assert_eq!(manual_of_division["7"], "1");
    }

    /// Runs an element through the same capture-then-deserialize steps as the loader.
    fn parse_element<T: for<'de> Deserialize<'de>>(xml: &str) -> T {
        let mut reader = Reader::from_reader(xml.as_bytes());
        let mut buf = Vec::new();
        let Event::Start(start) = reader.read_event_into(&mut buf).unwrap() else {
            panic!("expected a start tag");
        };
        let raw = read_element_raw(&mut reader, &start, start.name().as_ref()).unwrap();
        parse_snippet(&raw).unwrap()
    }

    fn parse_stop_name(name: &str) -> String {
        let xml = format!("<Stop><StopID>2</StopID><Name>{name}</Name></Stop>");
        parse_element::<XmlStop>(&xml).name
    }

    fn parse_release_time(field: &str) -> i64 {
        let xml = format!(
            "<Pipe_SoundEngine01_ReleaseSample><LayerID>1</LayerID><SampleID>2</SampleID>{field}</Pipe_SoundEngine01_ReleaseSample>"
        );
        parse_element::<XmlReleaseSample>(&xml).max_key_press_time_ms()
    }

    #[test]
    fn keeps_character_references_in_names() {
        assert_eq!(parse_stop_name("P  Contraba&#xDF; 16'"), "P  Contrabaß 16'");
        assert_eq!(parse_stop_name("Holzfl&#246;te 8'"), "Holzflöte 8'");
    }

    #[test]
    fn keeps_predefined_entities_in_names() {
        assert_eq!(parse_stop_name("Flute &amp; Reed"), "Flute & Reed");
        assert_eq!(parse_stop_name("a &lt; b"), "a < b");
    }

    #[test]
    fn keeps_unknown_entities_as_text() {
        assert_eq!(parse_stop_name("Fl&ouml;te 8'"), "Fl&ouml;te 8'");
        assert_eq!(parse_stop_name("Gedackt&#0; 8'"), "Gedackt&#0; 8'");
    }

    #[test]
    fn ignores_whitespace_around_values_and_elements() {
        let pipe: XmlPipe = parse_element(
            "<Pipe_SoundEngine01>\n  <PipeID> 7 </PipeID>\n  <RankID>1</RankID>\n  \
             <NormalMIDINoteNumber> 36 </NormalMIDINoteNumber>\n</Pipe_SoundEngine01>",
        );
        assert_eq!((pipe.id.as_str(), pipe.midi_note), ("7", 36));
        assert_eq!(parse_stop_name(" Gedackt 8' "), "Gedackt 8'");
    }

    #[test]
    fn reads_release_key_press_time() {
        assert_eq!(
            parse_release_time(
                "<ReleaseSelCriteria_LatestKeyReleaseTimeMs>156</ReleaseSelCriteria_LatestKeyReleaseTimeMs>"
            ),
            156
        );
        assert_eq!(
            parse_release_time("<MaxKeypressTimeMilliseconds>205</MaxKeypressTimeMilliseconds>"),
            205
        );
    }

    #[test]
    fn accepts_both_release_time_fields_at_once() {
        assert_eq!(
            parse_release_time(
                "<MaxKeypressTimeMilliseconds>205</MaxKeypressTimeMilliseconds>\
                 <ReleaseSelCriteria_LatestKeyReleaseTimeMs>156</ReleaseSelCriteria_LatestKeyReleaseTimeMs>"
            ),
            156
        );
    }

    #[test]
    fn missing_or_empty_release_time_means_default() {
        assert_eq!(parse_release_time(""), -1);
        assert_eq!(
            parse_release_time("<ReleaseSelCriteria_LatestKeyReleaseTimeMs/>"),
            -1
        );
    }
    #[test]
    fn finds_the_knob_of_a_stop_behind_a_delay() {
        let switches = [
            parse_element::<XmlSwitch>(
                "<o><SwitchID>10</SwitchID><Clickable>Y</Clickable><Disp_ImageSetInstanceID>5</Disp_ImageSetInstanceID></o>",
            ),
            parse_element("<o><SwitchID>110</SwitchID><Clickable>N</Clickable></o>"),
        ];
        let images = [parse_element(
            "<o><ImageSetInstanceID>5</ImageSetInstanceID><DisplayPageID>1</DisplayPageID><LeftXPosPixels>478</LeftXPosPixels><TopYPosPixels>99</TopYPosPixels></o>",
        )];
        let linkages = [parse_element(
            "<o><SourceSwitchID>110</SourceSwitchID><DestSwitchID>200</DestSwitchID></o>",
        )];
        let stages = [parse_element(
            "<o><ContinuousControlID>9064</ContinuousControlID><ControlledSwitchID>110</ControlledSwitchID></o>",
        )];
        let control_linkages = [parse_element(
            "<o><DestControlID>9064</DestControlID><ConditionSwitchID>10</ConditionSwitchID></o>",
        )];
        let finder = KnobFinder::new(&switches, &images, &linkages, &stages, &control_linkages);

        let knob = Some(Knob {
            page: 1,
            x: 478,
            y: 99,
        });
        assert_eq!(finder.find("10"), knob);
        assert_eq!(finder.find("110"), knob);
        assert_eq!(finder.find("200"), knob);
        assert_eq!(finder.find("7"), None);
        assert_eq!(finder.find(""), None);
    }

    #[test]
    fn a_stop_plays_the_named_part_of_a_rank() {
        let stop_rank = |stop: u8, rank: u8, first_key: u8, key_count: u8, increment: i8| {
            parse_element::<XmlStopRank>(&format!(
                "<StopRank><StopID>{stop}</StopID><RankID>{rank}</RankID>\
                 <MIDINoteNumOfFirstMappedDivisionInputNode>{first_key}\
                 </MIDINoteNumOfFirstMappedDivisionInputNode>\
                 <NumberOfMappedDivisionInputNodes>{key_count}\
                 </NumberOfMappedDivisionInputNodes>\
                 <MIDINoteNumIncrementFromDivisionToRank>{increment}\
                 </MIDINoteNumIncrementFromDivisionToRank></StopRank>"
            ))
        };
        let rank = |id: &str, notes: std::ops::RangeInclusive<u8>| {
            let rank = Rank {
                id_str: id.into(),
                pipes: notes.map(|note| (note, Pipe::new_test(note))).collect(),
                ..Default::default()
            };
            (id.to_string(), rank)
        };
        let mut ranks = HashMap::from([rank("1", 36..=91), rank("2", 48..=91)]);
        let links = [
            stop_rank(1, 1, 36, 56, 0),
            stop_rank(2, 1, 36, 12, 0),
            stop_rank(2, 2, 48, 44, 0),
            stop_rank(3, 1, 36, 56, 12),
            parse_element("<StopRank><StopID>4</StopID><RankID>2</RankID></StopRank>"),
        ];
        let linked = link_ranks(&links, &HashMap::new(), &mut ranks);

        assert_eq!(linked["1"], ["1"]);
        assert_eq!(linked["4"], ["2"]);
        assert_eq!(linked["2"][1], "2");
        let lowest = &ranks[&linked["2"][0]];
        assert_eq!(lowest.pipes.len(), 12);
        assert_eq!(lowest.pipes[&47].id, ranks["1"].pipes[&47].id);
        let octave = &ranks[&linked["3"][0]];
        assert_eq!(octave.pipes[&36].id, ranks["1"].pipes[&48].id);
        assert!(!octave.pipes.contains_key(&80));

        ranks.extend([rank("rear", 48..=91), rank("higher", 90..=96)]);
        ranks.get_mut("rear").unwrap().name = "Vox coelestis (rear)".into();
        let ids = ["1 for stop 2, 1", "2", "rear", "higher"].map(String::from);
        let kept = keep_one_recording(ids.into(), "2", &mut ranks);
        assert_eq!(kept[..2], ["1 for stop 2, 1", "2"]);
        assert_eq!(kept.len(), 3);
        // Only the keys that the others don't have
        let mut keys: Vec<u8> = ranks[&kept[2]].pipes.keys().copied().collect();
        keys.sort();
        assert_eq!(keys, [92, 93, 94, 95, 96]);
    }
}
