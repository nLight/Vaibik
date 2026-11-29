//! Interface language. Strings are written in Russian in the code; `translations.json`
//! maps each one to English (the catalog the web UI used). Templates carry `{0}`, `{1}`
//! placeholders, so messages built elsewhere (engine and firmware errors) translate too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static ENGLISH: AtomicBool = AtomicBool::new(false);

struct Catalog {
    english: HashMap<&'static str, &'static str>,
    russian: HashMap<&'static str, &'static str>,
    patterns: Vec<(Pattern, Pattern)>,
}

/// A template split around its placeholders: literal parts and placeholder indices.
struct Pattern {
    parts: Vec<&'static str>,
    indices: Vec<usize>,
    template: &'static str,
}

impl Pattern {
    fn new(template: &'static str) -> Option<Self> {
        let mut parts = Vec::new();
        let mut indices = Vec::new();
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let close = rest[open..].find('}')? + open;
            let index = rest[open + 1..close].parse().ok()?;
            parts.push(&rest[..open]);
            indices.push(index);
            rest = &rest[close + 1..];
        }
        parts.push(rest);
        (!indices.is_empty()).then_some(Self { parts, indices, template })
    }

    /// Values by placeholder index when `text` matches (placeholders match lazily).
    fn capture(&self, text: &str) -> Option<Vec<String>> {
        let mut rest = text.strip_prefix(self.parts[0])?;
        let mut values = vec![String::new(); self.indices.iter().max().map_or(0, |max| max + 1)];
        for (position, index) in self.indices.iter().enumerate() {
            let next = self.parts[position + 1];
            let end = if position + 1 == self.indices.len() {
                if !rest.ends_with(next) {
                    return None;
                }
                rest.len() - next.len()
            } else if next.is_empty() {
                return None;
            } else {
                rest.find(next)?
            };
            values[*index] = rest[..end].to_string();
            rest = &rest[end + next.len()..];
        }
        (rest.is_empty() || self.indices.is_empty()).then_some(values)
    }
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let raw: &'static str = include_str!("translations.json");
        let map: HashMap<String, String> = serde_json::from_str(raw).expect("translations.json");
        let mut english = HashMap::new();
        let mut russian = HashMap::new();
        let mut patterns = Vec::new();
        for (ru, en) in map {
            let ru: &'static str = Box::leak(ru.into_boxed_str());
            let en: &'static str = Box::leak(en.into_boxed_str());
            english.insert(ru, en);
            russian.entry(en).or_insert(ru);
            if let (Some(ru_pattern), Some(en_pattern)) = (Pattern::new(ru), Pattern::new(en)) {
                patterns.push((ru_pattern, en_pattern));
            }
        }
        // The most specific template wins: "Сервер моделей ответил {0}." before
        // "Сервер {0} ответил {1}.", whatever order the map yields.
        let literal = |pattern: &Pattern| pattern.parts.iter().map(|part| part.len()).sum::<usize>();
        patterns.sort_by(|(a, _), (b, _)| literal(b).cmp(&literal(a)).then(a.template.cmp(b.template)));
        Catalog { english, russian, patterns }
    })
}

pub fn set_english(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

fn fill(template: &str, values: &[String]) -> String {
    let mut text = template.to_string();
    for (index, value) in values.iter().enumerate() {
        text = text.replace(&format!("{{{index}}}"), value);
    }
    text
}

/// `source` in the interface language. Accepts either language and unknown text
/// (returned as is), so it is safe on any message.
pub fn translate(source: &str, to_english: bool) -> String {
    let catalog = catalog();
    if let Some(en) = catalog.english.get(source) {
        return if to_english { en.to_string() } else { source.to_string() };
    }
    if let Some(ru) = catalog.russian.get(source) {
        return if to_english { source.to_string() } else { ru.to_string() };
    }
    for (ru, en) in &catalog.patterns {
        for pattern in [ru, en] {
            if let Some(values) = pattern.capture(source) {
                let target = if to_english { en } else { ru };
                return fill(target.template, &values);
            }
        }
    }
    source.to_string()
}

/// A fixed string in the interface language.
pub fn t(source: &str) -> String {
    translate(source, english())
}

/// A `{0}`-template in the interface language, filled with `values`.
pub fn tf(template: &str, values: &[&dyn std::fmt::Display]) -> String {
    let values: Vec<String> = values.iter().map(ToString::to_string).collect();
    fill(&translate(template, english()), &values)
}

/// The system's preferred interface language: Russian or English.
pub fn system_english() -> bool {
    !sys_locale::get_locale().unwrap_or_default().to_lowercase().starts_with("ru")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_english_for_every_entry() {
        let has_cyrillic = |text: &str| text.chars().any(|c| ('А'..='я').contains(&c) || c == 'ё' || c == 'Ё');
        for (ru, en) in &catalog().english {
            assert!(!en.trim().is_empty(), "{ru}");
            assert!(!has_cyrillic(en), "{ru} → {en}");
        }
    }

    /// Every Russian string the interface can show has an English entry. Literals in
    /// `trace(...)` lines, comments, tests and prefix checks (`starts_with`) are not
    /// interface text; neither are literals that start in lower case (the trace convention).
    #[test]
    fn every_interface_string_is_translated() {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let code = source.split("#[cfg(test)]").next().unwrap();
            for line in code.lines() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("//") || line.contains("trace(") || line.contains("starts_with(") {
                    continue;
                }
                let mut rest = line;
                while let Some(open) = rest.find('"') {
                    let after = &rest[open + 1..];
                    let Some(close) = after.find('"') else { break };
                    let literal = &after[..close];
                    rest = &after[close + 1..];
                    let first = literal.trim_start().chars().next();
                    let cyrillic = literal.chars().any(|c| ('А'..='я').contains(&c) || c == 'ё' || c == 'Ё');
                    if !cyrillic || first.is_some_and(|c| c.is_lowercase()) {
                        continue;
                    }
                    // `format!` placeholders ({code}, {:?}) stand for `{0}`, `{1}`… as in the catalog.
                    let mut template = String::new();
                    let mut index = 0;
                    let mut chars = literal.chars().peekable();
                    while let Some(c) = chars.next() {
                        if c == '{' {
                            for c in chars.by_ref() {
                                if c == '}' {
                                    break;
                                }
                            }
                            template.push_str(&format!("{{{index}}}"));
                            index += 1;
                        } else {
                            template.push(c);
                        }
                    }
                    if !catalog().english.contains_key(template.as_str()) {
                        missing.push(format!("{}: {literal}", path.file_name().unwrap().to_string_lossy()));
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "no English for:\n{}", missing.join("\n"));
    }

    #[test]
    fn translates_plain_and_templated_messages_both_ways() {
        assert_eq!(translate("Готов к записи", true), "Ready to record");
        assert_eq!(translate("Ready to record", false), "Готов к записи");
        assert_eq!(translate("Сервер моделей ответил 503.", true), "The model server returned 503.");
        assert_eq!(
            translate("Разметка S140 v7 · приложение 0x27000.", true),
            "S140 v7 layout · application at 0x27000."
        );
        assert_eq!(translate("Пользовательский текст /my/project", true), "Пользовательский текст /my/project");
    }
}
