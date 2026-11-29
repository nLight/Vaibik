use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::engine;

// Registry shared with the Tauri companion: same file, same schema, both clients edit it.
fn path() -> PathBuf {
    engine::app_support().join("apps.json")
}

fn load() -> Value {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({ "defaultKey": "enter", "apps": [] }))
}

pub fn list() -> Value {
    load()
}

fn persist(registry: &Value) -> Result<(), String> {
    let contents = serde_json::to_string_pretty(registry).map_err(|error| error.to_string())? + "\n";
    let temporary = path().with_extension("json.new");
    std::fs::write(&temporary, contents).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path()).map_err(|error| error.to_string())
}

pub fn set_default(key: &str) -> Result<Value, String> {
    if key != "enter" && key != "cmdEnter" {
        return Err("Неизвестная клавиша ввода.".into());
    }
    let mut registry = load();
    registry["defaultKey"] = json!(key);
    persist(&registry)?;
    Ok(registry)
}

pub fn set_key(bundle_id: &str, key: &str) -> Result<Value, String> {
    if !["default", "enter", "cmdEnter"].contains(&key) {
        return Err("Неизвестная клавиша ввода.".into());
    }
    let mut registry = load();
    let Some(entries) = registry.get_mut("apps").and_then(Value::as_array_mut) else {
        return Err("Приложения ещё нет в реестре.".into());
    };
    let Some(entry) = entries
        .iter_mut()
        .find(|entry| entry.get("bundleId").and_then(Value::as_str) == Some(bundle_id))
    else {
        return Err("Приложения ещё нет в реестре.".into());
    };
    entry["key"] = json!(key);
    persist(&registry)?;
    Ok(registry)
}

fn epoch_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0
}

fn payload_from(registry: &Value) -> Value {
    let default = match registry.get("defaultKey").and_then(Value::as_str) {
        Some("cmdEnter") => "cmdEnter",
        _ => "enter",
    };
    let mut apps = serde_json::Map::new();
    for app in registry.get("apps").and_then(Value::as_array).into_iter().flatten() {
        let key = app.get("key").and_then(Value::as_str).unwrap_or("default");
        if key == "enter" || key == "cmdEnter" {
            if let Some(bundle) = app.get("bundleId").and_then(Value::as_str) {
                apps.insert(bundle.to_string(), json!(key));
            }
        }
    }
    json!({ "default": default, "apps": Value::Object(apps) })
}

pub fn payload() -> Value {
    payload_from(&load())
}

pub fn record(app: &Value) {
    let Some(bundle) = app.get("bundleId").and_then(Value::as_str).filter(|bundle| !bundle.is_empty()) else { return };
    let name = app.get("name").and_then(Value::as_str).unwrap_or("");
    let mut registry = load();
    let mut entries = registry.get("apps").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(entry) = entries.iter_mut().find(|entry| entry.get("bundleId").and_then(Value::as_str) == Some(bundle)) {
        if !name.is_empty() {
            entry["name"] = json!(name.chars().take(120).collect::<String>());
        }
        entry["lastUsedAt"] = json!(epoch_ms());
    } else {
        entries.push(json!({
            "bundleId": bundle.chars().take(200).collect::<String>(),
            "name": name.chars().take(120).collect::<String>(),
            "key": "default",
            "lastUsedAt": epoch_ms(),
        }));
    }
    entries.sort_by(|a, b| {
        let at = |entry: &Value| entry.get("lastUsedAt").and_then(Value::as_f64).unwrap_or(0.0);
        at(b).partial_cmp(&at(a)).unwrap_or(std::cmp::Ordering::Equal)
    });
    entries.truncate(200);
    registry["defaultKey"] = json!(registry.get("defaultKey").and_then(Value::as_str).unwrap_or("enter"));
    registry["apps"] = Value::Array(entries);
    let _ = persist(&registry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_keeps_only_explicit_keys() {
        let payload = payload_from(&json!({
            "defaultKey": "cmdEnter",
            "apps": [
                { "bundleId": "a", "key": "enter" },
                { "bundleId": "b", "key": "default" },
                { "bundleId": "c", "key": "shift" }
            ]
        }));
        assert_eq!(payload["default"], "cmdEnter");
        assert_eq!(payload["apps"]["a"], "enter");
        assert!(payload["apps"].get("b").is_none());
        assert!(payload["apps"].get("c").is_none());
        assert_eq!(payload_from(&json!({}))["default"], "enter");
    }

    #[test]
    fn set_default_and_set_key_round_trip() {
        let home = std::env::temp_dir().join(format!("vibemic-apps-{}", uuid::Uuid::new_v4()));
        let dir = home.join("Library/Application Support/dev.vibemic.desktop");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("apps.json"),
            r#"{"defaultKey":"enter","apps":[{"bundleId":"a","name":"A","key":"default"}]}"#,
        )
        .unwrap();
        let previous = std::env::var("HOME").ok();
        std::env::set_var("HOME", &home);

        let registry = set_default("cmdEnter").unwrap();
        assert_eq!(registry["defaultKey"], "cmdEnter");
        let registry = set_key("a", "enter").unwrap();
        assert_eq!(registry["apps"][0]["key"], "enter");
        let stored: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("apps.json")).unwrap()).unwrap();
        assert_eq!(stored["defaultKey"], "cmdEnter");
        assert_eq!(stored["apps"][0]["key"], "enter");
        assert!(set_key("missing", "enter").is_err());
        assert!(set_default("shift").is_err());
        assert!(set_key("a", "shift").is_err());

        match previous {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}