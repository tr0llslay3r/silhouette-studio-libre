//! Local material/tool presets (blade depth, force, speed, passes), kept
//! as a plain JSON file -- the same one the Python version wrote. Nothing
//! here ever touches the network.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialPreset {
    pub name: String,
    #[serde(default = "default_depth")]
    pub blade_depth: u32,
    #[serde(default = "default_force")]
    pub force: u32,
    #[serde(default = "default_speed")]
    pub speed: u32,
    #[serde(default = "default_passes")]
    pub passes: u32,
}

fn default_depth() -> u32 {
    3
}
fn default_force() -> u32 {
    10
}
fn default_speed() -> u32 {
    5
}
fn default_passes() -> u32 {
    1
}

impl MaterialPreset {
    fn new(name: &str, blade_depth: u32, force: u32, speed: u32, passes: u32) -> Self {
        MaterialPreset {
            name: name.into(),
            blade_depth,
            force,
            speed,
            passes,
        }
    }
}

/// The presets a new installation starts with. Poli-Flex Turbo and Oracal
/// 751C use the Silhouette settings their dealer (plotterfolie.de) lists;
/// the flex film is cut mirrored.
pub fn builtin_defaults() -> Vec<MaterialPreset> {
    vec![
        MaterialPreset::new("Poli-Flex Turbo (Flex)", 2, 9, 8, 1),
        MaterialPreset::new("Oracal 751C (Vinyl)", 1, 5, 2, 1),
        MaterialPreset::new("Cardstock (light)", 2, 8, 8, 1),
        MaterialPreset::new("Cardstock (heavy)", 4, 15, 5, 1),
        MaterialPreset::new("Vinyl", 1, 6, 10, 1),
        MaterialPreset::new("Felt", 6, 25, 3, 2),
    ]
}

/// ~/.config/silhouette-studio-libre/materials.json (not XDG_CONFIG_HOME:
/// that's where the Python version kept it).
pub fn default_presets_path() -> PathBuf {
    crate::user_data::home_dir()
        .join(".config")
        .join(crate::user_data::APP_DIR_NAME)
        .join("materials.json")
}

/// The presets, writing the built-in ones on first use. An unreadable
/// file gives the built-in ones without overwriting it.
pub fn load_presets(path: &Path) -> Vec<MaterialPreset> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| builtin_defaults()),
        Err(_) => {
            let presets = builtin_defaults();
            let _ = save_presets(&presets, path);
            presets
        }
    }
}

pub fn save_presets(presets: &[MaterialPreset], path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(presets).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_writes_the_defaults_and_python_files_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/materials.json");
        assert_eq!(load_presets(&path), builtin_defaults());
        assert!(path.exists());

        // As json.dumps(indent=2) wrote it.
        std::fs::write(&path, "[\n  {\n    \"name\": \"Paper\",\n    \"blade_depth\": 1,\n    \"force\": 4,\n    \"speed\": 9,\n    \"passes\": 1\n  }\n]").unwrap();
        assert_eq!(
            load_presets(&path),
            vec![MaterialPreset::new("Paper", 1, 4, 9, 1)]
        );
    }
}
