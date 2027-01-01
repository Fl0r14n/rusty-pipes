//! Translations exposed to the web UI.
//!
//! Builds a flat dictionary of stable string keys → translated strings using
//! the active locale set on `rust_i18n`. The web client fetches this via
//! `/i18n` and uses it to populate every user-visible string. Keys are
//! sourced from existing namespaces wherever a suitable translation already
//! exists in the YAML files (so we leverage all the work that's been done
//! for the desktop UI), and from the `web:` namespace for strings only the
//! web UI needs.

use rust_i18n::t;
use serde_json::{Value, json};
use std::sync::Mutex;

/// (locale code, native display name, flag emoji)
///
/// Constructed languages without a country (Esperanto, Latin, Klingon) get a
/// thematic glyph instead of a country flag. The locale codes here must match
/// the YAML filenames in `locales/`.
pub const SUPPORTED_LANGUAGES: &[(&str, &str, &str)] = &[
    ("ca", "Català", "🇪🇸"),
    ("cs", "Čeština", "🇨🇿"),
    ("da", "Dansk", "🇩🇰"),
    ("de", "Deutsch", "🇩🇪"),
    ("en", "English", "🇬🇧"),
    ("eo", "Esperanto", "⭐"),
    ("es", "Español", "🇪🇸"),
    ("fi", "Suomi", "🇫🇮"),
    ("fr", "Français", "🇫🇷"),
    ("ga", "Gaeilge", "🇮🇪"),
    ("gd", "Gàidhlig", "🏴󠁧󠁢󠁳󠁣󠁴󠁿"),
    ("hu", "Magyar", "🇭🇺"),
    ("id", "Bahasa Indonesia", "🇮🇩"),
    ("it", "Italiano", "🇮🇹"),
    ("ja", "日本語", "🇯🇵"),
    ("ko", "한국어", "🇰🇷"),
    ("la", "Latina", "🏛️"),
    ("nb", "Norsk Bokmål", "🇳🇴"),
    ("nl", "Nederlands", "🇳🇱"),
    ("nl-BE", "Vlaams", "🇧🇪"),
    ("pl", "Polski", "🇵🇱"),
    ("pt", "Português", "🇵🇹"),
    ("ro", "Română", "🇷🇴"),
    ("ru", "Русский", "🇷🇺"),
    ("sv", "Svenska", "🇸🇪"),
    ("tlh", "tlhIngan Hol", "🛸"),
    ("uk", "Українська", "🇺🇦"),
    ("zh-CN", "简体中文", "🇨🇳"),
    ("zh-TW", "繁體中文", "🇹🇼"),
];

/// Finds the language for a locale of the system, such as "de" for "de-DE".
pub fn find_language(locale: &str) -> Option<&'static str> {
    let mut codes = SUPPORTED_LANGUAGES.iter().map(|(code, _, _)| *code);
    let prefix = locale.split(['-', '_']).next()?;
    let exact = codes.clone().find(|code| code.eq_ignore_ascii_case(locale));
    exact.or_else(|| codes.find(|code| code.eq_ignore_ascii_case(prefix)))
}

/// What the player chose, or nothing for the language of the system
static CHOSEN_LANGUAGE: Mutex<Option<String>> = Mutex::new(None);

pub fn chosen_language() -> Option<String> {
    CHOSEN_LANGUAGE.lock().unwrap().clone()
}

/// Switches the texts of the whole program. Without a language, it follows the system.
pub fn use_language(chosen: Option<String>) {
    let locale = chosen.clone().unwrap_or_else(|| {
        let system = sys_locale::get_locale().unwrap_or_else(|| String::from("en-US"));
        find_language(&system).map_or(system, String::from)
    });
    rust_i18n::set_locale(&locale);
    *CHOSEN_LANGUAGE.lock().unwrap() = chosen;
}

/// Returns the list of supported languages as JSON for inclusion in the
/// `/i18n` response.
fn languages_json() -> Value {
    let arr: Vec<Value> = SUPPORTED_LANGUAGES
        .iter()
        .map(|(code, name, flag)| {
            json!({
                "code": code,
                "native_name": name,
                "flag": flag,
            })
        })
        .collect();
    Value::Array(arr)
}

