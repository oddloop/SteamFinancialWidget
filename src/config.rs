use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{self, JsonValue};
use crate::profile::ProfileOptions;
use crate::state::WidgetRuntimeState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetDisplayMode {
    PlayersAndUnits = 0,
    UnitsOnly = 1,
    PlayersOnly = 2,
}

impl WidgetDisplayMode {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::UnitsOnly,
            2 => Self::PlayersOnly,
            _ => Self::PlayersAndUnits,
        }
    }

    pub fn as_index(self) -> i32 {
        self as i32
    }

    pub fn as_json_str(self) -> &'static str {
        match self {
            Self::PlayersAndUnits => "PlayersAndUnits",
            Self::UnitsOnly => "UnitsOnly",
            Self::PlayersOnly => "PlayersOnly",
        }
    }

    pub fn from_json(v: &JsonValue) -> Self {
        if let Some(s) = v.as_str() {
            if s.eq_ignore_ascii_case("UnitsOnly") {
                return Self::UnitsOnly;
            }
            if s.eq_ignore_ascii_case("PlayersOnly") {
                return Self::PlayersOnly;
            }
            return Self::PlayersAndUnits;
        }
        if let Some(n) = v.as_i64() {
            return Self::from_index(n as i32);
        }
        Self::PlayersAndUnits
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderStyle {
    AppNameOnly = 0,
    AppNameAndLabels = 1,
    Hidden = 2,
}

impl HeaderStyle {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::AppNameAndLabels,
            2 => Self::Hidden,
            _ => Self::AppNameOnly,
        }
    }

    pub fn as_index(self) -> i32 {
        self as i32
    }

    pub fn as_json_str(self) -> &'static str {
        match self {
            Self::AppNameOnly => "AppNameOnly",
            Self::AppNameAndLabels => "AppNameAndLabels",
            Self::Hidden => "Hidden",
        }
    }

    pub fn from_json(v: &JsonValue) -> Self {
        if let Some(s) = v.as_str() {
            if s.eq_ignore_ascii_case("AppNameAndLabels") {
                return Self::AppNameAndLabels;
            }
            if s.eq_ignore_ascii_case("Hidden") {
                return Self::Hidden;
            }
            return Self::AppNameOnly;
        }
        if let Some(n) = v.as_i64() {
            return Self::from_index(n as i32);
        }
        Self::AppNameOnly
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignment {
    Left = 0,
    Center = 1,
    Right = 2,
}

impl TextAlignment {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            0 => Self::Left,
            1 => Self::Center,
            _ => Self::Right,
        }
    }

    pub fn as_index(self) -> i32 {
        self as i32
    }

    pub fn as_json_str(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }

    pub fn from_json(v: &JsonValue) -> Self {
        if let Some(s) = v.as_str() {
            if s.eq_ignore_ascii_case("Left") {
                return Self::Left;
            }
            if s.eq_ignore_ascii_case("Center") {
                return Self::Center;
            }
            return Self::Right;
        }
        if let Some(n) = v.as_i64() {
            return Self::from_index(n as i32);
        }
        Self::Right
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowPlacement {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: i32,
    pub height: i32,
}

impl Default for WindowPlacement {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: 190,
            height: 94,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub target_app_id: i32,
    pub app_name: String,
    pub poll_interval_minutes: i32,
    pub always_on_top: bool,
    pub lock_position: bool,
    pub start_with_windows: bool,
    pub include_retail_key_activations: bool,
    pub show_net_revenue_usd: bool,
    pub display_mode: WidgetDisplayMode,
    pub header_style: HeaderStyle,
    pub text_alignment: TextAlignment,
    pub use_thousands_separator: bool,
    pub show_status_line: bool,
    pub compact_mode: bool,
    pub scale_percent: i32,
    pub mini_scale_percent: i32,
    pub opacity_percent: i32,
    pub protected_api_key: Option<String>,
    pub window: WindowPlacement,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            target_app_id: 0,
            app_name: String::new(),
            poll_interval_minutes: 5,
            always_on_top: true,
            lock_position: false,
            start_with_windows: false,
            include_retail_key_activations: false,
            show_net_revenue_usd: false,
            display_mode: WidgetDisplayMode::PlayersAndUnits,
            header_style: HeaderStyle::AppNameOnly,
            text_alignment: TextAlignment::Right,
            use_thousands_separator: true,
            show_status_line: true,
            compact_mode: false,
            scale_percent: 100,
            mini_scale_percent: 100,
            opacity_percent: 96,
            protected_api_key: None,
            window: WindowPlacement::default(),
        }
    }
}

impl AppConfig {
    pub fn poll_interval_secs(&self) -> i64 {
        (self.poll_interval_minutes.clamp(1, 1440) as i64) * 60
    }

    pub fn active_scale_percent(&self) -> i32 {
        let raw = if self.compact_mode {
            self.mini_scale_percent
        } else {
            self.scale_percent
        };
        raw.clamp(50, 300)
    }

