//! Persistent settings: `settings.json` in the app's support folder, with the keys the
//! former Tauri companion wrote, so existing installs keep their pair code, dictation
//! mode and interface language. Profiles are the portable subset as a small JSON file.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine;
use crate::firmware::normalize_pair_code;

const PROFILE_FORMAT: &str = "vibemic-profile";
const PROFILE_VERSION: u64 = 1;
const PROFILE_LIMIT: u64 = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub model: String,
    pub language: String,
    /// "local": VibeMic records everywhere; "auto": Codex and Claude use their own
    /// dictation through the board's shortcuts.
    pub dictation_mode: String,
    pub codex_dictation_shortcut: bool,
    pub claude_dictation_shortcut: bool,
    pub ui_language: String,
    pub microphone: String,
    pub pair_code: String,
    pub insert_mode: bool,
    pub sound: bool,
}

impl Settings {
    /// Codex and Claude dictate with their own built-in dictation.
    pub fn native(&self) -> bool {
        self.dictation_mode == "auto" && (self.codex_dictation_shortcut || self.claude_dictation_shortcut)
    }

    pub fn set_native(&mut self, on: bool) {
        self.dictation_mode = if on { "auto" } else { "local" }.into();
        self.codex_dictation_shortcut = on;
        self.claude_dictation_shortcut = on;
    }

    pub fn english(&self) -> bool {
        self.ui_language == "en"
    }
}

pub fn defaults() -> Settings {
    Settings {
        model: "parakeet".into(),
        language: "auto".into(),
        dictation_mode: "local".into(),
        codex_dictation_shortcut: false,
        claude_dictation_shortcut: false,
        ui_language: if crate::i18n::system_english() { "en" } else { "ru" }.into(),
        microphone: String::new(),
        pair_code: String::new(),
        insert_mode: true,
        sound: true,
    }
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Saved settings with every invalid or missing field replaced by its default.
pub fn validate(value: &Value) -> Settings {
    let initial = defaults();
    let mode = string_field(value, "dictationMode").filter(|mode| mode == "local" || mode == "auto");
    let flag = |key: &str, default: bool| value.get(key).and_then(Value::as_bool).unwrap_or(default);
    let codex = flag("codexDictationShortcut", false);
    let claude = flag("claudeDictationShortcut", false);
    Settings {
        model: "parakeet".into(),
        language: "auto".into(),
        dictation_mode: mode.unwrap_or_else(|| if codex || claude { "auto".into() } else { "local".into() }),
        codex_dictation_shortcut: codex,
        claude_dictation_shortcut: claude,
        ui_language: string_field(value, "uiLanguage")
            .filter(|language| language == "ru" || language == "en")
            .unwrap_or(initial.ui_language),
        microphone: string_field(value, "microphone").map(|mic| mic.chars().take(1024).collect()).unwrap_or_default(),
        pair_code: string_field(value, "pairCode").and_then(|code| normalize_pair_code(&code).ok()).unwrap_or_default(),
        insert_mode: flag("insertMode", true),
        sound: flag("sound", true),
    }
}

fn path() -> PathBuf {
    engine::app_support().join("settings.json")
}

fn store() -> &'static Mutex<Settings> {
    static STORE: OnceLock<Mutex<Settings>> = OnceLock::new();
    STORE.get_or_init(|| {
        let saved = fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(Value::Null);
        Mutex::new(validate(&saved))
    })
}

pub fn get() -> Settings {
    store().lock().unwrap().clone()
}

/// Changes the settings and writes them to disk.
pub fn update(change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let mut guard = store().lock().unwrap();
    let mut next = guard.clone();
    change(&mut next);
    if next != *guard {
        persist(&path(), &next)?;
        *guard = next;
    }
    Ok(guard.clone())
}

fn persist(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temporary = path.with_extension("json.new");
    let contents = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())? + "\n";
    write_private(&temporary, contents.as_bytes())?;
    fs::rename(&temporary, path).map_err(|error| error.to_string())
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(bytes).map_err(|error| error.to_string())
}

// ---- Profiles ----

/// The part of the settings a profile carries: pair code and dictation mode.
pub fn export_profile(settings: &Settings) -> String {
    let document = serde_json::json!({
        "format": PROFILE_FORMAT,
        "version": PROFILE_VERSION,
        "settings": {
            "model": settings.model,
            "language": settings.language,
            "dictationMode": settings.dictation_mode,
            "pairCode": settings.pair_code,
        },
    });
    serde_json::to_string_pretty(&document).unwrap() + "\n"
}

