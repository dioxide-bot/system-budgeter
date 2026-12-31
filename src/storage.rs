use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::branding::{APP_NAME, APP_REGISTRY_VALUE, LEGACY_REGISTRY_VALUE};
use crate::models::{AppSettings, CoreMask, ProcessCoreRule, ResourceProfile};

const PROFILES_FILENAME: &str = "profiles.json";
pub const CURRENT_STORE_VERSION: u32 = 2;

fn default_store_version() -> u32 {
    1
}

/// On-disk JSON wrapper for persisted System Budgeter profiles, custom core masks, and settings.
///
/// Fully backward-compatible with v1.0.0 and v2.0.0 `profiles.json` files (missing `core_masks`,
/// `process_core_rules`, `custom_core_indices`, and `settings` fields automatically fall back to clean defaults).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProfileStore {
    #[serde(default = "default_store_version")]
    pub version: u32,
    #[serde(default)]
    pub active_profile_index: usize,
    #[serde(default)]
    pub profiles: Vec<ResourceProfile>,
    /// User-defined custom CPU Core Masks (built-in topology masks are generated dynamically).
    #[serde(default)]
    pub core_masks: Vec<CoreMask>,
    /// Persistent per-executable CPU core assignment rules (CPU Set Setter style).
    #[serde(default)]
    pub process_core_rules: Vec<ProcessCoreRule>,
    /// Application background tray, startup, and enforcement settings.
    #[serde(default)]
    pub settings: AppSettings,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self {
            version: CURRENT_STORE_VERSION,
            active_profile_index: 0,
            profiles: ResourceProfile::builtin_presets(),
            core_masks: Vec::new(),
            process_core_rules: Vec::new(),
            settings: AppSettings::default(),
        }
    }
}

/// Returns the default OS-appropriate config file path for System Budgeter profiles.
pub fn default_profiles_path() -> Option<PathBuf> {
    ProjectDirs::from("io", "dioxide", APP_REGISTRY_VALUE)
        .map(|dirs| dirs.config_dir().join(PROFILES_FILENAME))
}

/// Returns the legacy CoreAlloc config file path for automatic migration on first launch.
pub fn legacy_profiles_path() -> Option<PathBuf> {
    ProjectDirs::from("io", "dioxide", LEGACY_REGISTRY_VALUE)
        .map(|dirs| dirs.config_dir().join(PROFILES_FILENAME))
}

/// Loads profiles from `primary` if present, otherwise falls back to `legacy`, otherwise defaults.
pub fn load_store_with_fallback(primary: Option<&Path>, legacy: Option<&Path>) -> ProfileStore {
    if let Some(path) = primary {
        if path.exists() {
            return load_store_from_path(path).unwrap_or_default();
        }
    }
    if let Some(legacy_path) = legacy {
        if legacy_path.exists() {
            return load_store_from_path(legacy_path).unwrap_or_default();
        }
    }
    ProfileStore::default()
}

/// Loads profiles from the default config directory, falling back to legacy CoreAlloc config
/// if the new path does not exist yet, or built-in presets if neither exists.
pub fn load_default_store() -> ProfileStore {
    let primary = default_profiles_path();
    let legacy = legacy_profiles_path();
    load_store_with_fallback(primary.as_deref(), legacy.as_deref())
}

/// Saves profiles, custom core masks, process core rules, and settings to the default config directory,
/// creating parent directories if needed.
pub fn save_default_store(store: &ProfileStore) -> Result<PathBuf, String> {
    let path = default_profiles_path()
        .ok_or_else(|| format!("Unable to resolve OS config directory for {}", APP_NAME))?;
    save_store_to_path(&path, store)?;
    Ok(path)
}

/// Loads a `ProfileStore` from a specific JSON file path.
pub fn load_store_from_path(path: &Path) -> Result<ProfileStore, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
    load_store_from_str(&raw)
        .map_err(|e| format!("Invalid profile JSON in {}: {}", path.display(), e))
}

