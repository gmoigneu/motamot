// SPDX-License-Identifier: AGPL-3.0-only
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    French,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    #[default]
    System,
    English,
    French,
}

impl Preference {
    pub fn language(self, system: Language) -> Language {
        match self {
            Self::System => system,
            Self::English => Language::English,
            Self::French => Language::French,
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::English => "en",
            Self::French => "fr",
        }
    }
    fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "system" => Some(Self::System),
            "en" => Some(Self::English),
            "fr" => Some(Self::French),
            _ => None,
        }
    }
}

#[cfg(windows)]
pub fn system_language() -> Language {
    // The primary language is stored in the low ten bits of the Windows UI language ID.
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    if id & 0x03ff == 0x0c {
        Language::French
    } else {
        Language::English
    }
}

#[cfg(not(windows))]
pub fn system_language() -> Language {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    language_from_locale(&locale)
}

#[cfg(any(not(windows), test))]
fn language_from_locale(locale: &str) -> Language {
    let primary = locale.split(['-', '_', '.', '@']).next().unwrap_or("");
    if primary.eq_ignore_ascii_case("fr") {
        Language::French
    } else {
        Language::English
    }
}

fn settings_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let root = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let root = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    root.map(|path| path.join("MotAMot").join("ui-language"))
}

pub fn load() -> Preference {
    settings_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|value| Preference::parse(&value))
        .unwrap_or_default()
}

pub fn save(preference: Preference) -> io::Result<()> {
    let path = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No settings directory"))?;
    save_to(&path, preference)
}

fn save_to(path: &std::path::Path, preference: Preference) -> io::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No settings directory"))?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(preference.code().as_bytes())?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub fn tr(language: Language, english: &str) -> &str {
    use std::{collections::HashMap, sync::OnceLock};
    static ENGLISH: OnceLock<HashMap<String, String>> = OnceLock::new();
    static FRENCH: OnceLock<HashMap<String, String>> = OnceLock::new();
    let catalog = match language {
        Language::English => ENGLISH.get_or_init(|| {
            serde_json::from_str(include_str!("../locales/en.json"))
                .expect("valid English translations")
        }),
        Language::French => FRENCH.get_or_init(|| {
            serde_json::from_str(include_str!("../locales/fr.json"))
                .expect("valid French translations")
        }),
    };
    catalog.get(english).map(String::as_str).unwrap_or(english)
}

fn format_translation(language: Language, template: &str, values: &[(&str, &str)]) -> String {
    let mut rendered = String::new();
    let mut remaining = tr(language, template);
    while let Some(start) = remaining.find('{') {
        rendered.push_str(&remaining[..start]);
        let after_open = &remaining[start + 1..];
        let Some(end) = after_open.find('}') else {
            rendered.push_str(&remaining[start..]);
            return rendered;
        };
        let name = &after_open[..end];
        if let Some((_, value)) = values.iter().find(|(key, _)| *key == name) {
            rendered.push_str(value);
        } else {
            rendered.push('{');
            rendered.push_str(name);
            rendered.push('}');
        }
        remaining = &after_open[end + 1..];
    }
    rendered.push_str(remaining);
    rendered
}

pub fn chunk_progress(language: Language, processed: usize, total: usize) -> String {
    format_translation(
        language,
        "Chunks processed {processed}/{total}",
        &[
            ("processed", &processed.to_string()),
            ("total", &total.to_string()),
        ],
    )
}

pub fn status(language: Language, message: &str) -> String {
    if language == Language::English {
        return tr(language, message).to_owned();
    }
    let translated = tr(language, message);
    if translated != message {
        return translated.to_owned();
    }
    for (prefix, template, name) in [
        ("Saved to ", "Saved to {path}", "path"),
        (
            "Could not save Markdown: ",
            "Could not save Markdown: {error}",
            "error",
        ),
        (
            "Could not start the upload worker: ",
            "Could not start the upload worker: {error}",
            "error",
        ),
        (
            "Could not start the summary worker: ",
            "Could not start the summary worker: {error}",
            "error",
        ),
    ] {
        if let Some(rest) = message.strip_prefix(prefix) {
            return format_translation(language, template, &[(name, rest)]);
        }
    }
    translate_worker(language, message)
}