    pub fn set_active_scale_percent(&mut self, pct: i32) {
        let clamped = pct.clamp(50, 300);
        if self.compact_mode {
            self.mini_scale_percent = clamped;
        } else {
            self.scale_percent = clamped;
        }
    }

    pub fn clamped_alpha(&self) -> u8 {
        let pct = self.opacity_percent.clamp(40, 100) as f64;
        ((pct / 100.0) * 255.0).round() as u8
    }

    pub fn needs_financial_api(&self) -> bool {
        matches!(
            self.display_mode,
            WidgetDisplayMode::PlayersAndUnits | WidgetDisplayMode::UnitsOnly
        )
    }

    pub fn needs_current_players(&self) -> bool {
        matches!(
            self.display_mode,
            WidgetDisplayMode::PlayersAndUnits | WidgetDisplayMode::PlayersOnly
        )
    }

    pub fn has_api_key(&self) -> bool {
        self.protected_api_key
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn effective_app_name(&self) -> String {
        let trimmed = self.app_name.trim();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else if self.target_app_id > 0 {
            format!("App {}", self.target_app_id)
        } else {
            "Steam Widget".to_string()
        }
    }

    pub fn to_json(&self) -> JsonValue {
        let mut win = BTreeMap::new();
        win.insert(
            "x".to_string(),
            self.window
                .x
                .map(|v| JsonValue::Number(v.to_string()))
                .unwrap_or(JsonValue::Null),
        );
        win.insert(
            "y".to_string(),
            self.window
                .y
                .map(|v| JsonValue::Number(v.to_string()))
                .unwrap_or(JsonValue::Null),
        );
        win.insert("width".to_string(), JsonValue::Number(self.window.width.to_string()));
        win.insert("height".to_string(), JsonValue::Number(self.window.height.to_string()));

        let mut map = BTreeMap::new();
        map.insert("targetAppId".to_string(), JsonValue::Number(self.target_app_id.to_string()));
        map.insert("appName".to_string(), JsonValue::String(self.app_name.clone()));
        map.insert(
            "pollIntervalMinutes".to_string(),
            JsonValue::Number(self.poll_interval_minutes.clamp(1, 1440).to_string()),
        );
        map.insert("alwaysOnTop".to_string(), JsonValue::Bool(self.always_on_top));
        map.insert("lockPosition".to_string(), JsonValue::Bool(self.lock_position));
        map.insert("startWithWindows".to_string(), JsonValue::Bool(self.start_with_windows));
        map.insert(
            "includeRetailKeyActivations".to_string(),
            JsonValue::Bool(self.include_retail_key_activations),
        );
        map.insert(
            "showNetRevenueUsd".to_string(),
            JsonValue::Bool(self.show_net_revenue_usd),
        );
        map.insert(
            "displayMode".to_string(),
            JsonValue::String(self.display_mode.as_json_str().to_string()),
        );
        map.insert(
            "headerStyle".to_string(),
            JsonValue::String(self.header_style.as_json_str().to_string()),
        );
        map.insert(
            "textAlignment".to_string(),
            JsonValue::String(self.text_alignment.as_json_str().to_string()),
        );
        map.insert(
            "useThousandsSeparator".to_string(),
            JsonValue::Bool(self.use_thousands_separator),
        );
        map.insert("showStatusLine".to_string(), JsonValue::Bool(self.show_status_line));
        map.insert("compactMode".to_string(), JsonValue::Bool(self.compact_mode));
        map.insert(
            "scalePercent".to_string(),
            JsonValue::Number(self.scale_percent.clamp(50, 300).to_string()),
        );
        map.insert(
            "miniScalePercent".to_string(),
            JsonValue::Number(self.mini_scale_percent.clamp(50, 300).to_string()),
        );
        map.insert(
            "opacityPercent".to_string(),
            JsonValue::Number(self.opacity_percent.clamp(40, 100).to_string()),
        );
        map.insert(
            "protectedApiKey".to_string(),
            match &self.protected_api_key {
                Some(k) if !k.is_empty() => JsonValue::String(k.clone()),
                _ => JsonValue::Null,
            },
        );
        map.insert("window".to_string(), JsonValue::Object(win));
        JsonValue::Object(map)
    }

    pub fn from_json(val: &JsonValue) -> Self {
        let mut cfg = Self::default();
        if let Some(v) = val.get("targetAppId").and_then(|x| x.as_i64()) {
            cfg.target_app_id = v.clamp(0, i32::MAX as i64) as i32;
        }
        if let Some(v) = val.get("appName").and_then(|x| x.as_str()) {
            cfg.app_name = v.to_string();
        }
        if let Some(v) = val.get("pollIntervalMinutes").and_then(|x| x.as_i64()) {
            cfg.poll_interval_minutes = v.clamp(1, 1440) as i32;
        }
        if let Some(v) = val.get("alwaysOnTop").and_then(|x| x.as_bool()) {
            cfg.always_on_top = v;
        }
        if let Some(v) = val.get("lockPosition").and_then(|x| x.as_bool()) {
            cfg.lock_position = v;
        }
        if let Some(v) = val.get("startWithWindows").and_then(|x| x.as_bool()) {
            cfg.start_with_windows = v;
        }
        if let Some(v) = val.get("includeRetailKeyActivations").and_then(|x| x.as_bool()) {
            cfg.include_retail_key_activations = v;
        }
        if let Some(v) = val.get("showNetRevenueUsd").and_then(|x| x.as_bool()) {
            cfg.show_net_revenue_usd = v;
        }
        if let Some(v) = val.get("displayMode") {
            cfg.display_mode = WidgetDisplayMode::from_json(v);
        }
        if let Some(v) = val.get("headerStyle") {
            cfg.header_style = HeaderStyle::from_json(v);
        }
        if let Some(v) = val.get("textAlignment") {
            cfg.text_alignment = TextAlignment::from_json(v);
        }
        if let Some(v) = val.get("useThousandsSeparator").and_then(|x| x.as_bool()) {
            cfg.use_thousands_separator = v;
        }
        if let Some(v) = val.get("showStatusLine").and_then(|x| x.as_bool()) {
            cfg.show_status_line = v;
        }
        if let Some(v) = val.get("compactMode").and_then(|x| x.as_bool()) {
            cfg.compact_mode = v;
        }
        if let Some(v) = val.get("scalePercent").and_then(|x| x.as_i64()) {
            cfg.scale_percent = v.clamp(50, 300) as i32;
        }
        if let Some(v) = val.get("miniScalePercent").and_then(|x| x.as_i64()) {
            cfg.mini_scale_percent = v.clamp(50, 300) as i32;
        }
        if let Some(v) = val.get("opacityPercent").and_then(|x| x.as_i64()) {
            cfg.opacity_percent = v.clamp(40, 100) as i32;
        }
        if let Some(v) = val.get("protectedApiKey").and_then(|x| x.as_str())
            && !v.trim().is_empty()
        {
            cfg.protected_api_key = Some(v.to_string());
        }
        if let Some(w) = val.get("window") {
            cfg.window.x = w.get("x").and_then(|x| x.as_i64()).map(|n| n as i32);
            cfg.window.y = w.get("y").and_then(|x| x.as_i64()).map(|n| n as i32);
            if let Some(ww) = w.get("width").and_then(|x| x.as_i64()) {
                cfg.window.width = ww.clamp(120, 2000) as i32;
            }
            if let Some(wh) = w.get("height").and_then(|x| x.as_i64()) {
                cfg.window.height = wh.clamp(60, 1000) as i32;
            }
        }
        cfg
    }
}

#[derive(Debug, Clone)]
pub struct StateStore {
    pub app_dir: PathBuf,
}

impl StateStore {
    pub fn new(profile: &ProfileOptions, local_app_data_override: Option<&Path>) -> Self {
        Self {
            app_dir: profile.data_directory(local_app_data_override),
        }
    }

