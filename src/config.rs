//! Application configuration and data directory helpers.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const GROUP_GEMINI: &str = "Gemini Models";
pub const GROUP_CLAUDE: &str = "Claude and GPT models";

pub fn default_warmup_groups() -> BTreeMap<String, bool> {
    let mut m = BTreeMap::new();
    m.insert(GROUP_GEMINI.to_string(), true);
    m.insert(GROUP_CLAUDE.to_string(), false);
    m
}

pub fn default_warmup_models() -> BTreeMap<String, Vec<String>> {
    let mut m = BTreeMap::new();
    m.insert(
        GROUP_GEMINI.to_string(),
        vec!["gemini-4-hydrogen".to_string(), "low".to_string()],
    );
    m.insert(
        GROUP_CLAUDE.to_string(),
        vec!["claude-sonnet-5-5".to_string(), "low".to_string()],
    );
    m
}

pub fn get_data_dir() -> PathBuf {
    let path = if let Ok(override_dir) = std::env::var("AGY_METER_DATA_DIR") {
        if !override_dir.trim().is_empty() {
            PathBuf::from(override_dir)
        } else {
            default_local_appdata_dir()
        }
    } else {
        default_local_appdata_dir()
    };
    let _ = fs::create_dir_all(&path);
    path
}

fn default_local_appdata_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("agy_meter");
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Local")
            .join("agy_meter");
    }
    PathBuf::from("agy_meter_data")
}

pub fn get_db_path() -> PathBuf {
    get_data_dir().join("usage.db")
}

pub fn get_config_path() -> PathBuf {
    get_data_dir().join("config.json")
}

pub fn get_log_dir() -> PathBuf {
    let path = get_data_dir().join("logs");
    let _ = fs::create_dir_all(&path);
    path
}

pub fn get_empty_cwd() -> PathBuf {
    let path = get_data_dir().join("empty_cwd");
    let _ = fs::create_dir_all(&path);
    path
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub poll_interval_sec: i32,
    pub always_on_top: bool,
    pub compact_mode: bool,
    pub window_geometry: Option<WindowGeometry>,
    pub opacity: f64,
    pub selected_group: String,
    pub selected_window: String,
    pub chart_mode: String,
    pub chart_range: String,
    pub warmup_enabled_groups: BTreeMap<String, bool>,
    pub warmup_models: BTreeMap<String, Vec<String>>,
    pub warmup_on_idle_100: bool,
    pub warmup_mode: String, // "after_reset" | "idle_100" | "target_reset"
    pub work_start_hour: i32,
    pub work_start_minute: i32,
    pub work_duration_hours: f64,
    pub optimize_use_burn_rate: bool,
    pub optimize_safety_margin_pct: f64,
    pub warmup_active_hours_enabled: bool,
    pub warmup_start_hour: i32,
    pub warmup_end_hour: i32,
    pub warmup_cooldown_min: i32,
    pub high_precision_on_manual_refresh: bool,
    pub start_with_windows: bool,
    pub theme: String,
    pub font_scale: f64,
    pub reset_time_format: String,
    pub notify_on_usable_recovery: bool,
    pub language: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            poll_interval_sec: 60,
            always_on_top: true,
            compact_mode: false,
            window_geometry: None,
            opacity: 0.96,
            selected_group: GROUP_GEMINI.to_string(),
            selected_window: "weekly".to_string(),
            chart_mode: "remaining".to_string(),
            chart_range: "5h".to_string(),
            warmup_enabled_groups: default_warmup_groups(),
            warmup_models: default_warmup_models(),
            warmup_on_idle_100: false,
            warmup_mode: "after_reset".to_string(),
            work_start_hour: 9,
            work_start_minute: 0,
            work_duration_hours: 8.0,
            optimize_use_burn_rate: true,
            optimize_safety_margin_pct: 85.0,
            warmup_active_hours_enabled: true,
            warmup_start_hour: 7,
            warmup_end_hour: 23,
            warmup_cooldown_min: 15,
            high_precision_on_manual_refresh: false,
            start_with_windows: false,
            theme: "dark".to_string(),
            font_scale: 1.0,
            reset_time_format: "absolute".to_string(),
            notify_on_usable_recovery: true,
            language: "system".to_string(),
        }
    }
}

