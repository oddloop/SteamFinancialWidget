use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::config::AppConfig;
use crate::crypto::{redact_secrets, url_encode};
use crate::json::{self, JsonValue};
use crate::state::WidgetRuntimeState;
use crate::time_util::{CivilDate, now_unix_secs};
use crate::win32::{
    DWORD, GetLastError, HINTERNET, INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_DECOMPRESSION_FLAG_ALL, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_DECOMPRESSION, WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, WINHTTP_PROTOCOL_FLAG_HTTP2,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RETRY_AFTER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, to_wide,
};

const PARTNER_HOST: &str = "partner.steam-api.com";
const PUBLIC_API_HOST: &str = "api.steampowered.com";
const STORE_HOST: &str = "store.steampowered.com";
const MAX_RETRIES: u32 = 3;
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub retry_after_secs: Option<u64>,
    pub body: Vec<u8>,
}

pub trait HttpTransport {
    fn get_https(&self, host: &str, path_and_query: &str) -> Result<HttpResponse, String>;
    fn sleep(&self, dur: Duration, cancel: &AtomicBool) -> bool;
}

/// Scoped WinHTTP transport that reuses a single session + per-host connection (HTTP/2 & HTTP/1.1 Keep-Alive)
/// across all requests in a sync batch, then closes all handles on Drop (zero idle connections or threads).
pub struct WinHttpTransport {
    // Field order matters: child connection handle must drop before parent session handle.
    conn: RefCell<Option<(String, WinHttpHandle)>>,
    session: RefCell<Option<WinHttpHandle>>,
}

impl WinHttpTransport {
    pub fn new() -> Self {
        Self {
            conn: RefCell::new(None),
            session: RefCell::new(None),
        }
    }

    fn ensure_session(&self) -> Result<HINTERNET, String> {
        let mut slot = self.session.borrow_mut();
        if let Some(ref handle) = *slot {
            return Ok(handle.0);
        }

        let agent = to_wide("SteamFinancialWidget/1.0");
        let mut raw_session = unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        if raw_session.is_null() {
            raw_session = unsafe {
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            };
        }
        if raw_session.is_null() {
            return Err(format!("WinHttpOpen failed (err {}).", unsafe { GetLastError() }));
        }

        unsafe {
            WinHttpSetTimeouts(raw_session, 10_000, 10_000, 15_000, 30_000);
            let decomp = WINHTTP_DECOMPRESSION_FLAG_ALL;
            WinHttpSetOption(
                raw_session,
                WINHTTP_OPTION_DECOMPRESSION,
                &decomp as *const DWORD as *const c_void,
                std::mem::size_of::<DWORD>() as DWORD,
            );
            let http2 = WINHTTP_PROTOCOL_FLAG_HTTP2;
            WinHttpSetOption(
                raw_session,
                WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
                &http2 as *const DWORD as *const c_void,
                std::mem::size_of::<DWORD>() as DWORD,
            );
        }

        *slot = Some(WinHttpHandle(raw_session));
        Ok(raw_session)
    }

    fn ensure_connection(&self, session: HINTERNET, host: &str) -> Result<HINTERNET, String> {
        let mut slot = self.conn.borrow_mut();
        if let Some((ref cached_host, ref handle)) = *slot
            && cached_host.eq_ignore_ascii_case(host)
        {
            return Ok(handle.0);
        }
        // Drop old connection before opening a new host connection
        *slot = None;

        let host_w = to_wide(host);
        let raw_conn =
            unsafe { WinHttpConnect(session, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) };
        if raw_conn.is_null() {
            return Err(format!("WinHttpConnect failed (err {}).", unsafe { GetLastError() }));
        }
        *slot = Some((host.to_string(), WinHttpHandle(raw_conn)));
        Ok(raw_conn)
    }

    fn reset_connection(&self) {
        *self.conn.borrow_mut() = None;
    }
}

impl HttpTransport for WinHttpTransport {
    fn get_https(&self, host: &str, path_and_query: &str) -> Result<HttpResponse, String> {
        let session = self.ensure_session()?;
        let conn = self.ensure_connection(session, host)?;
        let res = winhttp_request_on_conn(conn, path_and_query);
        if res.is_err() {
            // Reset pooled connection handle so the next retry performs a clean handshake.
            self.reset_connection();
        }
        res
    }

