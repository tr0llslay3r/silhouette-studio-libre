//! Where the app keeps its own small files, all local and in the same
//! places and formats as the Python version: settings and the recent-files
//! list (config), autosaved copies of unsaved work for crash recovery
//! (state). Follows the XDG base directory spec.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub const APP_DIR_NAME: &str = "silhouette-studio-libre";
pub const MAX_RECENT_FILES: usize = 10;

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg_dir(variable: &str, fallback: &str) -> PathBuf {
    let base = match std::env::var_os(variable).map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        _ => home_dir().join(fallback),
    };
    base.join(APP_DIR_NAME)
}

pub fn config_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

pub fn state_dir() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state")
}

fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// write(temporary_path), then move it into place: a crash mid-write
/// leaves the previous file intact rather than half of a new one.
pub fn write_atomically(
    path: &Path,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = path.with_file_name(format!(".{name}.{}.tmp", short_id()));
    let result = write(&temporary).and_then(|_| std::fs::rename(&temporary, path));
    let _ = std::fs::remove_file(&temporary);
    result
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// -- settings -------------------------------------------------------------------------

/// settings.json: a flat JSON object. Unknown keys are kept.
pub struct Settings {
    pub path: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            path: config_dir().join("settings.json"),
        }
    }
}

impl Settings {
    fn read(&self) -> serde_json::Map<String, Value> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.read().get(key).cloned()
    }

    pub fn set(&self, key: &str, value: Value) -> std::io::Result<()> {
        let mut settings = self.read();
        settings.insert(key.to_string(), value);
        let text = serde_json::to_string_pretty(&Value::Object(settings)).unwrap();
        write_atomically(&self.path, |tmp| std::fs::write(tmp, text))
    }
}

/// "system" (follow the desktop) or a language code.
pub const SYSTEM_LANGUAGE: &str = "system";
/// Language code -> its own name (shown untranslated, so it's findable
/// whatever language the interface is in).
pub const LANGUAGE_NAMES: [(&str, &str); 2] = [("en", "English"), ("de", "Deutsch")];

impl Settings {
    pub fn language(&self) -> String {
        match self
            .get("language")
            .and_then(|v| v.as_str().map(String::from))
        {
            Some(value)
                if value == SYSTEM_LANGUAGE
                    || LANGUAGE_NAMES.iter().any(|(code, _)| *code == value) =>
            {
                value
            }
            _ => SYSTEM_LANGUAGE.to_string(),
        }
    }

    pub fn set_language(&self, value: &str) -> std::io::Result<()> {
        self.set("language", json!(value))
    }
}

/// The language to use: the setting, or for "system" the desktop's
/// (LANGUAGE, LC_ALL, LC_MESSAGES, LANG), English if we don't have it.
pub fn effective_language(setting: &str, desktop_languages: &[String]) -> String {
    if setting != SYSTEM_LANGUAGE {
        return setting.to_string();
    }
    for name in desktop_languages {
        let code = name
            .replace('_', "-")
            .split(['-', '.', '@'])
            .next()
            .unwrap_or("")
            .to_lowercase();
        if LANGUAGE_NAMES.iter().any(|(c, _)| *c == code) {
            return code;
        }
    }
    "en".to_string()
}

pub fn desktop_languages() -> Vec<String> {
    let mut languages = Vec::new();
    if let Ok(list) = std::env::var("LANGUAGE") {
        languages.extend(list.split(':').filter(|s| !s.is_empty()).map(String::from));
    }
    for variable in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(variable)
            && !value.is_empty()
        {
            languages.push(value);
            break;
        }
    }
    languages
}

// -- recent files -------------------------------------------------------------------

/// Most recently opened/saved projects, newest first. Re-read from disk on
/// every access, so several open windows share one list.
pub struct RecentFiles {
    pub path: PathBuf,
}

impl Default for RecentFiles {
    fn default() -> Self {
        RecentFiles {
            path: config_dir().join("recent-files.json"),
        }
    }
}