#[derive(Debug, PartialEq)]
pub struct Profile {
    pub dictation_mode: String,
    pub pair_code: String,
}

pub fn parse_profile(contents: &str) -> Result<Profile, String> {
    let document: Value = serde_json::from_str(contents.trim_start_matches('\u{feff}'))
        .map_err(|_| "Файл профиля содержит некорректный JSON.".to_string())?;
    if document.get("format").and_then(Value::as_str) != Some(PROFILE_FORMAT) {
        return Err("Выберите файл профиля, экспортированный из VibeMic.".into());
    }
    if document.get("version").and_then(Value::as_u64) != Some(PROFILE_VERSION) {
        return Err("Эта версия профиля VibeMic пока не поддерживается.".into());
    }
    let value = document.get("settings").unwrap_or(&Value::Null);
    let model = value.get("model").and_then(Value::as_str).unwrap_or_default();
    let language = value.get("language").and_then(Value::as_str).unwrap_or_default();
    let mode = value.get("dictationMode").and_then(Value::as_str);
    // Older Whisper profiles ("base", "small", a fixed language) migrate to Parakeet.
    if !["parakeet", "base", "small"].contains(&model)
        || !["auto", "ru", "en", "de"].contains(&language)
        || !value.get("pairCode").is_some_and(Value::is_string)
        || mode.is_some_and(|mode| mode != "local" && mode != "auto")
    {
        return Err("В профиле указаны неподдерживаемые настройки.".into());
    }
    Ok(Profile {
        dictation_mode: mode.unwrap_or("local").into(),
        pair_code: normalize_pair_code(value["pairCode"].as_str().unwrap())?,
    })
}

pub fn read_profile(file: &Path) -> Result<Profile, String> {
    let unreadable = || "Не удалось прочитать файл профиля. Проверьте доступ к файлу.".to_string();
    let stat = fs::metadata(file).map_err(|_| unreadable())?;
    if !stat.is_file() || stat.len() > PROFILE_LIMIT {
        return Err("Выберите файл профиля размером до 16 КБ.".into());
    }
    parse_profile(&fs::read_to_string(file).map_err(|_| unreadable())?)
}

pub fn apply_profile(profile: Profile) -> Result<Settings, String> {
    update(|settings| {
        let native = profile.dictation_mode == "auto";
        settings.set_native(native);
        settings.pair_code = profile.pair_code;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tauri_settings_carry_over() {
        let saved = serde_json::json!({
            "model": "parakeet", "language": "auto", "dictationMode": "auto",
            "codexDictationShortcut": true, "claudeDictationShortcut": true,
            "uiLanguage": "en", "microphone": "", "pairCode": "8b27-3de4",
        });
        let settings = validate(&saved);
        assert!(settings.native());
        assert!(settings.english());
        assert_eq!(settings.pair_code, "8B27-3DE4");
        assert!(settings.insert_mode && settings.sound, "new keys default on");
    }

    #[test]
    fn invalid_fields_fall_back() {
        let settings = validate(&serde_json::json!({ "dictationMode": "cloud", "pairCode": "nope", "uiLanguage": "de" }));
        assert_eq!(settings.dictation_mode, "local");
        assert_eq!(settings.pair_code, "");
        assert!(settings.ui_language == "ru" || settings.ui_language == "en");
    }

    #[test]
    fn profiles_round_trip_and_migrate() {
        let mut settings = defaults();
        settings.set_native(true);
        settings.pair_code = "8B27-3DE4".into();
        let profile = parse_profile(&export_profile(&settings)).unwrap();
        assert_eq!(profile, Profile { dictation_mode: "auto".into(), pair_code: "8B27-3DE4".into() });

        let whisper = r#"{"format":"vibemic-profile","version":1,"settings":{"model":"small","language":"ru","pairCode":""}}"#;
        assert_eq!(parse_profile(whisper).unwrap().dictation_mode, "local");
        assert!(parse_profile(r#"{"format":"other","version":1}"#).is_err());
        assert!(parse_profile(r#"{"format":"vibemic-profile","version":2}"#).is_err());
    }
}