/// Parses and validates a `ProfileStore` directly from a JSON string (supports v1.0.0, v2.0.0, and v2.1.0 schemas).
pub fn load_store_from_str(raw: &str) -> Result<ProfileStore, String> {
    let mut store: ProfileStore =
        serde_json::from_str(raw).map_err(|e| format!("JSON parse error: {}", e))?;
    if store.profiles.is_empty() {
        store.profiles = ResourceProfile::builtin_presets();
    }
    if store.active_profile_index >= store.profiles.len() {
        store.active_profile_index = 0;
    }
    store
        .core_masks
        .retain(|m| !m.is_builtin && !m.id.trim().is_empty() && !m.name.trim().is_empty());
    store
        .process_core_rules
        .retain(|r| !r.exe_name.trim().is_empty());
    for rule in &mut store.process_core_rules {
        rule.exe_name = rule.exe_name.trim().to_string();
        rule.core_indices.sort_unstable();
        rule.core_indices.dedup();
    }
    store.settings.background_tick_ms = store.settings.background_tick_ms.clamp(250, 10_000);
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
    use crate::models::{AppBudgetRule, CoreRestrictionMode, PriorityClass};

    fn temp_test_file(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let pid = std::process::id();
        dir.push(format!("sysbudget_test_{}_{}", pid, name));
        dir
    }

    #[test]
    fn legacy_fallback_loads_when_primary_missing() {
        let primary = temp_test_file("primary_missing.json");
        let legacy = temp_test_file("legacy_present.json");
        let _ = fs::remove_file(&primary);
        let _ = fs::remove_file(&legacy);

        let legacy_store = ProfileStore {
            active_profile_index: 1,
            settings: AppSettings {
                start_minimized: true,
                ..AppSettings::default()
            },
            ..ProfileStore::default()
        };
        save_store_to_path(&legacy, &legacy_store).expect("legacy save should succeed");

        let loaded = load_store_with_fallback(Some(&primary), Some(&legacy));
        assert_eq!(loaded.active_profile_index, 1);
        assert!(loaded.settings.start_minimized);

        // Once primary exists, primary takes precedence over legacy.
        let primary_store = ProfileStore {
            active_profile_index: 2,
            settings: AppSettings {
                start_minimized: false,
                ..AppSettings::default()
            },
            ..ProfileStore::default()
        };
        save_store_to_path(&primary, &primary_store).expect("primary save should succeed");

        let loaded_primary = load_store_with_fallback(Some(&primary), Some(&legacy));
        assert_eq!(loaded_primary.active_profile_index, 2);
        assert!(!loaded_primary.settings.start_minimized);

        let _ = fs::remove_file(&primary);
        let _ = fs::remove_file(&legacy);
    }

    #[test]
    fn round_trip_store_persistence() {
        let path = temp_test_file("store_round_trip.json");
        let _ = fs::remove_file(&path);

        let mut store = ProfileStore {
            active_profile_index: 1,
            settings: AppSettings {
                minimize_to_tray_on_close: true,
                start_minimized: true,
                start_with_windows: false,
                clear_masks_on_exit: false,
                allow_cpu_set_on_games: true,
                background_tick_ms: 750,
            },
            core_masks: vec![CoreMask {
                id: "custom_stream".to_string(),
                name: "OBS Stream Cores".to_string(),
                description: "Last 4 E-cores for encoding".to_string(),
                core_indices: vec![12, 13, 14, 15],
                mode: CoreRestrictionMode::CpuSet,
                is_builtin: false,
            }],
            process_core_rules: vec![ProcessCoreRule {
                exe_name: "obs64.exe".to_string(),
                core_indices: vec![10, 11, 14, 15],
                mode: CoreRestrictionMode::CpuSet,
                enabled: true,
            }],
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
            game_core_mask_id: Some("builtin_p_cores".to_string()),
            game_core_mode: CoreRestrictionMode::CpuSet,
            game_custom_core_indices: vec![0, 1, 2, 3, 4, 5],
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
                core_mask_id: Some("custom_stream".to_string()),
                core_mode: CoreRestrictionMode::Affinity,
                custom_core_indices: vec![12, 13],
            }],
        });

        save_store_to_path(&path, &store).expect("save should succeed");
        let loaded = load_store_from_path(&path).expect("load should succeed");
        assert_eq!(store, loaded);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn loads_v1_json_backward_compatibly() {
        let v1_json = r#"{
            "version": 1,
            "active_profile_index": 0,
            "profiles": [
                {
                    "id": "valorant-v1",
                    "name": "Valorant v1",
                    "description": "Legacy v1.0.0 profile",
                    "target_game_exe": "VALORANT-Win64-Shipping.exe",
                    "target_game_display_name": "Valorant",
                    "target_ram_total_pct": 45.0,
                    "game_ram_target_pct": 27.0,
                    "anti_cheat_safe_mode": true,
                    "auto_activate_on_game": true,
                    "enable_high_performance_power": true,
                    "reserved_game_cores": 0,
                    "background_apps": [
                        {
                            "app_name": "Spotify",
                            "exe_name": "Spotify.exe",
                            "enabled": true,
                            "ram_budget_pct": 9.0,
                            "cpu_cap_pct": 8.0,
                            "pin_to_background_cores": true,
                            "efficiency_mode": true,
                            "priority_class": "BelowNormal",
                            "trim_working_set": true
                        }
                    ]
                }
            ]
        }"#;

        let loaded = load_store_from_str(v1_json).expect("v1 JSON should load cleanly");
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.profiles.len(), 1);
        assert_eq!(loaded.profiles[0].game_core_mask_id, None);
        assert_eq!(
            loaded.profiles[0].game_core_mode,
            CoreRestrictionMode::CpuSet
        );
        assert!(loaded.profiles[0].game_custom_core_indices.is_empty());
        assert_eq!(loaded.profiles[0].background_apps[0].core_mask_id, None);
        assert_eq!(
            loaded.profiles[0].background_apps[0].core_mode,
            CoreRestrictionMode::CpuSet
        );
        assert!(loaded.profiles[0].background_apps[0]
            .custom_core_indices
            .is_empty());
        assert!(loaded.core_masks.is_empty());
        assert!(loaded.process_core_rules.is_empty());
        assert_eq!(loaded.settings, AppSettings::default());
    }

    #[test]
    fn loads_v2_0_json_backward_compatibly() {
        let v2_0_json = r#"{
            "version": 2,
            "active_profile_index": 0,
            "profiles": [
                {
                    "id": "valorant-v2",
                    "name": "Valorant v2.0",
                    "description": "Legacy v2.0.0 profile without custom core indices or process rules",
                    "target_game_exe": "VALORANT-Win64-Shipping.exe",
                    "target_game_display_name": "Valorant",
                    "target_ram_total_pct": 45.0,
                    "game_ram_target_pct": 27.0,
                    "anti_cheat_safe_mode": true,
                    "auto_activate_on_game": true,
                    "enable_high_performance_power": true,
                    "reserved_game_cores": 0,
                    "game_core_mask_id": "builtin_game_cores",
                    "game_core_mode": "CpuSet",
                    "background_apps": [
                        {
                            "app_name": "Spotify",
                            "exe_name": "Spotify.exe",
                            "enabled": true,
                            "ram_budget_pct": 9.0,
                            "cpu_cap_pct": 8.0,
                            "pin_to_background_cores": true,
                            "efficiency_mode": true,
                            "priority_class": "BelowNormal",
                            "trim_working_set": true,
                            "core_mask_id": "builtin_e_cores",
                            "core_mode": "CpuSet"
                        }
                    ]
                }
            ],
            "core_masks": [
                {
                    "id": "custom_tail",
                    "name": "Tail Cores",
                    "description": "Custom mask",
                    "core_indices": [6, 7],
                    "mode": "CpuSet",
                    "is_builtin": false
                }
            ],
            "settings": {
                "minimize_to_tray_on_close": true,
                "start_minimized": false,
                "start_with_windows": false,
                "clear_masks_on_exit": true,
                "allow_cpu_set_on_games": true,
                "background_tick_ms": 1000
            }
        }"#;

        let loaded = load_store_from_str(v2_0_json).expect("v2.0 JSON should load cleanly");
        assert_eq!(loaded.version, 2);
        assert_eq!(loaded.profiles.len(), 1);
        assert!(loaded.profiles[0].game_custom_core_indices.is_empty());
        assert!(loaded.profiles[0].background_apps[0]
            .custom_core_indices
            .is_empty());
        assert_eq!(loaded.core_masks.len(), 1);
        assert!(loaded.process_core_rules.is_empty());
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

    #[test]
    fn loads_v2_3_json_with_valorant_in_apps_and_omitted_legacy_flags() {
        let v2_3_json = r#"{
            "version": 2,
            "active_profile_index": 0,
            "profiles": [
                {
                    "id": "valorant-custom",
                    "name": "Valorant Custom",
                    "description": "Direct per-app Valorant rule without legacy flags",
                    "target_ram_total_pct": 50.0,
                    "game_ram_target_pct": 25.0,
                    "background_apps": [
                        {
                            "app_name": "Valorant",
                            "exe_name": "VALORANT-Win64-Shipping.exe",
                            "enabled": true,
                            "ram_budget_pct": 25.0,
                            "cpu_cap_pct": 100.0,
                            "core_mode": "Affinity",
                            "custom_core_indices": [0, 1, 2, 3, 4, 5]
                        }
                    ]
                }
            ],
            "process_core_rules": [
                {
                    "exe_name": "VALORANT-Win64-Shipping.exe",
                    "core_indices": [0, 1, 2, 3],
                    "mode": "Affinity",
                    "enabled": true
                }
            ]
        }"#;

        let loaded = load_store_from_str(v2_3_json).expect("v2.3 JSON should load cleanly");
        assert_eq!(loaded.profiles.len(), 1);
        assert!(!loaded.profiles[0].anti_cheat_safe_mode);
        assert_eq!(loaded.profiles[0].background_apps.len(), 1);
        assert_eq!(
            loaded.profiles[0].background_apps[0].core_mode,
            CoreRestrictionMode::Affinity
        );
        assert_eq!(
            loaded.profiles[0].background_apps[0].custom_core_indices,
            vec![0, 1, 2, 3, 4, 5]
        );
        assert_eq!(loaded.process_core_rules.len(), 1);
        assert_eq!(
            loaded.process_core_rules[0].mode,
            CoreRestrictionMode::Affinity
        );
    }
}