impl RecentFiles {
    pub fn entries(&self) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else {
            return Vec::new();
        };
        items
            .into_iter()
            .filter_map(|v| v.as_str().map(String::from))
            .take(MAX_RECENT_FILES)
            .collect()
    }

    fn store(&self, entries: &[String]) {
        let entries: Vec<&String> = entries.iter().take(MAX_RECENT_FILES).collect();
        let text = serde_json::to_string_pretty(&entries).unwrap();
        // A recent-files list isn't worth bothering the user about.
        let _ = write_atomically(&self.path, |tmp| std::fs::write(tmp, text));
    }

    pub fn add(&self, file_path: &Path) {
        let absolute = std::path::absolute(file_path).unwrap_or_else(|_| file_path.to_path_buf());
        let entry = absolute.to_string_lossy().into_owned();
        let mut entries = vec![entry.clone()];
        entries.extend(self.entries().into_iter().filter(|e| *e != entry));
        self.store(&entries);
    }

    pub fn remove(&self, file_path: &str) {
        let entries: Vec<String> = self
            .entries()
            .into_iter()
            .filter(|e| e != file_path)
            .collect();
        self.store(&entries);
    }

    pub fn clear(&self) {
        self.store(&[]);
    }
}

// -- crash recovery ---------------------------------------------------------------

/// Autosaved work left behind by a session that didn't end cleanly.
#[derive(Clone, Debug, PartialEq)]
pub struct RecoveryEntry {
    /// The autosaved project (SVG).
    pub project_path: PathBuf,
    /// The file it was being edited as, if any.
    pub original_path: Option<String>,
    /// Seconds since the epoch.
    pub saved_at: f64,
}

impl RecoveryEntry {
    pub fn discard(&self) {
        let _ = std::fs::remove_file(&self.project_path);
        let _ = std::fs::remove_file(meta_path(&self.project_path));
    }
}

fn meta_path(project_path: &Path) -> PathBuf {
    project_path.with_extension("json")
}

pub fn process_alive(pid: u32) -> bool {
    pid == std::process::id() || Path::new(&format!("/proc/{pid}")).exists()
}

/// One window's autosave slot, named after the process id, so a later
/// start can tell a crashed session's leftovers (process gone) from those
/// of another window that is still open.
pub struct RecoveryFile {
    pub project_path: PathBuf,
}

impl RecoveryFile {
    pub fn new(directory: Option<PathBuf>) -> Self {
        let directory = directory.unwrap_or_else(|| state_dir().join("recovery"));
        RecoveryFile {
            project_path: directory.join(format!("{}-{}.svg", std::process::id(), short_id())),
        }
    }

    /// `save_project(path)` writes the project to path.
    pub fn write(
        &self,
        save_project: impl FnOnce(&Path) -> std::io::Result<()>,
        original_path: Option<&str>,
    ) -> std::io::Result<()> {
        write_atomically(&self.project_path, save_project)?;
        let meta =
            json!({"original_path": original_path, "saved_at": now(), "pid": std::process::id()})
                .to_string();
        write_atomically(&meta_path(&self.project_path), |tmp| {
            std::fs::write(tmp, meta)
        })
    }

    pub fn discard(&self) {
        let _ = std::fs::remove_file(&self.project_path);
        let _ = std::fs::remove_file(meta_path(&self.project_path));
    }

    pub fn exists(&self) -> bool {
        self.project_path.exists()
    }
}