impl AppConfig {
    pub fn clamp(&mut self) {
        self.poll_interval_sec = self.poll_interval_sec.clamp(30, 600);
        self.opacity = self.opacity.clamp(0.55, 1.0);
        self.warmup_start_hour = self.warmup_start_hour.clamp(0, 23);
        self.warmup_end_hour = self.warmup_end_hour.clamp(0, 24);
        self.warmup_cooldown_min = self.warmup_cooldown_min.clamp(5, 240);
        if !matches!(
            self.warmup_mode.as_str(),
            "after_reset" | "idle_100" | "target_reset"
        ) {
            self.warmup_mode = if self.warmup_on_idle_100 {
                "idle_100"
            } else {
                "after_reset"
            }
            .to_string();
        }
        self.warmup_on_idle_100 = self.warmup_mode == "idle_100";
        self.work_start_hour = self.work_start_hour.clamp(0, 23);
        self.work_start_minute = self.work_start_minute.clamp(0, 59);
        self.work_duration_hours = self.work_duration_hours.clamp(2.0, 12.0);
        self.optimize_safety_margin_pct = self.optimize_safety_margin_pct.clamp(50.0, 95.0);

        if self.selected_window != "5h" && self.selected_window != "weekly" {
            self.selected_window = "5h".to_string();
        }
        if self.chart_mode != "burn_rate" && self.chart_mode != "remaining" {
            self.chart_mode = "burn_rate".to_string();
        }
        if !matches!(
            self.chart_range.as_str(),
            "1h" | "5h" | "24h" | "7d" | "all"
        ) {
            self.chart_range = "5h".to_string();
        }
        if self.theme != "dark" && self.theme != "light" {
            self.theme = "dark".to_string();
        }
        self.font_scale = self.font_scale.clamp(0.85, 1.40);
        if !matches!(
            self.reset_time_format.as_str(),
            "absolute" | "relative" | "both"
        ) {
            self.reset_time_format = "absolute".to_string();
        }
        if !matches!(self.language.as_str(), "system" | "en" | "ko") {
            self.language = "system".to_string();
        }

        // Ensure default warmup group keys exist
        for (k, v) in default_warmup_groups() {
            self.warmup_enabled_groups.entry(k).or_insert(v);
        }
        for (k, v) in default_warmup_models() {
            self.warmup_models.entry(k).or_insert(v);
        }
    }

    pub fn get_warmup_model(&self, model_group: &str) -> (String, String) {
        if let Some(pair) = self.warmup_models.get(model_group) {
            if pair.len() >= 2 {
                return (pair[0].clone(), pair[1].clone());
            }
        }
        let defaults = default_warmup_models();
        if let Some(pair) = defaults.get(model_group) {
            return (pair[0].clone(), pair[1].clone());
        }
        ("gemini-4-hydrogen".to_string(), "low".to_string())
    }

    pub fn is_group_warmup_enabled(&self, model_group: &str) -> bool {
        self.warmup_enabled_groups
            .get(model_group)
            .copied()
            .unwrap_or(false)
    }

    pub fn effective_warmup_mode(&self) -> &str {
        match self.warmup_mode.as_str() {
            "target_reset" => "target_reset",
            "idle_100" => "idle_100",
            "after_reset" => "after_reset",
            _ if self.warmup_on_idle_100 => "idle_100",
            _ => "after_reset",
        }
    }

    pub fn load() -> Self {
        Self::load_from(&get_config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                // Migrate legacy config files that only had warmup_on_idle_100.
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if val.get("warmup_mode").is_none() {
                        cfg.warmup_mode = if cfg.warmup_on_idle_100 {
                            "idle_100".to_string()
                        } else {
                            "after_reset".to_string()
                        };
                    }
                }
                cfg.clamp();
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let _ = self.save_to(&get_config_path());
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(&tmp, text)?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }
}