fn translate_worker(language: Language, message: &str) -> String {
    let translate_end = |text: &str| -> String {
        if let Some(rest) = text.strip_prefix("Rate limited. Retrying in ") {
            return format_translation(
                language,
                "Rate limited. Retrying in {details}",
                &[("details", rest)],
            );
        }
        if let Some(rest) = text.strip_prefix("OpenAI rate limit reached. Wait at least ")
            && let Some(seconds) = rest.strip_suffix(" seconds before retrying.")
        {
            return format_translation(
                language,
                "OpenAI rate limit reached. Wait at least {seconds} seconds before retrying.",
                &[("seconds", seconds)],
            );
        }
        if let Some(rest) = text.strip_prefix("Cannot open MP3: ") {
            return format_translation(language, "Cannot open MP3: {error}", &[("error", rest)]);
        }
        tr(language, text).to_owned()
    };
    if let Some(rest) = message.strip_prefix("Summary could not be generated: ") {
        return format_translation(
            language,
            "Summary could not be generated: {error}",
            &[("error", &translate_end(rest))],
        );
    }
    if let Some(rest) = message.strip_prefix("Cleanup stopped: ") {
        let rest = rest
            .strip_suffix(" You can still save the original transcript.")
            .unwrap_or(rest);
        return format_translation(
            language,
            "Cleanup stopped: {error} You can still save the original transcript.",
            &[("error", &translate_end(rest))],
        );
    }
    for (prefix, template) in [
        (
            "Summarizing transcript — Section ",
            "Summarizing transcript — Section {part}",
        ),
        (
            "Cleaning transcript text — Section ",
            "Cleaning transcript text — Section {part}",
        ),
    ] {
        if let Some(rest) = message.strip_prefix(prefix) {
            return format_translation(language, template, &[("part", rest)]);
        }
    }
    if let Some(rest) = message.strip_prefix("File ")
        && let Some((label, end)) = rest.rsplit_once(" — ")
    {
        let label = if let Some((file, chunk)) = label.rsplit_once(" — Chunk ") {
            format_translation(
                language,
                "{file} — Chunk {chunk}",
                &[("file", file), ("chunk", chunk)],
            )
        } else {
            label.to_owned()
        };
        let end = translate_end(end);
        return format_translation(
            language,
            "File {label} — {detail}",
            &[("label", &label), ("detail", &end)],
        );
    }
    translate_end(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_language_and_respects_explicit_preference() {
        assert_eq!(language_from_locale("fr_CA.UTF-8"), Language::French);
        assert_eq!(language_from_locale("FR-fr"), Language::French);
        assert_eq!(language_from_locale("en_US.UTF-8"), Language::English);
        assert_eq!(language_from_locale("frisian"), Language::English);
        assert_eq!(
            Preference::System.language(Language::French),
            Language::French
        );
        assert_eq!(
            Preference::English.language(Language::French),
            Language::English
        );
    }
    #[test]
    fn preference_roundtrips_and_bad_values_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings").join("ui-language");
        for preference in [Preference::System, Preference::English, Preference::French] {
            save_to(&path, preference).unwrap();
            assert_eq!(
                Preference::parse(&fs::read_to_string(&path).unwrap()),
                Some(preference)
            );
        }
        assert_eq!(Preference::parse("invalid"), None);
    }
    #[test]
    fn translates_chunk_progress() {
        assert_eq!(
            chunk_progress(Language::English, 0, 3),
            "Chunks processed 0/3"
        );
        assert_eq!(
            chunk_progress(Language::French, 1, 3),
            "Segments traités 1/3"
        );
    }

    #[test]
    fn translates_worker_status_without_altering_filename() {
        assert_eq!(
            status(
                Language::French,
                "File 1/1: résumé anglais.mp3 — Chunk 1 — Transcribing…"
            ),
            "Fichier 1/1: résumé anglais.mp3 — Segment 1 — Transcription en cours…"
        );
        assert_eq!(
            status(
                Language::French,
                "Summary could not be generated: OpenAI returned no text."
            ),
            "Impossible de générer le résumé : OpenAI n’a renvoyé aucun texte."
        );
        assert_eq!(
            status(
                Language::French,
                "File 1/1: {detail}.mp3 — Preparing audio…"
            ),
            "Fichier 1/1: {detail}.mp3 — Préparation de l’audio…"
        );
    }

    #[test]
    fn both_translation_files_contain_the_same_keys_and_placeholders() {
        use std::collections::BTreeMap;
        let english: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../locales/en.json")).unwrap();
        let french: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../locales/fr.json")).unwrap();
        assert_eq!(
            english.keys().collect::<Vec<_>>(),
            french.keys().collect::<Vec<_>>()
        );
        for (key, value) in &english {
            assert_eq!(key, value, "English key must match its source text");
            let placeholders = |text: &str| -> Vec<String> {
                let mut found = Vec::new();
                let mut remaining = text;
                while let Some(start) = remaining.find('{') {
                    let after = &remaining[start + 1..];
                    let Some(end) = after.find('}') else { break };
                    found.push(after[..end].to_owned());
                    remaining = &after[end + 1..];
                }
                found.sort();
                found
            };
            assert_eq!(
                placeholders(key),
                placeholders(&french[key]),
                "placeholder mismatch for {key}"
            );
        }
    }
}