    fn sleep(&self, dur: Duration, cancel: &AtomicBool) -> bool {
        let mut remaining = dur;
        let step = Duration::from_millis(100);
        while !remaining.is_zero() {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let chunk = remaining.min(step);
            std::thread::sleep(chunk);
            remaining = remaining.saturating_sub(chunk);
        }
        !cancel.load(Ordering::Relaxed)
    }
}

struct WinHttpHandle(HINTERNET);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn winhttp_request_on_conn(conn: HINTERNET, path_and_query: &str) -> Result<HttpResponse, String> {
    let verb_w = to_wide("GET");
    let path_w = to_wide(path_and_query);
    let raw_req = unsafe {
        WinHttpOpenRequest(
            conn,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if raw_req.is_null() {
        return Err(format!("WinHttpOpenRequest failed (err {}).", unsafe { GetLastError() }));
    }
    let req = WinHttpHandle(raw_req);

    let sent = unsafe {
        WinHttpSendRequest(req.0, ptr::null(), 0, ptr::null_mut(), 0, 0, 0)
    };
    if sent == 0 {
        return Err(format!("Network request failed (WinHTTP {}).", unsafe { GetLastError() }));
    }

    if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) } == 0 {
        return Err(format!("Network response failed (WinHTTP {}).", unsafe { GetLastError() }));
    }

    let mut status_code: DWORD = 0;
    let mut status_len = std::mem::size_of::<DWORD>() as DWORD;
    let status_ok = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut status_code as *mut DWORD as *mut c_void,
            &mut status_len,
            ptr::null_mut(),
        )
    };
    if status_ok == 0 {
        return Err("Failed to read HTTP status code.".to_string());
    }

    let retry_after_secs = query_retry_after_secs(req.0);

    let mut body = Vec::new();
    loop {
        let mut avail: DWORD = 0;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
            return Err(format!("Failed while reading response (WinHTTP {}).", unsafe { GetLastError() }));
        }
        if avail == 0 {
            break;
        }
        if body.len().saturating_add(avail as usize) > MAX_BODY_BYTES {
            return Err("Response exceeded maximum allowed size.".to_string());
        }
        let start = body.len();
        body.resize(start + avail as usize, 0);
        let mut read: DWORD = 0;
        if unsafe {
            WinHttpReadData(
                req.0,
                body[start..].as_mut_ptr() as *mut c_void,
                avail,
                &mut read,
            )
        } == 0
        {
            return Err(format!("Failed while reading response body (WinHTTP {}).", unsafe { GetLastError() }));
        }
        body.truncate(start + read as usize);
        if read == 0 {
            break;
        }
    }

    Ok(HttpResponse {
        status: status_code as u16,
        retry_after_secs,
        body,
    })
}

fn query_retry_after_secs(req: HINTERNET) -> Option<u64> {
    let mut buf = [0u16; 64];
    let mut byte_len = (buf.len() * std::mem::size_of::<u16>()) as DWORD;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_RETRY_AFTER,
            ptr::null(),
            buf.as_mut_ptr() as *mut c_void,
            &mut byte_len,
            ptr::null_mut(),
        )
    };
    if ok == 0 || byte_len == 0 {
        return None;
    }
    let units = (byte_len as usize) / 2;
    let text = String::from_utf16_lossy(&buf[..units.min(buf.len())]);
    text.trim().parse::<u64>().ok()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SalesRecordDelta {
    pub net_units: i64,
    pub net_sales_cents: i64,
}