    pub fn config_path(&self) -> PathBuf {
        self.app_dir.join("config.json")
    }

    pub fn state_path(&self) -> PathBuf {
        self.app_dir.join("state.json")
    }

    pub fn config_exists(&self) -> bool {
        self.config_path().is_file()
    }

    pub fn load_config(&self) -> AppConfig {
        let Ok(raw) = fs::read_to_string(self.config_path()) else {
            return AppConfig::default();
        };
        let Ok(parsed) = json::parse(&raw) else {
            return AppConfig::default();
        };
        AppConfig::from_json(&parsed)
    }

    pub fn load_runtime_state(&self) -> WidgetRuntimeState {
        let Ok(raw) = fs::read_to_string(self.state_path()) else {
            return WidgetRuntimeState::default();
        };
        let Ok(parsed) = json::parse(&raw) else {
            return WidgetRuntimeState::default();
        };
        WidgetRuntimeState::from_json(&parsed)
    }

    pub fn save_config(&self, config: &AppConfig) {
        let text = json::to_string_pretty(&config.to_json());
        self.save_atomic(&self.config_path(), &text);
    }

    pub fn save_runtime_state(&self, state: &WidgetRuntimeState) {
        let text = json::to_string_pretty(&state.to_json());
        self.save_atomic(&self.state_path(), &text);
    }

    fn save_atomic(&self, path: &Path, content: &str) {
        if fs::create_dir_all(&self.app_dir).is_err() {
            return;
        }
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, content.as_bytes()).is_err() {
            return;
        }
        // Windows fs::rename fails if target exists in some older environments; remove fallback ensures replacement.
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(path);
            let _ = fs::rename(&tmp, path);
        }
    }
}