/// Autosaves whose session is gone (crashed or killed), newest first.
/// Those of sessions still running are left alone.
pub fn find_orphaned_recoveries(directory: Option<PathBuf>) -> Vec<RecoveryEntry> {
    let directory = directory.unwrap_or_else(|| state_dir().join("recovery"));
    let Ok(dir) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in dir.flatten() {
        let project_path = item.path();
        if project_path.extension().and_then(|e| e.to_str()) != Some("svg") {
            continue;
        }
        let stem = project_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let Ok(pid) = stem.split('-').next().unwrap_or("").parse::<u32>() else {
            continue;
        };
        if process_alive(pid) {
            continue;
        }
        let modified = item.metadata().ok().and_then(|m| m.modified().ok());
        let mut saved_at = modified
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        let mut original_path = None;
        if let Some(meta) = std::fs::read_to_string(meta_path(&project_path))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        {
            original_path = meta
                .get("original_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(String::from);
            saved_at = meta
                .get("saved_at")
                .and_then(Value::as_f64)
                .unwrap_or(saved_at);
        }
        entries.push(RecoveryEntry {
            project_path,
            original_path,
            saved_at,
        });
    }
    entries.sort_by(|a, b| b.saved_at.total_cmp(&a.saved_at));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_newest_first_without_duplicates_and_capped() {
        let dir = tempfile::tempdir().unwrap();
        let recent = RecentFiles {
            path: dir.path().join("recent-files.json"),
        };
        assert!(recent.entries().is_empty());
        for i in 0..12 {
            recent.add(Path::new(&format!("/tmp/p{i}.svg")));
        }
        recent.add(Path::new("/tmp/p5.svg"));
        let entries = recent.entries();
        assert_eq!(entries.len(), MAX_RECENT_FILES);
        assert_eq!(entries[0], "/tmp/p5.svg");
        assert_eq!(entries.iter().filter(|e| *e == "/tmp/p5.svg").count(), 1);
        recent.remove("/tmp/p5.svg");
        assert_eq!(recent.entries()[0], "/tmp/p11.svg");
        recent.clear();
        assert!(recent.entries().is_empty());
    }

    #[test]
    fn corrupt_recent_files_list_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let recent = RecentFiles {
            path: dir.path().join("recent-files.json"),
        };
        std::fs::write(&recent.path, "{not json").unwrap();
        assert!(recent.entries().is_empty());
    }

    #[test]
    fn recovery_of_a_gone_process_is_found_and_a_live_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let own = RecoveryFile::new(Some(dir.path().to_path_buf()));
        own.write(|p| std::fs::write(p, "<svg/>"), Some("/home/me/design.svg"))
            .unwrap();
        assert!(own.exists());
        assert!(find_orphaned_recoveries(Some(dir.path().to_path_buf())).is_empty());

        // As the Python version wrote it, for a process that no longer exists.
        let gone = dir.path().join("999999999-abcd1234.svg");
        std::fs::write(&gone, "<svg/>").unwrap();
        std::fs::write(
            gone.with_extension("json"),
            r#"{"original_path": null, "saved_at": 1700000000.5, "pid": 999999999}"#,
        )
        .unwrap();
        let found = find_orphaned_recoveries(Some(dir.path().to_path_buf()));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].original_path, None);
        assert_eq!(found[0].saved_at, 1700000000.5);
        found[0].discard();
        assert!(!gone.exists());
        own.discard();
        assert!(!own.exists());
    }

    #[test]
    fn settings_keep_other_keys_and_language_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            path: dir.path().join("settings.json"),
        };
        assert_eq!(settings.language(), SYSTEM_LANGUAGE);
        settings.set("other", json!(5)).unwrap();
        settings.set_language("de").unwrap();
        assert_eq!(settings.language(), "de");
        assert_eq!(settings.get("other"), Some(json!(5)));
        settings.set_language("xx").unwrap();
        assert_eq!(settings.language(), SYSTEM_LANGUAGE);
    }

    #[test]
    fn effective_language_follows_the_desktop() {
        assert_eq!(effective_language("en", &["de_DE.UTF-8".into()]), "en");
        assert_eq!(effective_language("system", &["de_DE.UTF-8".into()]), "de");
        assert_eq!(
            effective_language("system", &["fr_FR".into(), "de".into()]),
            "de"
        );
        assert_eq!(effective_language("system", &["fr_FR".into()]), "en");
    }
}