pub fn refresh_sales<T: HttpTransport, F: FnMut(&str)>(
    transport: &T,
    api_key: &str,
    config: &AppConfig,
    state: &mut WidgetRuntimeState,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String> {
    let hwm = state.partner_high_watermark_or_zero().to_string();
    let changed_path = format!(
        "/IPartnerFinancialsService/GetChangedDatesForPartner/v001/?key={}&highwatermark={}&format=json",
        url_encode(api_key),
        url_encode(&hwm),
    );
    let doc = get_json_with_retry(transport, PARTNER_HOST, &changed_path, true, Some(api_key), cancel)?;
    let resp = require_response_obj(&doc)?;

    let mut dates = Vec::new();
    if let Some(arr) = resp.get("dates").and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str()
                && !s.trim().is_empty()
            {
                dates.push(s.to_string());
            }
        }
    }
    let result_hwm = resp
        .get("result_highwatermark")
        .and_then(|x| x.as_string_loose())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(hwm);

    if dates.is_empty() {
        state.partner_high_watermark = result_hwm;
        state.last_successful_refresh_utc = Some(now_unix_secs());
        state.last_error = None;
        return Ok(());
    }

    for (idx, date) in dates.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Canceled.".to_string());
        }
        if dates.len() > 1 {
            on_progress(&format!("sync {}/{}", idx + 1, dates.len()));
        }
        let daily = fetch_daily_sales(transport, api_key, date, config, cancel)?;
        let norm = normalize_date(date);
        state.daily_net_units.insert(norm.clone(), daily.net_units);
        state.daily_net_sales_cents.insert(norm, daily.net_sales_cents);
    }

    state.partner_high_watermark = result_hwm;
    state.last_successful_refresh_utc = Some(now_unix_secs());
    state.last_error = None;
    Ok(())
}

fn fetch_daily_sales<T: HttpTransport>(
    transport: &T,
    api_key: &str,
    date: &str,
    config: &AppConfig,
    cancel: &AtomicBool,
) -> Result<SalesRecordDelta, String> {
    let mut high_watermark_id: i64 = 0;
    let mut total = SalesRecordDelta::default();

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Canceled.".to_string());
        }
        let path = format!(
            "/IPartnerFinancialsService/GetDetailedSales/v001/?key={}&date={}&highwatermark_id={}&format=json",
            url_encode(api_key),
            url_encode(date),
            high_watermark_id,
        );
        let doc = get_json_with_retry(transport, PARTNER_HOST, &path, true, Some(api_key), cancel)?;
        let resp = require_response_obj(&doc)?;

        if let Some(results) = resp.get("results").and_then(|x| x.as_array()) {
            for record in results {
                let d = parse_sales_record(record, config);
                total.net_units += d.net_units;
                total.net_sales_cents += d.net_sales_cents;
            }
        }

        let max_id = resp
            .get("max_id")
            .and_then(|x| x.as_i64())
            .unwrap_or(high_watermark_id);
        if max_id <= high_watermark_id {
            break;
        }
        high_watermark_id = max_id;
    }

    Ok(total)
}

pub fn get_current_players<T: HttpTransport>(
    transport: &T,
    app_id: i32,
    cancel: &AtomicBool,
) -> Result<Option<i32>, String> {
    let path = format!(
        "/ISteamUserStats/GetNumberOfCurrentPlayers/v1/?appid={app_id}&format=json"
    );
    let doc = get_json_with_retry(transport, PUBLIC_API_HOST, &path, false, None, cancel)?;
    let resp = require_response_obj(&doc)?;
    Ok(resp
        .get("player_count")
        .and_then(|x| x.as_i64())
        .map(|n| n.clamp(0, i32::MAX as i64) as i32))
}

