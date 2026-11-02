//! The app's settings (PRD §9.2): theme, default method and verify, reduced motion. One small JSON file, written
//! atomically. A broken file never stops the app: it gives the defaults and a notice, and stays until the next save.

use std::io::Write;
use std::path::{Path, PathBuf};

use blankslate_core::protocol::{Method, Verify};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub method: Method,
    /// `None`: the method's own default (full for zero and random, sampled for the others).
    pub verify: Option<Verify>,
    pub reduce_motion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            method: Method::Zero,
            verify: None,
            reduce_motion: false,
        }
    }
}

/// What `get_settings` returns. `notice` is set only when the file exists but could not be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Loaded {
    pub settings: Settings,
    pub notice: Option<String>,
}

/// `$XDG_CONFIG_HOME/blankslate/settings.json`, else `$HOME/.config/blankslate/settings.json`. An empty or relative
/// `XDG_CONFIG_HOME` is ignored, as the XDG specification says (the same rule as the history path).
#[must_use]
pub fn settings_path(xdg_config_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let base = match xdg_config_home {
        Some(x) if x.starts_with('/') => PathBuf::from(x),
        _ => PathBuf::from(home.filter(|h| !h.is_empty())?).join(".config"),
    };
    Some(base.join("blankslate/settings.json"))
}

/// The path from the environment.
#[must_use]
pub fn env_path() -> Option<PathBuf> {
    settings_path(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    )
}

/// Reads the file. Missing: the defaults, no notice. Unreadable or corrupt: the defaults and a notice. Unknown fields
/// in an otherwise valid file are ignored.
#[must_use]
pub fn load(path: Option<&Path>) -> Loaded {
    let defaults = |notice: Option<String>| Loaded {
        settings: Settings::default(),
        notice,
    };
    let Some(path) = path else {
        return defaults(Some("Settings cannot be saved: no home directory.".into()));
    };
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) => Loaded { settings, notice: None },
            Err(_) => defaults(Some(format!(
                "The settings file {} is damaged; defaults are in use until you change a setting.",
                path.display()
            ))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => defaults(None),
        Err(e) => defaults(Some(format!(
            "Could not read {}: {e}; defaults are in use.",
            path.display()
        ))),
    }
}

/// Writes the file atomically: a temp file in the same directory, flushed, then renamed over the target.
///
/// # Errors
/// The message to show when the file cannot be written.
pub fn save(path: Option<&Path>, settings: &Settings) -> Result<(), String> {
    let path = path.ok_or_else(|| "Settings cannot be saved: no home directory.".to_string())?;
    let fail = |e: std::io::Error| format!("Could not save settings to {}: {e}", path.display());
    let dir = path
        .parent()
        .ok_or_else(|| "Settings path has no directory.".to_string())?;
    std::fs::create_dir_all(dir).map_err(fail)?;
    let tmp = dir.join("settings.json.tmp");
    let mut text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    text.push('\n');
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bs-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn path_prefers_an_absolute_xdg_config_home() {
        let p = |x, h| settings_path(x, h).map(|p| p.display().to_string());
        assert_eq!(p(Some("/x"), Some("/h")).unwrap(), "/x/blankslate/settings.json");
        assert_eq!(p(None, Some("/h")).unwrap(), "/h/.config/blankslate/settings.json");
        assert_eq!(p(Some(""), Some("/h")).unwrap(), "/h/.config/blankslate/settings.json");
        assert_eq!(
            p(Some("rel"), Some("/h")).unwrap(),
            "/h/.config/blankslate/settings.json"
        );
        assert_eq!(p(None, None), None);
        assert_eq!(p(None, Some("")), None);
    }

    #[test]
    fn a_missing_file_gives_the_defaults_and_no_notice() {
        let loaded = load(Some(&dir("missing").join("blankslate/settings.json")));
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.notice, None);
    }

    #[test]
    fn settings_round_trip_and_the_save_leaves_no_temp_file() {
        let d = dir("round");
        let path = d.join("blankslate/settings.json");
        let s = Settings {
            theme: Theme::Dark,
            method: Method::Multipass,
            verify: Some(Verify::Sampled),
            reduce_motion: true,
        };
        save(Some(&path), &s).unwrap();
        assert_eq!(
            load(Some(&path)),
            Loaded {
                settings: s.clone(),
                notice: None
            }
        );
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["settings.json"]);
        // A second save replaces the first.
        let t = Settings {
            theme: Theme::Light,
            ..s
        };
        save(Some(&path), &t).unwrap();
        assert_eq!(load(Some(&path)).settings, t);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_corrupt_file_gives_the_defaults_and_a_notice_and_is_left_in_place() {
        let d = dir("corrupt");
        let path = d.join("settings.json");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        let loaded = load(Some(&path));
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.notice.as_deref().unwrap().contains("damaged"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        // The next save replaces it, and the notice is gone.
        save(Some(&path), &Settings::default()).unwrap();
        assert_eq!(load(Some(&path)).notice, None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let d = dir("fields");
        let path = d.join("settings.json");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&path, r#"{"theme":"dark","from_the_future":1}"#).unwrap();
        let loaded = load(Some(&path));
        assert_eq!(loaded.notice, None);
        assert_eq!(loaded.settings.theme, Theme::Dark);
        assert_eq!(loaded.settings.method, Method::Zero);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn without_a_home_the_defaults_load_with_a_notice_and_saving_fails() {
        assert!(load(None).notice.is_some());
        assert!(save(None, &Settings::default()).is_err());
    }
}
