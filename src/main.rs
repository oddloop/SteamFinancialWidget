#![cfg_attr(not(test), windows_subsystem = "windows")]

mod config;
mod crypto;
mod json;
mod profile;
mod render;
mod settings;
mod startup;
mod state;
mod steam;
mod time_util;
mod widget;
mod win32;

use std::env;
use std::ptr;

use crate::config::StateStore;
use crate::profile::ProfileOptions;
use crate::win32::{
    CloseHandle, CreateMutexW, ERROR_ALREADY_EXISTS, GetLastError, HWND_BROADCAST, PostMessageW,
    RegisterWindowMessageW, to_wide,
};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let profile = ProfileOptions::parse_args(&args);

    let activate_msg_w = to_wide(&profile.activate_message_name());
    let activate_msg = unsafe { RegisterWindowMessageW(activate_msg_w.as_ptr()) };

    let mutex_name_w = to_wide(&profile.mutex_name());
    let mutex = unsafe { CreateMutexW(ptr::null_mut(), 1, mutex_name_w.as_ptr()) };
    if mutex.is_null() {
        return;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if activate_msg != 0 {
            unsafe {
                PostMessageW(HWND_BROADCAST, activate_msg, 0, 0);
            }
        }
        unsafe {
            CloseHandle(mutex);
        }
        return;
    }

    startup::refresh_path_if_enabled(&profile);

    let store = StateStore::new(&profile, None);
    let config = store.load_config();
    let state = store.load_runtime_state();

    let _ = widget::run(profile, activate_msg, store, config, state);

    unsafe {
        CloseHandle(mutex);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use crate::config::{AppConfig, HeaderStyle, StateStore, TextAlignment, WidgetDisplayMode};
    use crate::crypto::{CryptoError, protect, redact_secrets, unprotect};
    use crate::json::{
        self, format_cents_commas, format_cents_plain, format_i64_commas, format_usd_4dp_storage,
        parse_decimal_usd_4dp, round_usd_4dp_to_cents,
    };
    use crate::profile::ProfileOptions;
    use crate::state::WidgetRuntimeState;
    use crate::steam::{
        HttpResponse, HttpTransport, get_current_players, lookup_app_name, normalize_date,
        parse_sales_record, refresh_sales,
    };
    use crate::time_util::{
        CivilDate, format_utc_iso, parse_iso_utc, us_pacific_offset_secs,
    };
    use crate::widget::truncate_tray_tip;

    type MockHandler = Box<dyn Fn(&str, &str) -> Result<HttpResponse, String>>;

    struct MockTransport {
        handler: MockHandler,
        sleeps: RefCell<Vec<Duration>>,
    }

    impl MockTransport {
        fn new<F: Fn(&str, &str) -> Result<HttpResponse, String> + 'static>(f: F) -> Self {
            Self {
                handler: Box::new(f),
                sleeps: RefCell::new(Vec::new()),
            }
        }
    }

    impl HttpTransport for MockTransport {
        fn get_https(&self, host: &str, path_and_query: &str) -> Result<HttpResponse, String> {
            (self.handler)(host, path_and_query)
        }

        fn sleep(&self, dur: Duration, _cancel: &AtomicBool) -> bool {
            self.sleeps.borrow_mut().push(dur);
            true
        }
    }

    fn ok_json(body: &str) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            retry_after_secs: None,
            body: body.as_bytes().to_vec(),
        })
    }

    #[test]
    fn json_parser_handles_unicode_surrogates_comments_and_trailing_commas() {
        let raw = r#"{
            // comment
            "title": "한국어 게임 \uD83C\uDFAE",
            "count": 12345,
            "usd": "18210.50",
            "arr": [1, 2, 3,],
        }"#;
        let v = json::parse(raw).unwrap();
        assert_eq!(v.get("title").and_then(|x| x.as_str()), Some("한국어 게임 🎮"));
        assert_eq!(v.get("count").and_then(|x| x.as_i64()), Some(12345));
        assert_eq!(v.get("usd").and_then(|x| x.as_usd_4dp()), Some(182_105_000));
        assert_eq!(v.get("arr").and_then(|x| x.as_array()).map(|a| a.len()), Some(3));
    }

    #[test]
    fn decimal_usd_4dp_precision_and_comma_formatting_are_exact() {
        assert_eq!(parse_decimal_usd_4dp("125.50"), Some(1_255_000));
        assert_eq!(parse_decimal_usd_4dp("125.5"), Some(1_255_000));
        assert_eq!(parse_decimal_usd_4dp("14.9925"), Some(149_925));
        assert_eq!(parse_decimal_usd_4dp("-12.3456"), Some(-123_456));
        assert_eq!(parse_decimal_usd_4dp("-12.34565"), Some(-123_457));
        assert_eq!(parse_decimal_usd_4dp("42"), Some(420_000));
        assert_eq!(format_usd_4dp_storage(149_925), "14.9925");
        assert_eq!(format_usd_4dp_storage(-123_456), "-12.3456");

        // Summing 1,000 records of $0.0049 must equal $4.90 (not $0.00 from per-record cent rounding)
        let per_record = parse_decimal_usd_4dp("0.0049").unwrap();
        assert_eq!(per_record, 49);
        assert_eq!(round_usd_4dp_to_cents(per_record * 1_000), 490);
        assert_eq!(round_usd_4dp_to_cents(-123_456), -1_235);

        assert_eq!(format_cents_plain(12550), "125.50");
        assert_eq!(format_cents_commas(1_842_050), "18,420.50");
        assert_eq!(format_i64_commas(1_017_896), "1,017,896");
        assert_eq!(format_i64_commas(-12_340), "-12,340");
    }

    #[test]
    fn pacific_time_dst_and_date_boundaries_match_steam_financial_calendar() {
        // 2026 US DST starts 2nd Sunday of March (2026-03-08) at 02:00 PST = 10:00:00Z
        let before_spring = parse_iso_utc("2026-03-08T09:59:59Z").unwrap();
        let at_spring = parse_iso_utc("2026-03-08T10:00:00Z").unwrap();
        assert_eq!(us_pacific_offset_secs(before_spring), -8 * 3600);
        assert_eq!(us_pacific_offset_secs(at_spring), -7 * 3600);

        // 2026 US DST ends 1st Sunday of November (2026-11-01) at 02:00 PDT = 09:00:00Z
        let before_fall = parse_iso_utc("2026-11-01T08:59:59Z").unwrap();
        let at_fall = parse_iso_utc("2026-11-01T09:00:00Z").unwrap();
        assert_eq!(us_pacific_offset_secs(before_fall), -7 * 3600);
        assert_eq!(us_pacific_offset_secs(at_fall), -8 * 3600);

        // In winter (PST UTC-8): 2026-12-11 07:59:59Z is still 2026-12-10 PT; 08:00:00Z is 2026-12-11 PT
        let late_pt = parse_iso_utc("2026-12-11T07:59:59Z").unwrap();
        let next_pt = parse_iso_utc("2026-12-11T08:00:00Z").unwrap();
        assert_eq!(
            CivilDate::pacific_from_unix_secs(late_pt),
            CivilDate::new(2026, 12, 10).unwrap()
        );
        assert_eq!(
            CivilDate::pacific_from_unix_secs(next_pt),
            CivilDate::new(2026, 12, 11).unwrap()
        );

        // In summer (PDT UTC-7): 2026-07-11 06:59:59Z is 2026-07-10 PT; 07:00:00Z is 2026-07-11 PT
        let summer_late = parse_iso_utc("2026-07-11T06:59:59Z").unwrap();
        let summer_next = parse_iso_utc("2026-07-11T07:00:00Z").unwrap();
        assert_eq!(
            CivilDate::pacific_from_unix_secs(summer_late),
            CivilDate::new(2026, 7, 10).unwrap()
        );
        assert_eq!(
            CivilDate::pacific_from_unix_secs(summer_next),
            CivilDate::new(2026, 7, 11).unwrap()
        );
    }

    #[test]
    fn civil_date_and_iso_parsing_handle_leap_years_and_offsets() {
        let d = CivilDate::new(2024, 2, 29).unwrap();
        assert_eq!(d.add_days(1), CivilDate::new(2024, 3, 1).unwrap());
        assert!(CivilDate::new(2025, 2, 29).is_none());

        let ts = parse_iso_utc("2026-12-10T19:51:58.4281611+00:00").unwrap();
        assert_eq!(format_utc_iso(ts), "2026-12-10T19:51:58Z");
        assert_eq!(parse_iso_utc("2026-12-11T04:51:58+09:00"), Some(ts));
    }

    #[test]
    fn parse_sales_record_counts_steam_units_and_usd_revenue() {
        let cfg = AppConfig {
            target_app_id: 123456,
            include_retail_key_activations: false,
            ..Default::default()
        };
        let rec = json::parse(
            r#"{
              "primary_appid": 123456,
              "line_item_type": "Package",
              "package_sale_type": "Steam",
              "net_units_sold": 14,
              "net_sales_usd": "125.50"
            }"#,
        )
        .unwrap();

        let delta = parse_sales_record(&rec, &cfg);
        assert_eq!(delta.net_units, 14);
        assert_eq!(delta.net_sales_4dp, 1_255_000);
    }

    #[test]
    fn parse_sales_record_handles_gross_returned_fallback_both_signs() {
        let cfg = AppConfig {
            target_app_id: 123456,
            ..Default::default()
        };
        let pos = json::parse(
            r#"{ "appid": 123456, "line_item_type": "Package", "package_sale_type": "Steam", "gross_units_sold": 10, "gross_units_returned": 2 }"#,
        )
        .unwrap();
        let neg = json::parse(
            r#"{ "appid": 123456, "line_item_type": "Package", "package_sale_type": "Steam", "gross_units_sold": 10, "gross_units_returned": -2 }"#,
        )
        .unwrap();

        assert_eq!(parse_sales_record(&pos, &cfg).net_units, 8);
        assert_eq!(parse_sales_record(&neg, &cfg).net_units, 8);
    }

    #[test]
    fn parse_sales_record_respects_retail_flag_and_ignores_unrelated() {
        let retail = json::parse(
            r#"{ "primary_appid": 123456, "line_item_type": "Package", "package_sale_type": "Retail", "gross_units_activated": 5 }"#,
        )
        .unwrap();
        let excluded = parse_sales_record(
            &retail,
            &AppConfig {
                target_app_id: 123456,
                include_retail_key_activations: false,
                ..Default::default()
            },
        );
        let included = parse_sales_record(
            &retail,
            &AppConfig {
                target_app_id: 123456,
                include_retail_key_activations: true,
                ..Default::default()
            },
        );
        assert_eq!(excluded.net_units, 0);
        assert_eq!(included.net_units, 5);
        assert_eq!(included.net_sales_4dp, 0);

        let wrong = json::parse(
            r#"{ "primary_appid": 999, "line_item_type": "Package", "package_sale_type": "Steam", "net_units_sold": 50 }"#,
        )
        .unwrap();
        assert_eq!(
            parse_sales_record(
                &wrong,
                &AppConfig {
                    target_app_id: 123456,
                    ..Default::default()
                }
            )
            .net_units,
            0
        );
    }

    #[test]
    fn refresh_sales_paginates_and_advances_highwatermark() {
        let calls = RefCell::new(0usize);
        let transport = MockTransport::new(move |_host, path| {
            let mut c = calls.borrow_mut();
            *c += 1;
            if path.contains("GetChangedDatesForPartner") {
                return ok_json(
                    r#"{ "response": { "dates": ["2026/05/01"], "result_highwatermark": "987654321" } }"#,
                );
            }
            if path.contains("highwatermark_id=0") {
                return ok_json(
                    r#"{ "response": { "results": [ { "primary_appid": 42, "line_item_type": "Package", "package_sale_type": "Steam", "net_units_sold": 10, "net_sales_usd": "99.9040" } ], "max_id": 100 } }"#,
                );
            }
            ok_json(
                r#"{ "response": { "results": [ { "primary_appid": 42, "line_item_type": "Package", "package_sale_type": "Steam", "net_units_sold": 5, "net_sales_usd": "49.9540" } ], "max_id": 100 } }"#,
            )
        });

        let cfg = AppConfig {
            target_app_id: 42,
            ..Default::default()
        };
        let mut st = WidgetRuntimeState::default();
        let cancel = AtomicBool::new(false);
        refresh_sales(&transport, "SECRET_KEY", &cfg, &mut st, &cancel, |_| {}).unwrap();

        assert_eq!(st.partner_high_watermark, "987654321");
        assert_eq!(st.daily_net_units.get("2026-05-01"), Some(&15));
        // 99.9040 + 49.9540 = 149.8580 -> rounds to 149.86 only at display (per-record rounding would have lost $0.01!)
        assert_eq!(st.daily_net_sales_4dp.get("2026-05-01"), Some(&1_498_580));
        assert_eq!(st.total_net_downloads(), 15);
        assert_eq!(st.total_net_sales_4dp(), 1_498_580);
        assert_eq!(st.total_net_sales_cents_rounded(), 14_986);
    }

    #[test]
    fn refresh_sales_retries_on_429_and_honors_retry_after() {
        let attempts = RefCell::new(0u32);
        let transport = MockTransport::new(move |_, _| {
            let mut a = attempts.borrow_mut();
            *a += 1;
            if *a == 1 {
                return Ok(HttpResponse {
                    status: 429,
                    retry_after_secs: Some(4),
                    body: Vec::new(),
                });
            }
            ok_json(r#"{ "response": { "dates": [], "result_highwatermark": "555" } }"#)
        });

        let mut st = WidgetRuntimeState::default();
        let cancel = AtomicBool::new(false);
        refresh_sales(
            &transport,
            "KEY",
            &AppConfig {
                target_app_id: 42,
                ..Default::default()
            },
            &mut st,
            &cancel,
            |_| {},
        )
        .unwrap();

        assert_eq!(*transport.sleeps.borrow(), vec![Duration::from_secs(4)]);
        assert_eq!(st.partner_high_watermark, "555");
    }

    #[test]
    fn refresh_sales_fails_immediately_on_403() {
        let transport = MockTransport::new(|_, _| {
            Ok(HttpResponse {
                status: 403,
                retry_after_secs: None,
                body: Vec::new(),
            })
        });
        let mut st = WidgetRuntimeState::default();
        let cancel = AtomicBool::new(false);
        let err = refresh_sales(
            &transport,
            "KEY",
            &AppConfig {
                target_app_id: 42,
                ..Default::default()
            },
            &mut st,
            &cancel,
            |_| {},
        )
        .unwrap_err();
        assert!(transport.sleeps.borrow().is_empty());
        assert!(err.to_lowercase().contains("rejected"));
    }

    #[test]
    fn lookup_and_current_players_parse_public_endpoints() {
        let transport = MockTransport::new(|host, _| {
            if host.contains("store.") {
                ok_json(r#"{ "730": { "success": true, "data": { "name": "Counter-Strike 2" } } }"#)
            } else {
                ok_json(r#"{ "response": { "player_count": 123456, "result": 1 } }"#)
            }
        });
        let cancel = AtomicBool::new(false);
        assert_eq!(lookup_app_name(&transport, 730).as_deref(), Some("Counter-Strike 2"));
        assert_eq!(get_current_players(&transport, 730, &cancel).unwrap(), Some(123456));
        assert_eq!(normalize_date("2026/05/03"), "2026-05-03");
        assert_eq!(normalize_date("20260503"), "2026-05-03");
    }

    #[test]
    fn state_date_windows_and_legacy_config_compat() {
        let mut st = WidgetRuntimeState::default();
        st.daily_net_units.insert("2026-05-01".to_string(), 100);
        st.daily_net_units.insert("2026-05-04".to_string(), 10);
        st.daily_net_units.insert("2026-05-09".to_string(), 25);
        st.daily_net_units.insert("2026-05-10".to_string(), 7);
        let today = CivilDate::new(2026, 5, 10).unwrap();
        assert_eq!(st.units_for_date(today), 7);
        assert_eq!(st.units_in_last_days(today, 7), 42);
        assert_eq!(st.latest_recorded_day(), Some((today, 7)));

        let tmp = std::env::temp_dir().join(format!("sfw_rust_test_{}", std::process::id()));
        let store = StateStore::new(&ProfileOptions::default_profile(), Some(&tmp));
        fs::create_dir_all(&store.app_dir).unwrap();
        fs::write(
            store.config_path(),
            r#"{
              "targetAppId": 999001,
              "appName": "Legacy Indie Game",
              "pollIntervalMinutes": 10,
              "alwaysOnTop": false,
              "startWithWindows": true,
              "includeRetailKeyActivations": true,
              "window": { "x": 100, "y": 200, "width": 170, "height": 94 }
            }"#,
        )
        .unwrap();
        fs::write(
            store.state_path(),
            r#"{
              "partnerHighWatermark": "12345",
              "dailyNetUnits": { "2026-05-01": 42 },
              "currentPlayers": 9
            }"#,
        )
        .unwrap();

        let cfg = store.load_config();
        let loaded_st = store.load_runtime_state();
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(cfg.target_app_id, 999001);
        assert_eq!(cfg.app_name, "Legacy Indie Game");
        assert_eq!(cfg.display_mode, WidgetDisplayMode::PlayersAndUnits);
        assert_eq!(cfg.header_style, HeaderStyle::AppNameOnly);
        assert_eq!(cfg.text_alignment, TextAlignment::Right);
        assert!(cfg.use_thousands_separator);
        assert!(cfg.show_status_line);
        assert!(!cfg.compact_mode);
        assert_eq!(cfg.opacity_percent, 96);
        assert!(!cfg.lock_position);
        assert_eq!(loaded_st.partner_high_watermark, "12345");
        assert_eq!(loaded_st.total_net_downloads(), 42);
        assert_eq!(loaded_st.current_players, Some(9));

        // Financial cache reset clears watermark & daily sales while preserving live player count
        let mut reset_st = loaded_st;
        reset_st.daily_net_sales_4dp.insert("2026-05-01".to_string(), 123_450);
        reset_st.last_successful_refresh_utc = Some(1_700_000_000);
        reset_st.last_error = Some("old partner error".to_string());
        reset_st.reset_financial_cache();
        assert_eq!(reset_st.partner_high_watermark, "0");
        assert!(reset_st.daily_net_units.is_empty());
        assert!(reset_st.daily_net_sales_4dp.is_empty());
        assert!(reset_st.last_successful_refresh_utc.is_none());
        assert!(reset_st.last_error.is_none());
        assert_eq!(reset_st.current_players, Some(9));

        // Round-trip new display customization fields
        let mut custom = cfg;
        custom.header_style = HeaderStyle::Hidden;
        custom.text_alignment = TextAlignment::Center;
        custom.use_thousands_separator = false;
        custom.show_status_line = false;
        custom.compact_mode = true;
        custom.scale_percent = 125;
        custom.mini_scale_percent = 85;
        let round = AppConfig::from_json(&custom.to_json());
        assert_eq!(round.header_style, HeaderStyle::Hidden);
        assert_eq!(round.text_alignment, TextAlignment::Center);
        assert!(!round.use_thousands_separator);
        assert!(!round.show_status_line);
        assert!(round.compact_mode);
        assert_eq!(round.scale_percent, 125);
        assert_eq!(round.mini_scale_percent, 85);
        assert_eq!(round.active_scale_percent(), 85);
    }

    #[test]
    fn profile_dpapi_redaction_and_tray_tip_truncation() {
        let def = ProfileOptions::parse_args::<&str>(&[]);
        assert!(def.is_default());
        assert_eq!(def.mutex_name(), r"Local\SteamFinancialWidget.Singleton");

        let named = ProfileOptions::parse_args(&["--profile", "Game Two!@#_2026"]);
        assert_eq!(named.profile_name.as_deref(), Some("GameTwo_2026"));
        assert!(named.build_startup_command(r"C:\App\SteamFinancialWidget.exe").contains("--profile GameTwo_2026"));

        let eq = ProfileOptions::parse_args(&["--profile=dlc1"]);
        assert_eq!(eq.profile_name.as_deref(), Some("dlc1"));

        let raw_err = "Failed https://partner.steam-api.com/?key=ABCDEF123456&date=2026/05/01";
        let redacted = redact_secrets(raw_err, Some("ABCDEF123456"));
        assert!(!redacted.contains("ABCDEF123456"));
        assert!(redacted.contains("key=***"));

        let enc = protect("TEST_FINANCIAL_KEY_987654321").unwrap();
        assert_ne!(enc, "TEST_FINANCIAL_KEY_987654321");
        assert_eq!(unprotect(&enc).unwrap(), "TEST_FINANCIAL_KEY_987654321");
        assert!(matches!(unprotect("not-valid-b64!!!"), Err(CryptoError::DecryptFailed(_))));

        let long_tip = "A".repeat(200);
        let trunc = truncate_tray_tip(&long_tip);
        assert_eq!(trunc.chars().count(), 127);
        assert!(trunc.ends_with('…'));
    }
}
