use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::models::ResourceProfile;

const PROFILES_FILENAME: &str = "profiles.json";

/// On-disk JSON wrapper for persisted CoreAlloc profiles and preferences.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProfileStore {
    pub version: u32,
    pub active_profile_index: usize,
    pub profiles: Vec<ResourceProfile>,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self {
            version: 1,
            active_profile_index: 0,
            profiles: ResourceProfile::builtin_presets(),
        }
    }
}

/// Returns the default OS-appropriate config file path for CoreAlloc profiles.
pub fn default_profiles_path() -> Option<PathBuf> {
    ProjectDirs::from("io", "dioxide", "CoreAlloc")
        .map(|dirs| dirs.config_dir().join(PROFILES_FILENAME))
}

/// Loads profiles from the default config directory, falling back to built-in presets if missing or unreadable.
pub fn load_default_store() -> ProfileStore {
    match default_profiles_path() {
        Some(path) if path.exists() => load_store_from_path(&path).unwrap_or_default(),
        _ => ProfileStore::default(),
    }
}

/// Saves profiles to the default config directory, creating parent directories if needed.
pub fn save_default_store(store: &ProfileStore) -> Result<PathBuf, String> {
    let path = default_profiles_path()
        .ok_or_else(|| "Unable to resolve OS config directory for CoreAlloc".to_string())?;
    save_store_to_path(&path, store)?;
    Ok(path)
}

/// Loads a `ProfileStore` from a specific JSON file path.
pub fn load_store_from_path(path: &Path) -> Result<ProfileStore, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
    let mut store: ProfileStore = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid profile JSON in {}: {}", path.display(), e))?;
    if store.profiles.is_empty() {
        store.profiles = ResourceProfile::builtin_presets();
    }
    if store.active_profile_index >= store.profiles.len() {
        store.active_profile_index = 0;
    }
    Ok(store)
}

/// Persists a `ProfileStore` atomically (write temp file then rename when possible) to `path`.
pub fn save_store_to_path(path: &Path, store: &ProfileStore) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {}: {}", parent.display(), e))?;
    }
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed to serialize profiles: {}", e))?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, &json)
        .map_err(|e| format!("Failed to write {}: {}", tmp_path.display(), e))?;
    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        // Fallback for filesystems where rename over existing file fails.
        fs::write(path, &json).map_err(|e| {
            format!(
                "Failed to replace {} (rename: {}, write: {})",
                path.display(),
                rename_err,
                e
            )
        })?;
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(())
}

/// Serializes a single `ResourceProfile` to pretty-printed JSON for clipboard/file export.
pub fn export_profile_json(profile: &ResourceProfile) -> Result<String, String> {
    serde_json::to_string_pretty(profile)
        .map_err(|e| format!("Failed to export profile JSON: {}", e))
}

/// Parses a single `ResourceProfile` from JSON text and validates basic fields.
pub fn import_profile_json(json: &str) -> Result<ResourceProfile, String> {
    let mut profile: ResourceProfile =
        serde_json::from_str(json).map_err(|e| format!("Invalid profile JSON: {}", e))?;
    if profile.name.trim().is_empty() {
        return Err("Imported profile must have a non-empty name".to_string());
    }
    if profile.id.trim().is_empty() {
        profile.id = profile
            .name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
    }
    profile.target_ram_total_pct = profile.target_ram_total_pct.clamp(10.0, 95.0);
    profile.game_ram_target_pct = profile.game_ram_target_pct.clamp(5.0, 90.0);
    for app in &mut profile.background_apps {
        app.ram_budget_pct = app.ram_budget_pct.clamp(1.0, 50.0);
        app.cpu_cap_pct = app.cpu_cap_pct.clamp(1.0, 100.0);
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppBudgetRule, PriorityClass};

    fn temp_test_file(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let pid = std::process::id();
        dir.push(format!("corealloc_test_{}_{}", pid, name));
        dir
    }

    #[test]
    fn round_trip_store_persistence() {
        let path = temp_test_file("store_round_trip.json");
        let _ = fs::remove_file(&path);

        let mut store = ProfileStore {
            active_profile_index: 1,
            ..ProfileStore::default()
        };
        store.profiles.push(ResourceProfile {
            id: "apex-night".to_string(),
            name: "Apex Night Mode".to_string(),
            description: "Custom Apex profile".to_string(),
            target_game_exe: "r5apex.exe".to_string(),
            target_game_display_name: "Apex Legends".to_string(),
            target_ram_total_pct: 50.0,
            game_ram_target_pct: 32.0,
            anti_cheat_safe_mode: true,
            auto_activate_on_game: true,
            enable_high_performance_power: true,
            reserved_game_cores: 6,
            background_apps: vec![AppBudgetRule {
                app_name: "Spotify".to_string(),
                exe_name: "Spotify.exe".to_string(),
                enabled: true,
                ram_budget_pct: 8.0,
                cpu_cap_pct: 7.0,
                pin_to_background_cores: true,
                efficiency_mode: true,
                priority_class: PriorityClass::Idle,
                trim_working_set: true,
            }],
        });

        save_store_to_path(&path, &store).expect("save should succeed");
        let loaded = load_store_from_path(&path).expect("load should succeed");
        assert_eq!(store, loaded);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn export_and_import_single_profile_round_trip() {
        let preset = ResourceProfile::builtin_presets()
            .into_iter()
            .next()
            .expect("presets should not be empty");
        let json = export_profile_json(&preset).expect("export should succeed");
        let imported = import_profile_json(&json).expect("import should succeed");
        assert_eq!(preset, imported);
    }

    #[test]
    fn import_rejects_empty_name_and_clamps_bounds() {
        let mut preset = ResourceProfile::builtin_presets().remove(0);
        preset.name = "   ".to_string();
        let bad_json = serde_json::to_string(&preset).unwrap();
        assert!(import_profile_json(&bad_json).is_err());

        preset.name = "Clamped Test".to_string();
        preset.target_ram_total_pct = 200.0;
        preset.background_apps[0].ram_budget_pct = 99.0;
        preset.background_apps[0].cpu_cap_pct = 0.0;
        let json = serde_json::to_string(&preset).unwrap();
        let imported = import_profile_json(&json).expect("clamped import should succeed");
        assert_eq!(imported.target_ram_total_pct, 95.0);
        assert_eq!(imported.background_apps[0].ram_budget_pct, 50.0);
        assert_eq!(imported.background_apps[0].cpu_cap_pct, 1.0);
    }
}
