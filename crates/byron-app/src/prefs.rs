//! What the desktop app remembers about this machine between launches: the
//! theme (B-47), the project to reopen (B-02) and where Story Lines' own
//! window was (B-49). Kept in `ui.json` beside `providers.json`. Never
//! project data and never a key, so not registry actions: an agent has no
//! use for the author's window layout.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "ui.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    /// `light` or `dark`.
    #[serde(default)]
    pub theme: Option<String>,
    /// The project open when the app last closed, reopened on launch.
    #[serde(default)]
    pub last_project: Option<String>,
    #[serde(default)]
    pub layout: Layout,
}

/// The saved layout. `None` for a window means it was not open.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub story_lines_window: Option<WindowPlace>,
}

/// A window's place in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Prefs {
    /// Read the preferences in `dir`. A missing or unreadable file is the
    /// defaults: a fresh machine, or one whose file was damaged.
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Write them to `dir`, replacing the file in one step.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let path: PathBuf = dir.join(FILE);
        let temp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&temp, text).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The project to reopen on launch, if it is still there.
    pub fn project_to_reopen(&self) -> Option<&str> {
        self.last_project
            .as_deref()
            .filter(|path| Path::new(path).join("byron.json").is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_and_a_bad_file_is_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Prefs::load(dir.path()), Prefs::default());
        let project = dir.path().join("p.byron");
        std::fs::create_dir_all(&project).unwrap();
        let prefs = Prefs {
            theme: Some("dark".into()),
            last_project: Some(project.to_string_lossy().into_owned()),
            layout: Layout {
                story_lines_window: Some(WindowPlace {
                    x: 1920.0,
                    y: 40.0,
                    width: 1000.0,
                    height: 620.0,
                }),
            },
        };
        prefs.save(dir.path()).unwrap();
        let back = Prefs::load(dir.path());
        assert_eq!(back, prefs);
        // A folder that is not a project is not reopened.
        assert_eq!(back.project_to_reopen(), None);
        std::fs::write(project.join("byron.json"), "{}").unwrap();
        assert!(back.project_to_reopen().is_some());

        std::fs::write(dir.path().join(FILE), "not json").unwrap();
        assert_eq!(Prefs::load(dir.path()), Prefs::default());
    }
}