/// Build a JSON document containing the active locale code and a flat map
/// of stable string keys to their translated values.
pub fn web_translations() -> Value {
    // Helper: forward a `t!()` lookup under a stable key. Each entry is a
    // (web_key, translated_value) tuple. `t!()` falls back to the default
    // locale automatically when a key is missing in the active one.
    let mut s = serde_json::Map::new();

    // Topbar
    s.insert("topbar_config".into(), t!("web.topbar_config").into());
    s.insert("topbar_panic".into(), t!("web.topbar_panic").into());
    s.insert("theme_title".into(), t!("web.theme_title").into());
    s.insert("theme_system".into(), t!("web.theme_system").into());
    s.insert("theme_light".into(), t!("web.theme_light").into());
    s.insert("theme_dark".into(), t!("web.theme_dark").into());
    s.insert("language_title".into(), t!("web.language_title").into());
    s.insert("language_system".into(), t!("web.language_system").into());
    s.insert("status_connecting".into(), t!("web.status_connecting").into());
    s.insert("status_connected".into(), t!("web.status_connected").into());

    // Tabs
    s.insert("combinations_title".into(), t!("web.combinations_title").into());
    s.insert("generals".into(), t!("web.generals").into());
    s.insert("divisionals".into(), t!("web.divisionals").into());
    s.insert("generals_add".into(), t!("web.generals_add").into());
    s.insert("divisionals_add".into(), t!("web.divisionals_add").into());
    s.insert("button_count".into(), t!("web.button_count").into());
    s.insert("tab_concert".into(), t!("web.tab_concert").into());
    s.insert("concerts".into(), t!("web.concerts").into());
    s.insert("concerts_hint".into(), t!("web.concerts_hint").into());
    s.insert("concert_add".into(), t!("web.concert_add").into());
    s.insert("concert_name".into(), t!("web.concert_name").into());
    s.insert("concert_delete".into(), t!("web.concert_delete").into());
    s.insert(
        "concert_delete_hint".into(),
        t!("web.concert_delete_hint").into(),
    );
    s.insert("concert_start".into(), t!("web.concert_start").into());
    s.insert("concert_end".into(), t!("web.concert_end").into());
    s.insert("concert_edit".into(), t!("web.concert_edit").into());
    s.insert(
        "concert_piece_fmt".into(),
        t!("web.concert_piece_fmt").into(),
    );
    s.insert("concert_now".into(), t!("web.concert_now").into());
    s.insert("concert_finish".into(), t!("web.concert_finish").into());
    s.insert("pieces".into(), t!("web.pieces").into());
    s.insert("pieces_hint".into(), t!("web.pieces_hint").into());
    s.insert("piece_add".into(), t!("web.piece_add").into());
    s.insert("piece_new".into(), t!("web.piece_new").into());
    s.insert("piece_name".into(), t!("web.piece_name").into());
    s.insert("piece_unlink".into(), t!("web.piece_unlink").into());
    s.insert("piece_delete".into(), t!("web.piece_delete").into());
    s.insert(
        "piece_delete_hint".into(),
        t!("web.piece_delete_hint").into(),
    );
    s.insert("sections".into(), t!("web.sections").into());
    s.insert("sections_add".into(), t!("web.sections_add").into());
    s.insert("sections_hint".into(), t!("web.sections_hint").into());
    s.insert("section_name".into(), t!("web.section_name").into());
    s.insert("section_number".into(), t!("web.section_number").into());
    s.insert("section_remove".into(), t!("web.section_remove").into());
    s.insert("section_empty".into(), t!("web.section_empty").into());
    s.insert("manual_add".into(), t!("web.manual_add").into());
    s.insert("manual_add_hint".into(), t!("web.manual_add_hint").into());
    s.insert("manual_edit".into(), t!("web.manual_edit").into());
    s.insert("manual_remove".into(), t!("web.manual_remove").into());
    s.insert(
        "manual_remove_hint".into(),
        t!("web.manual_remove_hint").into(),
    );
    s.insert("stops_choose".into(), t!("web.stops_choose").into());
    s.insert("manual_move".into(), t!("web.manual_move").into());
    s.insert(
        "manual_order_reset".into(),
        t!("web.manual_order_reset").into(),
    );
    s.insert("manuals".into(), t!("web.manuals").into());
    s.insert("pedals".into(), t!("web.pedals").into());
    s.insert("pedal_add".into(), t!("web.pedal_add").into());
    s.insert("pedal_add_hint".into(), t!("web.pedal_add_hint").into());
    s.insert("pedal_edit".into(), t!("web.pedal_edit").into());
    s.insert("crescendo".into(), t!("web.crescendo").into());
    s.insert("steps_edit".into(), t!("web.steps_edit").into());
    s.insert("steps_count".into(), t!("web.steps_count").into());
    s.insert("steps_hint".into(), t!("web.steps_hint").into());
    s.insert("step_take".into(), t!("web.step_take").into());
    s.insert("steps_fill".into(), t!("web.steps_fill").into());
    s.insert("steps_fill_ask".into(), t!("web.steps_fill_ask").into());
    s.insert("steps_fill_hint".into(), t!("web.steps_fill_hint").into());
    s.insert("steps_reset".into(), t!("web.steps_reset").into());
    s.insert("steps_reset_ask".into(), t!("web.steps_reset_ask").into());
    s.insert("steps_reset_hint".into(), t!("web.steps_reset_hint").into());
    s.insert("pedal_remove".into(), t!("web.pedal_remove").into());
    s.insert(
        "pedal_remove_hint".into(),
        t!("web.pedal_remove_hint").into(),
    );
    s.insert(
        "manual_name_fmt".into(),
        t!("gui.default_manual_name_fmt").into(),
    );
    s.insert("combination_set".into(), t!("web.combination_set").into());
    s.insert(
        "combination_set_hint".into(),
        t!("web.combination_set_hint").into(),
    );
    s.insert(
        "combination_previous".into(),
        t!("web.combination_previous").into(),
    );
    s.insert("combination_next".into(), t!("web.combination_next").into());
    s.insert(
        "combination_cancel".into(),
        t!("web.combination_cancel").into(),
    );
    s.insert(
        "combination_delete".into(),
        t!("web.combination_delete").into(),
    );
    s.insert("combination_name".into(), t!("web.combination_name").into());
    s.insert("tab_stops".into(), t!("web.tab_stops").into());
    s.insert(
        "tab_stops_couplers".into(),
        t!("web.tab_stops_couplers").into(),
    );
    s.insert("tab_audio".into(), t!("web.tab_audio").into());
    s.insert("tab_recording".into(), t!("web.tab_recording").into());
    s.insert("tab_organs".into(), t!("web.tab_organs").into());
    s.insert("config_tab_organ".into(), t!("web.config_tab_organ").into());
    s.insert("config_tab_audio".into(), t!("web.config_tab_audio").into());
    s.insert("config_tab_midi".into(), t!("web.config_tab_midi").into());
    s.insert(
        "config_tab_advanced".into(),
        t!("web.config_tab_advanced").into(),
    );

    // Play view
    s.insert(
        "stops_channel_label".into(),
        t!("web.stops_channel_label").into(),
    );
    s.insert(
        "stops_channel_hint".into(),
        t!("web.stops_channel_hint").into(),
    );
    s.insert(
        "stops_assign_hint".into(),
        t!("web.stops_assign_hint").into(),
    );
    s.insert(
        "default_division_heading".into(),
        t!("web.default_division_heading").into(),
    );
    s.insert(
        "key_noise_heading".into(),
        t!("web.key_noise_heading").into(),
    );
    s.insert(
        "tremulants_title".into(),
        t!("web.tremulants_title").into(),
    );
    s.insert(
        "audio_master_gain".into(),
        t!("web.audio_master_gain").into(),
    );
    s.insert("audio_polyphony".into(), t!("web.audio_polyphony").into());
    s.insert(
        "audio_reverb_heading".into(),
        t!("web.audio_reverb_heading").into(),
    );
    s.insert(
        "audio_microphones".into(),
        t!("web.audio_microphones").into(),
    );
    s.insert(
        "microphones_reset".into(),
        t!("web.microphones_reset").into(),
    );
    s.insert("outputs_test".into(), t!("web.outputs_test").into());
    s.insert("audio_ir_label".into(), t!("web.audio_ir_label").into());
    s.insert("audio_mix_label".into(), t!("web.audio_mix_label").into());
    s.insert("reverb_disabled".into(), t!("web.reverb_disabled").into());
    s.insert("reverb_empty".into(), t!("web.reverb_empty").into());

    // Recording
    s.insert("rec_midi_start".into(), t!("web.rec_midi_start").into());
    s.insert("rec_midi_stop".into(), t!("web.rec_midi_stop").into());
    s.insert("rec_audio_start".into(), t!("web.rec_audio_start").into());
    s.insert("rec_audio_stop".into(), t!("web.rec_audio_stop").into());
    s.insert("rec_midi_hint".into(), t!("web.rec_midi_hint").into());
    s.insert(
        "rec_audio_hint_fmt".into(),
        t!("web.rec_audio_hint_fmt").into(),
    );
    s.insert("rec_format".into(), t!("web.rec_format").into());
    s.insert("recordings_title".into(), t!("web.recordings_title").into());
    s.insert("recordings_none".into(), t!("web.recordings_none").into());
    s.insert(
        "recording_untitled".into(),
        t!("web.recording_untitled").into(),
    );
    s.insert("recording_rename".into(), t!("web.recording_rename").into());
    s.insert("recording_delete".into(), t!("web.recording_delete").into());
    s.insert(
        "recording_delete_confirm_fmt".into(),
        t!("web.recording_delete_confirm_fmt").into(),
    );
    s.insert(
        "recording_download".into(),
        t!("web.recording_download").into(),
    );
    s.insert(
        "recording_nothing".into(),
        t!("web.recording_nothing").into(),
    );
    s.insert("recording_active".into(), t!("gui.recording_active").into());

    // Organ list
    s.insert("keyboards_title".into(), t!("keyboards.title").into());
    s.insert("keyboards_hint".into(), t!("web.keyboards_hint").into());
    s.insert("keyboards_none".into(), t!("keyboards.none").into());
    s.insert(
        "keyboards_not_assigned".into(),
        t!("keyboards.not_assigned").into(),
    );
    s.insert("organs_hint".into(), t!("web.organs_hint").into());
    s.insert("organs_none".into(), t!("web.organs_none").into());
    s.insert(
        "organ_badge_current".into(),
        t!("web.organ_badge_current").into(),
    );

    // Config: organ tab
    s.insert(
        "config_select_organ_heading".into(),
        t!("web.config_select_organ_heading").into(),
    );
    s.insert(
        "config_select_organ_hint".into(),
        t!("web.config_select_organ_hint").into(),
    );
    s.insert(
        "config_organs_empty".into(),
        t!("web.config_organs_empty").into(),
    );
    // Reuse the desktop UI's Start/Quit labels where they exist
    s.insert("config_btn_start".into(), t!("config.btn_start").into());
    s.insert("config_btn_quit".into(), t!("config.btn_quit").into());
    s.insert("config_btn_rescan".into(), t!("web.config_btn_rescan").into());
    s.insert(
        "config_btn_browse".into(),
        t!("web.config_btn_browse").into(),
    );
    s.insert(
        "config_btn_add_organ".into(),
        t!("web.config_btn_add_organ").into(),
    );
    s.insert(
        "config_btn_remove_organ".into(),
        t!("web.config_btn_remove_organ").into(),
    );

    // File browser
    s.insert("file_browser_title".into(), t!("web.file_browser_title").into());
    s.insert(
        "file_browser_title_organ".into(),
        t!("web.file_browser_title_organ").into(),
    );
    s.insert(
        "file_browser_title_ir".into(),
        t!("web.file_browser_title_ir").into(),
    );
    s.insert(
        "file_browser_up_title".into(),
        t!("web.file_browser_up_title").into(),
    );
    s.insert(
        "file_browser_empty".into(),
        t!("web.file_browser_empty").into(),
    );
    s.insert(
        "file_browser_drives_label".into(),
        t!("web.file_browser_drives_label").into(),
    );

    // Library mutation toasts/confirms
    s.insert(
        "config_added_organ_fmt".into(),
        t!("web.config_added_organ_fmt").into(),
    );
    s.insert(
        "config_removed_organ_fmt".into(),
        t!("web.config_removed_organ_fmt").into(),
    );
    s.insert(
        "config_remove_organ_confirm_fmt".into(),
        t!("web.config_remove_organ_confirm_fmt").into(),
    );
    s.insert(
        "config_ir_selected_fmt".into(),
        t!("web.config_ir_selected_fmt").into(),
    );
    s.insert("err_browse_fmt".into(), t!("web.err_browse_fmt").into());
    s.insert(
        "config_warn_no_organ".into(),
        t!("config.warn_select_organ").into(),
    );
    s.insert(
        "config_organ_badge_selected".into(),
        t!("web.config_organ_badge_selected").into(),
    );

    // Config: audio tab — reuses desktop labels where appropriate
    s.insert(
        "config_audio_device_heading".into(),
        t!("web.config_audio_device_heading").into(),
    );
    s.insert(
        "config_audio_device_default".into(),
        t!("config.status_default").into(),
    );
    s.insert(
        "config_sample_rate_heading".into(),
        t!("web.config_sample_rate_heading").into(),
    );
    s.insert(
        "config_sample_rate_hint".into(),
        t!("web.config_sample_rate_hint").into(),
    );
    s.insert(
        "config_outputs_heading".into(),
        t!("web.config_outputs_heading").into(),
    );
    s.insert(
        "config_outputs_hint".into(),
        t!("web.config_outputs_hint").into(),
    );
    s.insert(
        "config_reverb_heading".into(),
        t!("web.config_reverb_heading").into(),
    );
    s.insert(
        "config_reverb_none".into(),
        t!("config.status_no_reverb").into(),
    );

    // Config: MIDI tab
    s.insert(
        "config_midi_heading".into(),
        t!("web.config_midi_heading").into(),
    );
    s.insert("config_midi_hint".into(), t!("web.config_midi_hint").into());
    s.insert("config_midi_none".into(), t!("web.config_midi_none").into());
    s.insert(
        "config_midi_map_button".into(),
        t!("web.config_midi_map_button").into(),
    );
    s.insert(
        "config_midi_summary_complex_default".into(),
        t!("web.config_midi_summary_complex_default").into(),
    );

    // Config: advanced tab
    s.insert(
        "config_advanced_heading".into(),
        t!("web.config_advanced_heading").into(),
    );
    s.insert(
        "config_buffer_heading".into(),
        t!("web.config_buffer_heading").into(),
    );
    s.insert(
        "config_buffer_hint".into(),
        t!("web.config_buffer_hint").into(),
    );
    s.insert(
        "config_max_ram_heading".into(),
        t!("web.config_max_ram_heading").into(),
    );
    s.insert(
        "config_max_ram_hint".into(),
        t!("web.config_max_ram_hint").into(),
    );
    s.insert(
        "config_options_heading".into(),
        t!("web.config_options_heading").into(),
    );
    s.insert("config_chk_precache".into(), t!("config.chk_precache").into());
    s.insert("config_chk_compress".into(), t!("config.chk_compress").into());
    s.insert(
        "config_tooltip_compress".into(),
        t!("config.tooltip_compress").into(),
    );
    s.insert("config_chk_convert".into(), t!("config.chk_convert").into());
    s.insert("config_chk_tuning".into(), t!("config.chk_tuning").into());

    // MIDI mapping modal — reuse desktop translations
    s.insert("midi_modal_title".into(), t!("midi_config.heading").into());
    s.insert(
        "midi_modal_mode_simple".into(),
        t!("web.midi_modal_mode_simple").into(),
    );
    s.insert(
        "midi_modal_mode_complex".into(),
        t!("web.midi_modal_mode_complex").into(),
    );
    s.insert(
        "midi_modal_target_label".into(),
        t!("midi_config.target_channel_label").into(),
    );
    s.insert(
        "midi_modal_complex_hint".into(),
        t!("midi_config.complex_desc").into(),
    );
    s.insert("midi_modal_done".into(), t!("midi_config.btn_done").into());

    // Modal
    s.insert("modal_btn_cancel".into(), t!("gui.btn_cancel").into());
    s.insert("modal_btn_save".into(), t!("gui.btn_save").into());
    s.insert("modal_btn_close".into(), t!("web.modal_btn_close").into());

    // Modal — preset actions
    s.insert(
        "preset_action_load".into(),
        t!("web.preset_action_load").into(),
    );

    // Modal — stop actions
    s.insert("modal_stop_title".into(), t!("web.modal_stop_title").into());
    s.insert("stop_action_clear".into(), t!("web.stop_action_clear").into());

    // Modal — tremulant actions
    s.insert(
        "modal_tremulant_title".into(),
        t!("web.modal_tremulant_title").into(),
    );

    // Modal — MIDI learn
    s.insert(
        "modal_learn_title".into(),
        t!("web.modal_learn_title").into(),
    );
    s.insert("btn_learn".into(), t!("midi_learn.btn_learn").into());
    s.insert("btn_clear".into(), t!("midi_learn.btn_clear").into());
    s.insert("binding_key".into(), t!("web.binding_key").into());
    s.insert(
        "learn_control_waiting".into(),
        t!("web.learn_control_waiting").into(),
    );
    s.insert(
        "learn_conflict_fmt".into(),
        t!("web.learn_conflict_fmt").into(),
    );
    s.insert("learn_use_here".into(), t!("web.learn_use_here").into());
    s.insert("learn_waiting".into(), t!("web.learn_waiting").into());
    s.insert("swell_pedal".into(), t!("gui.swell_pedal").into());
    s.insert("file_title".into(), t!("keyboards.file_title").into());
    s.insert("player_title".into(), t!("gui.midi_player_label").into());
    s.insert("player_no_file".into(), t!("gui.midi_player_nofile").into());
    s.insert("player_choose".into(), t!("keyboards.file_choose").into());
    s.insert("player_back".into(), t!("gui.midi_player_rewind").into());
    s.insert("player_play".into(), t!("gui.midi_player_play").into());
    s.insert("player_stop".into(), t!("gui.midi_player_stop").into());
    s.insert(
        "player_forward".into(),
        t!("gui.midi_player_fastforward").into(),
    );
    s.insert("file_hint".into(), t!("keyboards.file_hint").into());
    s.insert("file_off".into(), t!("keyboards.file_off").into());
    s.insert("learn_done".into(), t!("web.learn_done").into());
    s.insert("learn_timed_out".into(), t!("web.learn_timed_out").into());

    // Toasts
    s.insert("toast_panic".into(), t!("web.toast_panic").into());
    s.insert(
        "toast_loading_organ".into(),
        t!("web.toast_loading_organ").into(),
    );
    s.insert("toast_reloading".into(), t!("web.toast_reloading").into());
    s.insert(
        "toast_rec_midi_started".into(),
        t!("web.toast_rec_midi_started").into(),
    );
    s.insert(
        "toast_rec_midi_saved".into(),
        t!("web.toast_rec_midi_saved").into(),
    );
    s.insert(
        "toast_rec_audio_started".into(),
        t!("web.toast_rec_audio_started").into(),
    );
    s.insert(
        "toast_rec_audio_saved".into(),
        t!("web.toast_rec_audio_saved").into(),
    );
    s.insert(
        "config_midi_rescan_done".into(),
        t!("web.config_midi_rescan_done").into(),
    );
    s.insert(
        "config_quit_confirm".into(),
        t!("web.config_quit_confirm").into(),
    );

    // Format strings (containing %{var}) — JS substitutes the placeholders.
    s.insert(
        "status_reconnecting_fmt".into(),
        t!("web.status_reconnecting_fmt").into(),
    );
    s.insert("channel_fmt".into(), t!("web.channel_fmt").into());
    s.insert(
        "stop_actions_channel_fmt".into(),
        t!("web.stop_actions_channel_fmt").into(),
    );
    s.insert(
        "midi_modal_title_fmt".into(),
        t!("web.midi_modal_title_fmt").into(),
    );
    s.insert(
        "midi_modal_input_fmt".into(),
        t!("web.midi_modal_input_fmt").into(),
    );
    s.insert(
        "config_midi_summary_simple_fmt".into(),
        t!("web.config_midi_summary_simple_fmt").into(),
    );
    s.insert(
        "config_midi_summary_complex_fmt".into(),
        t!("web.config_midi_summary_complex_fmt").into(),
    );
    s.insert("toast_loaded_fmt".into(), t!("web.toast_loaded_fmt").into());
    s.insert("toast_learned_fmt".into(), t!("web.toast_learned_fmt").into());
    s.insert(
        "organ_already_loaded_fmt".into(),
        t!("web.organ_already_loaded_fmt").into(),
    );
    s.insert(
        "organ_load_confirm_fmt".into(),
        t!("web.organ_load_confirm_fmt").into(),
    );
    s.insert(
        "organ_loading_fmt".into(),
        t!("web.organ_loading_fmt").into(),
    );
    s.insert(
        "config_selected_fmt".into(),
        t!("web.config_selected_fmt").into(),
    );

    // Error toasts
    for (key, src) in [
        ("err_stop_toggle_fmt", "web.err_stop_toggle_fmt"),
        ("err_load_fmt", "web.err_load_fmt"),
        ("err_save_fmt", "web.err_save_fmt"),
        ("err_clear_fmt", "web.err_clear_fmt"),
        ("err_coupler_fmt", "web.err_coupler_fmt"),
        ("err_tremulant_fmt", "web.err_tremulant_fmt"),
        ("err_recording_fmt", "web.err_recording_fmt"),
        ("err_panic_fmt", "web.err_panic_fmt"),
        ("err_learn_fmt", "web.err_learn_fmt"),
        ("err_gain_fmt", "web.err_gain_fmt"),
        ("err_polyphony_fmt", "web.err_polyphony_fmt"),
        ("err_reverb_fmt", "web.err_reverb_fmt"),
        ("err_mix_fmt", "web.err_mix_fmt"),
        ("err_audio_device_fmt", "web.err_audio_device_fmt"),
        ("err_sample_rate_fmt", "web.err_sample_rate_fmt"),
        ("err_ir_file_fmt", "web.err_ir_file_fmt"),
        ("err_buffer_fmt", "web.err_buffer_fmt"),
        ("err_ram_fmt", "web.err_ram_fmt"),
        ("err_update_fmt", "web.err_update_fmt"),
        ("err_rescan_fmt", "web.err_rescan_fmt"),
        ("err_start_fmt", "web.err_start_fmt"),
        ("err_quit_fmt", "web.err_quit_fmt"),
        ("err_selection_fmt", "web.err_selection_fmt"),
    ] {
        s.insert(key.into(), Value::String(t!(src).to_string()));
    }

    json!({
        "locale": rust_i18n::locale().to_string(),
        // Nothing if it follows the system
        "language": chosen_language(),
        "strings": Value::Object(s),
        "languages": languages_json(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locale_of_the_system_finds_its_language() {
        assert_eq!(find_language("de-DE"), Some("de"));
        assert_eq!(find_language("zh-tw"), Some("zh-TW"));
        assert_eq!(find_language("nl-BE"), Some("nl-BE"));
        assert_eq!(find_language("pt_BR"), Some("pt"));
        assert_eq!(find_language("xx"), None);
    }
}
