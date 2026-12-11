use std::collections::BTreeMap;

use crate::json::{JsonValue, format_usd_4dp_storage, round_usd_4dp_to_cents};
use crate::time_util::{CivilDate, format_utc_iso, parse_iso_utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetRuntimeState {
    pub partner_high_watermark: String,
    pub daily_net_units: BTreeMap<String, i64>,
    /// Stored in exact 1/10,000 USD units (`$0.0001`) so Steam's 4-decimal `net_sales_usd` values
    /// aggregate without per-record rounding drift; rounded to cents only at display time.
    pub daily_net_sales_4dp: BTreeMap<String, i64>,
    pub current_players: Option<i32>,
    pub last_combined_refresh_utc: Option<i64>,
    pub last_successful_refresh_utc: Option<i64>,
    pub last_current_players_refresh_utc: Option<i64>,
    pub last_error: Option<String>,
    pub last_current_players_error: Option<String>,
}

impl Default for WidgetRuntimeState {
    fn default() -> Self {
        Self {
            partner_high_watermark: "0".to_string(),
            daily_net_units: BTreeMap::new(),
            daily_net_sales_4dp: BTreeMap::new(),
            current_players: None,
            last_combined_refresh_utc: None,
            last_successful_refresh_utc: None,
            last_current_players_refresh_utc: None,
            last_error: None,
            last_current_players_error: None,
        }
    }
}

impl WidgetRuntimeState {
    pub fn partner_high_watermark_or_zero(&self) -> &str {
        let trimmed = self.partner_high_watermark.trim();
        if trimmed.is_empty() { "0" } else { trimmed }
    }

    pub fn total_net_downloads(&self) -> i64 {
        self.daily_net_units.values().copied().sum()
    }

    pub fn total_net_sales_4dp(&self) -> i64 {
        self.daily_net_sales_4dp.values().copied().sum()
    }

    pub fn total_net_sales_cents_rounded(&self) -> i64 {
        round_usd_4dp_to_cents(self.total_net_sales_4dp())
    }

    /// Clears financial cache and sync watermark (used when API key or counting mode changes).
    pub fn reset_financial_cache(&mut self) {
        self.partner_high_watermark = "0".to_string();
        self.daily_net_units.clear();
        self.daily_net_sales_4dp.clear();
        self.last_successful_refresh_utc = None;
        self.last_combined_refresh_utc = None;
        self.last_error = None;
    }

    pub fn has_any_sales_data(&self) -> bool {
        !self.daily_net_units.is_empty() || self.last_successful_refresh_utc.is_some()
    }

    pub fn units_for_date(&self, date: CivilDate) -> i64 {
        let key = date.format_iso();
        self.daily_net_units.get(&key).copied().unwrap_or(0)
    }

    pub fn units_in_last_days(&self, reference_date: CivilDate, days: i64) -> i64 {
        if days <= 0 {
            return 0;
        }
        let start = reference_date.add_days(-(days - 1));
        let mut sum = 0i64;
        for (k, &v) in &self.daily_net_units {
            if let Some(parsed) = CivilDate::parse_flexible(k)
                && parsed >= start
                && parsed <= reference_date
            {
                sum += v;
            }
        }
        sum
    }

    pub fn latest_recorded_day(&self) -> Option<(CivilDate, i64)> {
        let mut best: Option<(CivilDate, i64)> = None;
        for (k, &v) in &self.daily_net_units {
            if let Some(parsed) = CivilDate::parse_flexible(k)
                && best.is_none_or(|(d, _)| parsed > d)
            {
                best = Some((parsed, v));
            }
        }
        best
    }

    pub fn to_json(&self) -> JsonValue {
        let mut units_map = BTreeMap::new();
        for (k, &v) in &self.daily_net_units {
            units_map.insert(k.clone(), JsonValue::Number(v.to_string()));
        }

        let mut sales_map = BTreeMap::new();
        for (k, &units_4dp) in &self.daily_net_sales_4dp {
            sales_map.insert(k.clone(), JsonValue::Number(format_usd_4dp_storage(units_4dp)));
        }

        let mut map = BTreeMap::new();
        map.insert(
            "partnerHighWatermark".to_string(),
            JsonValue::String(self.partner_high_watermark_or_zero().to_string()),
        );
        map.insert("dailyNetUnits".to_string(), JsonValue::Object(units_map));
        map.insert("dailyNetSalesUsd".to_string(), JsonValue::Object(sales_map));
        map.insert(
            "currentPlayers".to_string(),
            self.current_players
                .map(|p| JsonValue::Number(p.to_string()))
                .unwrap_or(JsonValue::Null),
        );
        map.insert(
            "lastCombinedRefreshUtc".to_string(),
            self.last_combined_refresh_utc
                .map(|t| JsonValue::String(format_utc_iso(t)))
                .unwrap_or(JsonValue::Null),
        );
        map.insert(
            "lastSuccessfulRefreshUtc".to_string(),
            self.last_successful_refresh_utc
                .map(|t| JsonValue::String(format_utc_iso(t)))
                .unwrap_or(JsonValue::Null),
        );
        map.insert(
            "lastCurrentPlayersRefreshUtc".to_string(),
            self.last_current_players_refresh_utc
                .map(|t| JsonValue::String(format_utc_iso(t)))
                .unwrap_or(JsonValue::Null),
        );
        map.insert(
            "lastError".to_string(),
            self.last_error
                .as_ref()
                .map(|e| JsonValue::String(e.clone()))
                .unwrap_or(JsonValue::Null),
        );
        map.insert(
            "lastCurrentPlayersError".to_string(),
            self.last_current_players_error
                .as_ref()
                .map(|e| JsonValue::String(e.clone()))
                .unwrap_or(JsonValue::Null),
        );
        JsonValue::Object(map)
    }

    pub fn from_json(val: &JsonValue) -> Self {
        let mut s = Self::default();
        if let Some(hwm) = val.get("partnerHighWatermark").and_then(|x| x.as_string_loose())
            && !hwm.trim().is_empty()
        {
            s.partner_high_watermark = hwm;
        }
        if let Some(obj) = val.get("dailyNetUnits").and_then(|x| x.as_object()) {
            for (k, v) in obj {
                if let Some(n) = v.as_i64() {
                    s.daily_net_units.insert(k.clone(), n);
                }
            }
        }
        if let Some(obj) = val.get("dailyNetSalesUsd").and_then(|x| x.as_object()) {
            for (k, v) in obj {
                if let Some(units_4dp) = v.as_usd_4dp() {
                    s.daily_net_sales_4dp.insert(k.clone(), units_4dp);
                }
            }
        }
        if let Some(p) = val.get("currentPlayers").and_then(|x| x.as_i64()) {
            s.current_players = Some(p.clamp(0, i32::MAX as i64) as i32);
        }
        if let Some(t) = val
            .get("lastCombinedRefreshUtc")
            .and_then(|x| x.as_str())
            .and_then(parse_iso_utc)
        {
            s.last_combined_refresh_utc = Some(t);
        }
        if let Some(t) = val
            .get("lastSuccessfulRefreshUtc")
            .and_then(|x| x.as_str())
            .and_then(parse_iso_utc)
        {
            s.last_successful_refresh_utc = Some(t);
        }
        if let Some(t) = val
            .get("lastCurrentPlayersRefreshUtc")
            .and_then(|x| x.as_str())
            .and_then(parse_iso_utc)
        {
            s.last_current_players_refresh_utc = Some(t);
        }
        if let Some(e) = val.get("lastError").and_then(|x| x.as_str())
            && !e.is_empty()
        {
            s.last_error = Some(e.to_string());
        }
        if let Some(e) = val.get("lastCurrentPlayersError").and_then(|x| x.as_str())
            && !e.is_empty()
        {
            s.last_current_players_error = Some(e.to_string());
        }
        s
    }
}