pub fn lookup_app_name<T: HttpTransport>(transport: &T, app_id: i32) -> Option<String> {
    if app_id <= 0 {
        return None;
    }
    let path = format!("/api/appdetails?appids={app_id}&filters=basic");
    let resp = transport.get_https(STORE_HOST, &path).ok()?;
    if resp.status != 200 {
        return None;
    }
    let text = String::from_utf8(resp.body).ok()?;
    let doc = json::parse(&text).ok()?;
    let entry = doc.get(&app_id.to_string())?;
    if entry.get("success").and_then(|x| x.as_bool()) != Some(true) {
        return None;
    }
    entry
        .get("data")
        .and_then(|d| d.get("name"))
        .and_then(|n| n.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn get_json_with_retry<T: HttpTransport>(
    transport: &T,
    host: &str,
    path_and_query: &str,
    is_partner: bool,
    secret_key: Option<&str>,
    cancel: &AtomicBool,
) -> Result<JsonValue, String> {
    for attempt in 0..=MAX_RETRIES {
        if cancel.load(Ordering::Relaxed) {
            return Err("Canceled.".to_string());
        }
        match transport.get_https(host, path_and_query) {
            Ok(resp) => {
                if is_partner && (resp.status == 401 || resp.status == 403) {
                    return Err(format!(
                        "Steam API rejected the key or IP whitelist (HTTP {}).",
                        resp.status
                    ));
                }
                if is_retryable_status(resp.status) && attempt < MAX_RETRIES {
                    let delay = resp
                        .retry_after_secs
                        .map(|s| Duration::from_secs(s.clamp(1, 30)))
                        .unwrap_or_else(|| backoff_delay(attempt));
                    if !transport.sleep(delay, cancel) {
                        return Err("Canceled.".to_string());
                    }
                    continue;
                }
                if !(200..300).contains(&resp.status) {
                    return Err(format!("Steam API returned HTTP {}.", resp.status));
                }
                let text = String::from_utf8(resp.body)
                    .map_err(|_| "Steam API returned non-UTF-8 body.".to_string())?;
                return json::parse(&text)
                    .map_err(|e| format!("Invalid Steam API JSON: {e}"));
            }
            Err(err) => {
                if attempt < MAX_RETRIES {
                    if !transport.sleep(backoff_delay(attempt), cancel) {
                        return Err("Canceled.".to_string());
                    }
                    continue;
                }
                return Err(redact_secrets(&err, secret_key));
            }
        }
    }
    Err("Steam API request failed.".to_string())
}

fn is_retryable_status(status: u16) -> bool {
    status == 429 || status == 408 || (500..=599).contains(&status)
}

fn backoff_delay(attempt: u32) -> Duration {
    let secs = (1u64 << attempt.min(4)).min(15);
    Duration::from_secs(secs)
}

fn require_response_obj(doc: &JsonValue) -> Result<&JsonValue, String> {
    doc.get("response")
        .ok_or_else(|| "Steam API response did not contain a response object.".to_string())
}

pub fn parse_sales_record(record: &JsonValue, config: &AppConfig) -> SalesRecordDelta {
    let target = config.target_app_id as i64;
    let matches_app = record.get("primary_appid").and_then(|x| x.as_i64()) == Some(target)
        || record.get("appid").and_then(|x| x.as_i64()) == Some(target);
    if !matches_app {
        return SalesRecordDelta::default();
    }

    let line_type = record
        .get("line_item_type")
        .and_then(|x| x.as_string_loose())
        .unwrap_or_default();
    if !line_type.eq_ignore_ascii_case("Package") {
        return SalesRecordDelta::default();
    }

    let sale_type = record
        .get("package_sale_type")
        .and_then(|x| x.as_string_loose())
        .unwrap_or_default();

    if sale_type.eq_ignore_ascii_case("Retail") {
        let activated = if config.include_retail_key_activations {
            record
                .get("gross_units_activated")
                .and_then(|x| x.as_i64())
                .unwrap_or(0)
        } else {
            0
        };
        return SalesRecordDelta {
            net_units: activated,
            net_sales_cents: 0,
        };
    }

    if !sale_type.eq_ignore_ascii_case("Steam") {
        return SalesRecordDelta::default();
    }

    let net_units = if let Some(n) = record.get("net_units_sold").and_then(|x| x.as_i64()) {
        n
    } else {
        let sold = record
            .get("gross_units_sold")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        let returned = record
            .get("gross_units_returned")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        if returned < 0 {
            sold + returned
        } else {
            sold - returned
        }
    };

    let net_sales_cents = record
        .get("net_sales_usd")
        .and_then(|x| x.as_cents())
        .unwrap_or(0);

    SalesRecordDelta {
        net_units,
        net_sales_cents,
    }
}

pub fn normalize_date(raw: &str) -> String {
    CivilDate::parse_flexible(raw)
        .map(|d| d.format_iso())
        .unwrap_or_else(|| raw.to_string())
}
