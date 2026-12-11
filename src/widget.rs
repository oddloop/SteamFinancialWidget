use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::{AppConfig, HeaderStyle, StateStore, WidgetDisplayMode};
use crate::crypto::{CryptoError, protect, redact_secrets, unprotect};
use crate::json::{format_cents_commas, format_cents_plain, format_i64_commas};
use crate::profile::ProfileOptions;
use crate::render::{CardView, FontSet, WidgetHealth, measure_card_size, present_layered_card};
use crate::settings::show_settings_dialog;
use crate::startup;
use crate::state::WidgetRuntimeState;
use crate::steam::{WinHttpTransport, get_current_players, refresh_sales};
use crate::time_util::{CivilDate, format_local_full, format_local_hhmm, now_unix_secs};
use crate::win32::{
    AF_UNSPEC, AppendMenuW, BeginPaint, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CancelMibChangeNotify2,
    CreatePopupMenu, CreateWindowExW, DWORD, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, EndPaint, GWLP_USERDATA, GetCursorPos, GetDC,
    GetDpiForSystem, GetDpiForWindow, GetMessageW, GetModuleHandleW, GetMonitorInfoW,
    GetWindowLongPtrW, GetWindowRect, HANDLE, HICON, HTCLIENT, HWND, HWND_NOTOPMOST, HWND_TOPMOST,
    ICC_STANDARD_CLASSES, ICC_WIN95_CLASSES, IDC_ARROW, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, INITCOMMONCONTROLSEX, InitCommonControlsEx, IsWindowVisible, KillTimer, LPARAM,
    LRESULT, LoadCursorW, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MSG, MonitorFromPoint, MonitorFromRect, NIF_ICON,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    NotifyIpInterfaceChange, PAINTSTRUCT, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, POINT,
    PostMessageW, PostQuitMessage, RECT, RegisterClassExW, ReleaseCapture, ReleaseDC, SW_HIDE,
    SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetCapture, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, Shell_NotifyIconW, ShowWindow, TOOLINFOW, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TTDT_AUTOPOP, TTDT_INITIAL, TTDT_RESHOW, TTF_IDISHWND, TTF_SUBCLASS,
    TTM_ADDTOOLW, TTM_SETDELAYTIME, TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP,
    TTS_NOPREFIX, TrackPopupMenuEx, TranslateMessage, UINT, UpdateWindow, WM_APP,
    WM_CAPTURECHANGED, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_POWERBROADCAST,
    WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WPARAM, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, copy_text_to_clipboard, copy_wide_into, disable_dwm_rounded_corners,
    hiword, load_app_icon, loword, open_url, set_eco_qos, to_wide, trim_working_set,
};

const WM_APP_TRAY: UINT = WM_APP + 1;
const WM_APP_PROGRESS: UINT = WM_APP + 2;
const WM_APP_REFRESH_DONE: UINT = WM_APP + 3;
const WM_APP_NET_CHANGE: UINT = WM_APP + 4;

const TIMER_REFRESH: usize = 1;
const TIMER_NET_DEBOUNCE: usize = 2;
const TIMER_IDLE_TRIM: usize = 3;

const MAX_TIMER_SLEEP_MS: u32 = 60_000;
const NET_DEBOUNCE_MS: u32 = 3_000;
const IDLE_TRIM_MS: u32 = 10_000;
const AUTO_NET_COOLDOWN_SECS: i64 = 15;

const CMD_TOGGLE_VISIBILITY: usize = 1001;
const CMD_REFRESH_NOW: usize = 1002;
const CMD_COPY_SUMMARY: usize = 1003;
const CMD_OPEN_STORE: usize = 1004;
const CMD_SETTINGS: usize = 1005;
const CMD_ALWAYS_ON_TOP: usize = 1006;
const CMD_MINI_MODE: usize = 1010;
const CMD_LOCK_POSITION: usize = 1007;
const CMD_START_WITH_WINDOWS: usize = 1008;
const CMD_EXIT: usize = 1009;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeEdge {
    None,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl ResizeEdge {
    fn cursor_id(self) -> usize {
        match self {
            Self::None => IDC_ARROW,
            Self::Left | Self::Right => IDC_SIZEWE,
            Self::Top | Self::Bottom => IDC_SIZENS,
            Self::TopLeft | Self::BottomRight => IDC_SIZENWSE,
            Self::TopRight | Self::BottomLeft => IDC_SIZENESW,
        }
    }

    fn is_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    fn is_right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }

    fn is_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }

    fn is_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

struct RefreshResult {
    generation: u32,
    wants_players: bool,
    wants_sales: bool,
    players_ok: bool,
    players_value: Option<i32>,
    players_error: Option<String>,
    sales_ok: bool,
    sales_state: Option<WidgetRuntimeState>,
    sales_error: Option<String>,
    sales_key_decrypt_failed: bool,
}

struct WidgetApp {
    hwnd: HWND,
    tooltip_hwnd: HWND,
    icon_tray: HICON,
    icon_app: HICON,
    activate_msg: UINT,
    profile: ProfileOptions,
    store: StateStore,
    config: AppConfig,
    state: WidgetRuntimeState,
    fonts: FontSet,

    title_text: String,
    players_text: String,
    sales_text: String,
    revenue_text: String,
    status_text: String,
    health: WidgetHealth,

    next_refresh_utc: i64,
    last_successful_auto_refresh_utc: i64,
    failure_count: u32,
    refresh_in_flight: bool,
    refresh_generation: u32,
    refresh_cancel: Option<Arc<AtomicBool>>,
    shutdown: Arc<AtomicBool>,
    net_notify_handle: HANDLE,
    exit_requested: bool,

    dragging: bool,
    drag_moved: bool,
    drag_cursor: POINT,
    drag_origin: POINT,

    resizing: ResizeEdge,
    resize_start_cursor: POINT,
    resize_start_rect: RECT,
    resize_start_scale: i32,
}

impl WidgetApp {
    fn create(
        profile: ProfileOptions,
        activate_msg: UINT,
        store: StateStore,
        config: AppConfig,
        state: WidgetRuntimeState,
    ) -> Result<Box<Self>, String> {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_WIN95_CLASSES,
        };
        unsafe {
            InitCommonControlsEx(&icc);
        }

        let hinst = unsafe { GetModuleHandleW(ptr::null()) };
        let icon_app = load_app_icon(0);
        let icon_tray = load_app_icon(16);

        let class_name = to_wide("SteamFinancialWidgetWindow");
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as UINT,
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(widget_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: icon_app,
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW as *const u16),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: icon_tray,
            };
            RegisterClassExW(&wc);
        }

        let title = to_wide(&format!("Steam Financial Widget{}", profile.display_suffix()));
        let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_LAYERED;
        if config.always_on_top {
            ex_style |= WS_EX_TOPMOST;
        }

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                config.window.x.unwrap_or(100),
                config.window.y.unwrap_or(100),
                config.window.width.max(184),
                config.window.height.max(94),
                ptr::null_mut(),
                ptr::null_mut(),
                hinst,
                ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err("Failed to create widget window.".to_string());
        }

        let dpi = unsafe {
            let d = GetDpiForWindow(hwnd);
            if d > 0 { d } else { GetDpiForSystem().max(96) }
        };
        disable_dwm_rounded_corners(hwnd);

        let tooltip_hwnd = create_tooltip_window(hwnd, hinst);

        let compact_mode = config.compact_mode;
        let initial_scale = config.active_scale_percent();
        let mut app = Box::new(Self {
            hwnd,
            tooltip_hwnd,
            icon_tray,
            icon_app,
            activate_msg,
            profile,
            store,
            config,
            state,
            fonts: FontSet::new(dpi, compact_mode, initial_scale),
            title_text: String::new(),
            players_text: "--".to_string(),
            sales_text: "--".to_string(),
            revenue_text: String::new(),
            status_text: String::new(),
            health: WidgetHealth::Unconfigured,
            next_refresh_utc: 0,
            last_successful_auto_refresh_utc: 0,
            failure_count: 0,
            refresh_in_flight: false,
            refresh_generation: 0,
            refresh_cancel: None,
            shutdown: Arc::new(AtomicBool::new(false)),
            net_notify_handle: ptr::null_mut(),
            exit_requested: false,
            dragging: false,
            drag_moved: false,
            drag_cursor: POINT::default(),
            drag_origin: POINT::default(),
            resizing: ResizeEdge::None,
            resize_start_cursor: POINT::default(),
            resize_start_rect: RECT::default(),
            resize_start_scale: 100,
        });

        let raw_ptr = (&mut *app) as *mut Self;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        }

        app.add_tray_icon();
        app.register_network_notifications();
        app.prepare_initial_placement();
        app.render_state("cached", false);

        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
        }

        // Initial setup check
        let needs_initial_setup = app.config.target_app_id <= 0
            || (app.config.needs_financial_api()
                && !app.config.has_api_key()
                && !app.store.config_exists());
        if needs_initial_setup {
            if !app.open_settings() {
                app.render_state("cached", true);
                app.schedule_refresh_after(app.config.poll_interval_secs());
            }
        } else {
            app.begin_refresh("startup");
        }

        Ok(app)
    }

    fn run_message_loop(self: Box<Self>) {
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
        }
        // `self` drops here cleanly releasing handles, tray icon, fonts, and network callback.
    }

    fn card_view(&self) -> CardView<'_> {
        // Mini mode intentionally shows numbers only (clean compact counter); hover tooltip still shows everything.
        let mini = self.config.compact_mode;
        let show_rev = !mini && self.config.show_net_revenue_usd && self.config.needs_financial_api();
        let title = if mini
            || self.config.header_style == HeaderStyle::Hidden
            || self.title_text.is_empty()
        {
            None
        } else {
            Some(self.title_text.as_str())
        };
        let status_text = if !mini && self.config.show_status_line {
            Some(self.status_text.as_str())
        } else {
            None
        };
        CardView {
            title,
            display_mode: self.config.display_mode,
            alignment: self.config.text_alignment,
            players_text: &self.players_text,
            sales_text: &self.sales_text,
            revenue_text: if show_rev { Some(&self.revenue_text) } else { None },
            status_text,
            health: self.health,
        }
    }

    fn prepare_initial_placement(&mut self) {
        self.rebuild_title();
        let desired = unsafe {
            let hdc = GetDC(self.hwnd);
            let sz = measure_card_size(hdc, &self.fonts, &self.card_view());
            ReleaseDC(self.hwnd, hdc);
            sz
        };
        let work = get_primary_work_area();
        let x = self
            .config
            .window
            .x
            .unwrap_or(work.right - desired.cx - self.fonts.scale(18));
        let y = self
            .config
            .window
            .y
            .unwrap_or(work.top + self.fonts.scale(18));
        let (cx, cy) = clamp_to_monitor(x, y, desired.cx, desired.cy);
        present_layered_card(
            self.hwnd,
            POINT { x: cx, y: cy },
            desired.cx,
            desired.cy,
            self.config.clamped_alpha(),
            &self.fonts,
            &self.card_view(),
        );
    }

    fn apply_widget_sizing(&self, preserve_anchor: bool) {
        let mut old_rc = RECT::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut old_rc);
        }

        let desired = unsafe {
            let hdc = GetDC(self.hwnd);
            let sz = measure_card_size(hdc, &self.fonts, &self.card_view());
            ReleaseDC(self.hwnd, hdc);
            sz
        };

        let mut next_x = old_rc.left;
        let mut next_y = old_rc.top;
        if preserve_anchor && (old_rc.width() != desired.cx || old_rc.height() != desired.cy) {
            let area = get_work_area_for_rect(old_rc);
            let center_x = old_rc.left + old_rc.width() / 2;
            let center_y = old_rc.top + old_rc.height() / 2;
            if center_x > area.left + area.width() / 2 {
                next_x = old_rc.right - desired.cx;
            }
            if center_y > area.top + area.height() / 2 {
                next_y = old_rc.bottom - desired.cy;
            }
        }
        let (cx, cy) = clamp_to_monitor(next_x, next_y, desired.cx, desired.cy);
        present_layered_card(
            self.hwnd,
            POINT { x: cx, y: cy },
            desired.cx,
            desired.cy,
            self.config.clamped_alpha(),
            &self.fonts,
            &self.card_view(),
        );
    }

    fn save_window_placement(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            if GetWindowRect(self.hwnd, &mut rc) == 0 {
                return;
            }
        }
        self.config.window.x = Some(rc.left);
        self.config.window.y = Some(rc.top);
        self.config.window.width = rc.width();
        self.config.window.height = rc.height();
        self.store.save_config(&self.config);
    }

    fn schedule_refresh_after(&mut self, secs: i64) {
        self.next_refresh_utc = now_unix_secs() + secs.max(1);
        self.arm_dynamic_refresh_timer();
    }

    fn arm_dynamic_refresh_timer(&self) {
        let now = now_unix_secs();
        let remaining_secs = (self.next_refresh_utc - now).max(1);
        let delay_ms = (remaining_secs.saturating_mul(1000)).min(MAX_TIMER_SLEEP_MS as i64) as u32;
        unsafe {
            SetTimer(self.hwnd, TIMER_REFRESH, delay_ms.max(500), ptr::null());
        }
    }

    fn schedule_idle_trim(&self) {
        unsafe {
            SetTimer(self.hwnd, TIMER_IDLE_TRIM, IDLE_TRIM_MS, ptr::null());
        }
    }

    fn cancel_in_flight_refresh(&mut self) {
        if let Some(cancel) = self.refresh_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.refresh_in_flight = false;
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
    }

    fn begin_refresh(&mut self, reason: &str) {
        if self.config.target_app_id <= 0 {
            self.health = WidgetHealth::Unconfigured;
            self.status_text = "setup required".to_string();
            self.rebuild_title();
            self.update_tooltips();
            self.apply_widget_sizing(true);
            self.schedule_refresh_after(self.config.poll_interval_secs());
            return;
        }

        if self.config.needs_financial_api()
            && !self.config.has_api_key()
            && !self.config.needs_current_players()
        {
            self.health = WidgetHealth::Unconfigured;
            self.status_text = "API key required".to_string();
            self.rebuild_title();
            self.update_tooltips();
            self.apply_widget_sizing(true);
            self.schedule_refresh_after(self.config.poll_interval_secs());
            return;
        }

        if self.refresh_in_flight {
            return;
        }

        // Temporarily lift EcoQoS during active network refresh for snappy responsiveness
        set_eco_qos(false);
        unsafe {
            KillTimer(self.hwnd, TIMER_IDLE_TRIM);
        }

        self.refresh_in_flight = true;
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        let generation = self.refresh_generation;

        self.health = WidgetHealth::Syncing;
        self.status_text = if reason == "manual" {
            "refreshing...".to_string()
        } else {
            "syncing...".to_string()
        };
        self.rebuild_title();
        self.apply_widget_sizing(true);

        let hwnd_raw = self.hwnd as usize;
        let config_clone = self.config.clone();
        let state_clone = self.state.clone();
        let shutdown = Arc::clone(&self.shutdown);
        let job_cancel = Arc::new(AtomicBool::new(false));
        self.refresh_cancel = Some(Arc::clone(&job_cancel));

        std::thread::spawn(move || {
            let result = execute_refresh_worker(
                generation,
                hwnd_raw,
                config_clone,
                state_clone,
                &job_cancel,
            );
            if shutdown.load(Ordering::Relaxed) || job_cancel.load(Ordering::Relaxed) {
                return;
            }
            let boxed = Box::new(result);
            unsafe {
                PostMessageW(
                    hwnd_raw as HWND,
                    WM_APP_REFRESH_DONE,
                    0,
                    Box::into_raw(boxed) as LPARAM,
                );
            }
        });
    }

    fn on_refresh_done(&mut self, res: RefreshResult) {
        if res.generation != self.refresh_generation {
            return;
        }
        self.refresh_in_flight = false;
        self.refresh_cancel = None;
        let now = now_unix_secs();

        if res.wants_players {
            if res.players_ok {
                self.state.current_players = res.players_value;
                self.state.last_current_players_refresh_utc = Some(now);
                self.state.last_current_players_error = None;
            } else {
                self.state.last_current_players_error = res.players_error;
            }
        }

        if res.wants_sales {
            if res.sales_ok {
                if let Some(updated_sales) = res.sales_state {
                    self.state.partner_high_watermark = updated_sales.partner_high_watermark;
                    self.state.daily_net_units = updated_sales.daily_net_units;
                    self.state.daily_net_sales_4dp = updated_sales.daily_net_sales_4dp;
                }
                self.state.last_successful_refresh_utc = Some(now);
                self.state.last_error = None;
            } else {
                self.state.last_error = res.sales_error;
            }
        }

        let active_count = (res.wants_players as u32) + (res.wants_sales as u32);
        let success_count = ((res.wants_players && res.players_ok) as u32)
            + ((res.wants_sales && res.sales_ok) as u32);

        if active_count > 0 && success_count == active_count {
            self.state.last_combined_refresh_utc = Some(now);
            self.failure_count = 0;
            self.last_successful_auto_refresh_utc = now;
            self.store.save_runtime_state(&self.state);
            self.render_state("updated", true);
            self.schedule_refresh_after(self.config.poll_interval_secs());
            self.schedule_idle_trim();
            return;
        }

        self.failure_count = self.failure_count.saturating_add(1);
        self.store.save_runtime_state(&self.state);

        if res.sales_key_decrypt_failed && (!res.wants_players || !res.players_ok) {
            self.render_state("key_error", true);
        } else if success_count > 0 {
            let status = if res.wants_sales && !res.sales_ok {
                "sales_error"
            } else {
                "players_error"
            };
            self.render_state(status, true);
        } else {
            self.render_state("offline", true);
        }

        let retry_secs = self.failure_retry_secs();
        self.schedule_refresh_after(retry_secs);
        self.schedule_idle_trim();
    }

    fn failure_retry_secs(&self) -> i64 {
        let retry = match self.failure_count {
            0 | 1 => 30,
            2 => 60,
            3 => 120,
            _ => 300,
        };
        retry.min(self.config.poll_interval_secs())
    }

    fn format_count(&self, value: i64) -> String {
        if self.config.use_thousands_separator {
            format_i64_commas(value)
        } else {
            value.to_string()
        }
    }

    fn format_usd_cents(&self, cents: i64) -> String {
        if self.config.use_thousands_separator {
            format_cents_commas(cents)
        } else {
            format_cents_plain(cents)
        }
    }

    fn format_signed_count(&self, value: i64) -> String {
        if value > 0 {
            format!("+{}", self.format_count(value))
        } else {
            self.format_count(value)
        }
    }

    fn render_state(&mut self, status: &str, preserve_anchor: bool) {
        self.players_text = self
            .state
            .current_players
            .map(|p| self.format_count(p as i64))
            .unwrap_or_else(|| "--".to_string());

        self.sales_text = if !self.state.has_any_sales_data() {
            "--".to_string()
        } else {
            self.format_count(self.state.total_net_downloads())
        };

        self.revenue_text = if !self.state.has_any_sales_data() {
            "--".to_string()
        } else {
            format!(
                "${} net",
                self.format_usd_cents(self.state.total_net_sales_cents_rounded())
            )
        };

        let last = self.latest_relevant_timestamp();

        if self.config.target_app_id <= 0 {
            self.health = WidgetHealth::Unconfigured;
            self.status_text = "setup required".to_string();
        } else if self.config.needs_financial_api()
            && !self.config.has_api_key()
            && !self.config.needs_current_players()
        {
            self.health = WidgetHealth::Unconfigured;
            self.status_text = "API key required".to_string();
        } else {
            match status {
                "updated" => {
                    self.health = WidgetHealth::Healthy;
                    self.status_text = self.build_healthy_status_text(last);
                }
                "sales_error" => {
                    self.health = WidgetHealth::Degraded;
                    let prefix = if !self.config.has_api_key() {
                        "key needed"
                    } else {
                        "sales err"
                    };
                    self.status_text = last_seen_text(prefix, last);
                }
                "players_error" => {
                    self.health = WidgetHealth::Degraded;
                    self.status_text = last_seen_text("ccu err", last);
                }
                "key_error" => {
                    self.health = WidgetHealth::Error;
                    self.status_text = "re-enter API key".to_string();
                }
                "offline" => {
                    self.health = WidgetHealth::Error;
                    self.status_text = last_seen_text("offline", last);
                }
                _ => {
                    self.health = if last.is_none() {
                        WidgetHealth::Unconfigured
                    } else {
                        WidgetHealth::Degraded
                    };
                    self.status_text = last_seen_text("cached", last);
                }
            }
        }

        self.rebuild_title();
        self.update_tooltips();
        self.apply_widget_sizing(preserve_anchor);
    }

    fn latest_relevant_timestamp(&self) -> Option<i64> {
        match self.config.display_mode {
            WidgetDisplayMode::PlayersOnly => self
                .state
                .last_current_players_refresh_utc
                .or(self.state.last_combined_refresh_utc),
            WidgetDisplayMode::UnitsOnly => self
                .state
                .last_successful_refresh_utc
                .or(self.state.last_combined_refresh_utc),
            WidgetDisplayMode::PlayersAndUnits => self
                .state
                .last_combined_refresh_utc
                .or(self.state.last_successful_refresh_utc)
                .or(self.state.last_current_players_refresh_utc),
        }
    }

    fn build_healthy_status_text(&self, last: Option<i64>) -> String {
        if self.config.needs_financial_api() && self.state.has_any_sales_data() {
            let today = CivilDate::today_pacific();
            let today_units = self.state.units_for_date(today);
            if today_units != 0 {
                let time = last
                    .map(|t| format!(" · {}", format_local_hhmm(t)))
                    .unwrap_or_default();
                return format!("{} today{time}", self.format_signed_count(today_units));
            }
        }
        last_seen_text("updated", last)
    }

    fn rebuild_title(&mut self) {
        let name = self.config.effective_app_name().to_uppercase();
        self.title_text = match self.config.header_style {
            HeaderStyle::Hidden => String::new(),
            HeaderStyle::AppNameOnly => name,
            HeaderStyle::AppNameAndLabels => {
                let metric = match self.config.display_mode {
                    WidgetDisplayMode::PlayersOnly => "PLAYERS",
                    WidgetDisplayMode::UnitsOnly => "NET UNITS",
                    WidgetDisplayMode::PlayersAndUnits => "PLAYERS / NET UNITS",
                };
                format!("{name} · {metric}")
            }
        };
    }

    fn update_tooltips(&self) {
        let today = CivilDate::today_pacific();
        let mut lines = Vec::new();
        let mut header = self.config.effective_app_name();
        if self.config.target_app_id > 0 {
            header.push_str(&format!(" (AppID {})", self.config.target_app_id));
        }
        if !self.profile.is_default() {
            header.push_str(&self.profile.display_suffix());
        }
        lines.push(header);

        if self.config.needs_current_players() {
            lines.push(format!("Players online: {}", self.players_text));
        }

        if self.config.needs_financial_api() {
            let retail_tag = if self.config.include_retail_key_activations {
                " (incl. retail keys)"
            } else {
                ""
            };
            lines.push(format!("Net units: {}{retail_tag}", self.sales_text));

            if self.state.has_any_sales_data() {
                let today_u = self.state.units_for_date(today);
                let week_u = self.state.units_in_last_days(today, 7);
                let mut delta_line = format!(
                    "Today (PT): {}  |  7d: {}",
                    self.format_signed_count(today_u),
                    self.format_signed_count(week_u)
                );
                if today_u == 0
                    && let Some((latest_date, latest_units)) = self.state.latest_recorded_day()
                    && latest_date != today
                {
                    delta_line.push_str(&format!(
                        "  |  Last ({}): {}",
                        latest_date.format_mm_dd(),
                        self.format_signed_count(latest_units)
                    ));
                }
                lines.push(delta_line);
            }

            if self.config.show_net_revenue_usd && self.state.has_any_sales_data() {
                lines.push(format!(
                    "Net revenue: ${} USD",
                    self.format_usd_cents(self.state.total_net_sales_cents_rounded())
                ));
            }
        }

        if let Some(ts) = self.latest_relevant_timestamp() {
            lines.push(format!("Last sync: {}", format_local_full(ts)));
        }

        if self.config.needs_financial_api()
            && let Some(err) = &self.state.last_error
        {
            lines.push(format!("Sales error: {err}"));
        }
        if self.config.needs_current_players()
            && let Some(err) = &self.state.last_current_players_error
        {
            lines.push(format!("Players error: {err}"));
        }

        lines.push("Double-click: refresh · Right-click: options".to_string());
        let tip = lines.join("\r\n");
        update_tooltip_text(self.tooltip_hwnd, self.hwnd, &tip);

        let tray_summary = match self.config.display_mode {
            WidgetDisplayMode::PlayersOnly => {
                format!("{}: {} playing", self.config.effective_app_name(), self.players_text)
            }
            WidgetDisplayMode::UnitsOnly => {
                format!("{}: {} units", self.config.effective_app_name(), self.sales_text)
            }
            WidgetDisplayMode::PlayersAndUnits => format!(
                "{}: {} / {}",
                self.config.effective_app_name(),
                self.players_text,
                self.sales_text
            ),
        };
        self.update_tray_tip(&tray_summary);
    }

    fn copy_summary(&self) {
        if self.config.target_app_id <= 0 {
            return;
        }
        let mut parts = Vec::new();
        if self.config.needs_current_players() {
            parts.push(format!("{} playing", self.players_text));
        }
        if self.config.needs_financial_api() {
            let today_u = self.state.units_for_date(CivilDate::today_pacific());
            let delta = if self.state.has_any_sales_data() && today_u != 0 {
                format!(" ({} today)", self.format_signed_count(today_u))
            } else {
                String::new()
            };
            parts.push(format!("{} net units{delta}", self.sales_text));
            if self.config.show_net_revenue_usd && self.state.has_any_sales_data() {
                parts.push(format!(
                    "${} net",
                    self.format_usd_cents(self.state.total_net_sales_cents_rounded())
                ));
            }
        }
        let summary = format!(
            "{} (AppID {}): {}",
            self.config.effective_app_name(),
            self.config.target_app_id,
            parts.join(" | ")
        );
        copy_text_to_clipboard(self.hwnd, &summary);
    }

    fn open_store_page(&self) {
        if self.config.target_app_id > 0 {
            open_url(&format!(
                "https://store.steampowered.com/app/{}/",
                self.config.target_app_id
            ));
        }
    }

    fn open_settings(&mut self) -> bool {
        let Some(res) = show_settings_dialog(self.hwnd, &self.config, &self.profile, self.icon_app) else {
            return false;
        };

        let prev_key_plain = self
            .config
            .protected_api_key
            .as_deref()
            .and_then(|enc| unprotect(enc).ok());
        let had_key = self.config.has_api_key();
        let mut api_key_changed = false;

        if let Some(new_key) = res.new_api_key {
            if prev_key_plain.as_deref() != Some(new_key.as_str()) {
                api_key_changed = true;
            }
            if let Ok(enc) = protect(&new_key) {
                self.config.protected_api_key = Some(enc);
            }
        } else if res.clear_saved_api_key {
            if had_key {
                api_key_changed = true;
            }
            self.config.protected_api_key = None;
        }

        let app_changed = self.config.target_app_id != res.target_app_id;
        let counting_changed =
            self.config.include_retail_key_activations != res.include_retail_key_activations;
        let needs_revenue_resync = res.show_net_revenue_usd
            && !self.config.show_net_revenue_usd
            && !self.state.daily_net_units.is_empty()
            && self.state.daily_net_sales_4dp.is_empty();

        let compact_changed = self.config.compact_mode != res.compact_mode;
        self.config.target_app_id = res.target_app_id;
        self.config.app_name = res.app_name;
        self.config.poll_interval_minutes = res.poll_interval_minutes;
        self.config.opacity_percent = res.opacity_percent;
        self.config.display_mode = res.display_mode;
        self.config.header_style = res.header_style;
        self.config.text_alignment = res.text_alignment;
        self.config.use_thousands_separator = res.use_thousands_separator;
        self.config.show_status_line = res.show_status_line;
        self.config.compact_mode = res.compact_mode;
        self.config.always_on_top = res.always_on_top;
        self.config.lock_position = res.lock_position;
        self.config.start_with_windows = res.start_with_windows;
        self.config.include_retail_key_activations = res.include_retail_key_activations;
        self.config.show_net_revenue_usd = res.show_net_revenue_usd;

        if compact_changed {
            self.fonts = FontSet::new(
                self.fonts.window_dpi,
                self.config.compact_mode,
                self.config.active_scale_percent(),
            );
        }

        self.apply_topmost_and_opacity();
        startup::set_enabled(&self.profile, self.config.start_with_windows);

        if app_changed {
            self.state = WidgetRuntimeState::default();
            self.cancel_in_flight_refresh();
        } else if api_key_changed || counting_changed || needs_revenue_resync {
            self.state.reset_financial_cache();
            self.cancel_in_flight_refresh();
        }

        self.store.save_config(&self.config);
        self.store.save_runtime_state(&self.state);
        self.render_state("cached", true);
        self.begin_refresh("settings");
        true
    }

    fn apply_topmost_and_opacity(&self) {
        let insert_after = if self.config.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                self.hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.apply_widget_sizing(false);
    }

    fn show_widget(&self) {
        let insert_after = if self.config.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            ShowWindow(self.hwnd, SW_RESTORE);
            SetWindowPos(
                self.hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            SetForegroundWindow(self.hwnd);
        }
    }

    fn show_context_menu(&mut self, x: i32, y: i32) {
        let hmenu = unsafe { CreatePopupMenu() };
        if hmenu.is_null() {
            return;
        }
        let visible = unsafe { IsWindowVisible(self.hwnd) != 0 };
        let has_app = self.config.target_app_id > 0;
        let startup_on = startup::is_enabled(&self.profile);

        append_menu_item(hmenu, CMD_MINI_MODE, "Mini mode", self.config.compact_mode, true);
        append_menu_item(hmenu, CMD_ALWAYS_ON_TOP, "Always on top", self.config.always_on_top, true);
        append_menu_item(hmenu, CMD_LOCK_POSITION, "Lock position", self.config.lock_position, true);
        append_menu_item(hmenu, CMD_START_WITH_WINDOWS, "Start with Windows", startup_on, true);
        unsafe {
            AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
        }
        append_menu_item(hmenu, CMD_REFRESH_NOW, "Refresh now", false, true);
        append_menu_item(hmenu, CMD_TOGGLE_VISIBILITY, if visible { "Hide widget" } else { "Show widget" }, false, true);
        append_menu_item(hmenu, CMD_COPY_SUMMARY, "Copy summary", false, has_app);
        append_menu_item(hmenu, CMD_OPEN_STORE, "Open Steam Store page", false, has_app);
        unsafe {
            AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
        }
        append_menu_item(hmenu, CMD_SETTINGS, "Settings...", false, true);
        append_menu_item(hmenu, CMD_EXIT, "Exit", false, true);

        let cmd = unsafe {
            SetForegroundWindow(self.hwnd);
            let selected = TrackPopupMenuEx(
                hmenu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                x,
                y,
                self.hwnd,
                ptr::null(),
            );
            DestroyMenu(hmenu);
            selected as usize
        };

        match cmd {
            CMD_TOGGLE_VISIBILITY => unsafe {
                if visible {
                    ShowWindow(self.hwnd, SW_HIDE);
                } else {
                    self.show_widget();
                }
            },
            CMD_REFRESH_NOW => self.begin_refresh("manual"),
            CMD_COPY_SUMMARY => self.copy_summary(),
            CMD_OPEN_STORE => self.open_store_page(),
            CMD_SETTINGS => {
                self.open_settings();
            }
            CMD_MINI_MODE => {
                self.config.compact_mode = !self.config.compact_mode;
                self.fonts = FontSet::new(
                    self.fonts.window_dpi,
                    self.config.compact_mode,
                    self.config.active_scale_percent(),
                );
                self.store.save_config(&self.config);
                self.apply_widget_sizing(true);
            }
            CMD_ALWAYS_ON_TOP => {
                self.config.always_on_top = !self.config.always_on_top;
                self.apply_topmost_and_opacity();
                self.store.save_config(&self.config);
            }
            CMD_LOCK_POSITION => {
                self.config.lock_position = !self.config.lock_position;
                self.store.save_config(&self.config);
            }
            CMD_START_WITH_WINDOWS => {
                let next = !startup::is_enabled(&self.profile);
                startup::set_enabled(&self.profile, next);
                self.config.start_with_windows = next;
                self.store.save_config(&self.config);
            }
            CMD_EXIT => {
                self.exit_requested = true;
                unsafe {
                    DestroyWindow(self.hwnd);
                }
            }
            _ => {}
        }
    }

    fn add_tray_icon(&self) {
        let mut nid = self.base_notify_data();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = self.icon_tray;
        copy_wide_into(
            &mut nid.szTip,
            &truncate_tray_tip(&format!("Steam Financial Widget{}", self.profile.display_suffix())),
        );
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn update_tray_tip(&self, tip: &str) {
        let mut nid = self.base_notify_data();
        nid.uFlags = NIF_TIP;
        copy_wide_into(&mut nid.szTip, &truncate_tray_tip(tip));
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn remove_tray_icon(&self) {
        let nid = self.base_notify_data();
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn base_notify_data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: 0,
            uCallbackMessage: 0,
            hIcon: ptr::null_mut(),
            szTip: [0; 128],
            dwState: 0,
            dwStateMask: 0,
            szInfo: [0; 256],
            uVersion: 0,
            szInfoTitle: [0; 64],
            dwInfoFlags: 0,
            guidItem: Default::default(),
            hBalloonIcon: ptr::null_mut(),
        }
    }

    fn register_network_notifications(&mut self) {
        let mut handle: HANDLE = ptr::null_mut();
        let status = unsafe {
            NotifyIpInterfaceChange(
                AF_UNSPEC,
                ip_interface_change_callback,
                self.hwnd,
                0,
                &mut handle,
            )
        };
        if status == 0 && !handle.is_null() {
            self.net_notify_handle = handle;
        }
    }

    fn hit_test_resize_edge(&self, screen_pt: POINT) -> ResizeEdge {
        if self.config.lock_position {
            return ResizeEdge::None;
        }
        let mut rc = RECT::default();
        unsafe {
            if GetWindowRect(self.hwnd, &mut rc) == 0 {
                return ResizeEdge::None;
            }
        }
        let w = rc.width();
        let h = rc.height();
        let edge_grip = self.fonts.scale_physical(6).min(w / 4).min(h / 4).max(4);
        let corner_grip = self.fonts.scale_physical(12).min(w / 3).min(h / 3).max(edge_grip);

        let x = screen_pt.x - rc.left;
        let y = screen_pt.y - rc.top;
        if x < 0 || y < 0 || x > w || y > h {
            return ResizeEdge::None;
        }

        let near_l = x < edge_grip;
        let near_r = x >= w - edge_grip;
        let near_t = y < edge_grip;
        let near_b = y >= h - edge_grip;

        let cor_l = x < corner_grip;
        let cor_r = x >= w - corner_grip;
        let cor_t = y < corner_grip;
        let cor_b = y >= h - corner_grip;

        if (near_l && cor_t) || (cor_l && near_t) {
            ResizeEdge::TopLeft
        } else if (near_r && cor_t) || (cor_r && near_t) {
            ResizeEdge::TopRight
        } else if (near_l && cor_b) || (cor_l && near_b) {
            ResizeEdge::BottomLeft
        } else if (near_r && cor_b) || (cor_r && near_b) {
            ResizeEdge::BottomRight
        } else if near_l {
            ResizeEdge::Left
        } else if near_r {
            ResizeEdge::Right
        } else if near_t {
            ResizeEdge::Top
        } else if near_b {
            ResizeEdge::Bottom
        } else {
            ResizeEdge::None
        }
    }

    fn apply_interactive_resize(&mut self, pt: POINT) {
        let edge = self.resizing;
        if edge == ResizeEdge::None {
            return;
        }
        let dx = pt.x - self.resize_start_cursor.x;
        let dy = pt.y - self.resize_start_cursor.y;
        let start_w = self.resize_start_rect.width().max(1) as f64;
        let start_h = self.resize_start_rect.height().max(1) as f64;

        let x_ratio = if edge.is_right() {
            Some((start_w + dx as f64) / start_w)
        } else if edge.is_left() {
            Some((start_w - dx as f64) / start_w)
        } else {
            None
        };
        let y_ratio = if edge.is_bottom() {
            Some((start_h + dy as f64) / start_h)
        } else if edge.is_top() {
            Some((start_h - dy as f64) / start_h)
        } else {
            None
        };

        let ratio = match (x_ratio, y_ratio) {
            (Some(xr), Some(yr)) => (xr + yr) * 0.5,
            (Some(xr), None) => xr,
            (None, Some(yr)) => yr,
            (None, None) => return,
        };

        let next_scale = ((self.resize_start_scale as f64) * ratio).round().clamp(50.0, 300.0) as i32;
        if next_scale == self.config.active_scale_percent() {
            return;
        }

        self.config.set_active_scale_percent(next_scale);
        self.fonts = FontSet::new(
            self.fonts.window_dpi,
            self.config.compact_mode,
            next_scale,
        );

        let desired = unsafe {
            let hdc = GetDC(self.hwnd);
            let sz = measure_card_size(hdc, &self.fonts, &self.card_view());
            ReleaseDC(self.hwnd, hdc);
            sz
        };

        let next_x = if edge.is_left() {
            self.resize_start_rect.right - desired.cx
        } else {
            self.resize_start_rect.left
        };
        let next_y = if edge.is_top() {
            self.resize_start_rect.bottom - desired.cy
        } else {
            self.resize_start_rect.top
        };

        let (cx, cy) = clamp_to_monitor(next_x, next_y, desired.cx, desired.cy);
        present_layered_card(
            self.hwnd,
            POINT { x: cx, y: cy },
            desired.cx,
            desired.cy,
            self.config.clamped_alpha(),
            &self.fonts,
            &self.card_view(),
        );
    }

    fn schedule_debounced_network_refresh(&self) {
        unsafe {
            KillTimer(self.hwnd, TIMER_NET_DEBOUNCE);
            SetTimer(self.hwnd, TIMER_NET_DEBOUNCE, NET_DEBOUNCE_MS, ptr::null());
        }
    }
}

impl Drop for WidgetApp {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.cancel_in_flight_refresh();
        if !self.net_notify_handle.is_null() {
            unsafe {
                CancelMibChangeNotify2(self.net_notify_handle);
            }
            self.net_notify_handle = ptr::null_mut();
        }
        self.remove_tray_icon();
        unsafe {
            if !self.icon_tray.is_null() {
                DestroyIcon(self.icon_tray);
            }
            if !self.icon_app.is_null() {
                DestroyIcon(self.icon_app);
            }
        }
    }
}

pub fn run(
    profile: ProfileOptions,
    activate_msg: UINT,
    store: StateStore,
    config: AppConfig,
    state: WidgetRuntimeState,
) -> Result<(), String> {
    let app = WidgetApp::create(profile, activate_msg, store, config, state)?;
    app.run_message_loop();
    Ok(())
}

unsafe extern "system" fn ip_interface_change_callback(
    caller_context: *mut c_void,
    _row: *mut c_void,
    _notification_type: DWORD,
) {
    if !caller_context.is_null() {
        unsafe {
            PostMessageW(caller_context as HWND, WM_APP_NET_CHANGE, 0, 0);
        }
    }
}

fn execute_refresh_worker(
    generation: u32,
    hwnd_raw: usize,
    config: AppConfig,
    state_snapshot: WidgetRuntimeState,
    shutdown: &AtomicBool,
) -> RefreshResult {
    let wants_players = config.needs_current_players();
    let wants_sales = config.needs_financial_api();

    let mut decrypted_key: Option<String> = None;
    let mut pre_sales_error: Option<String> = None;
    let mut sales_key_decrypt_failed = false;

    if wants_sales {
        match &config.protected_api_key {
            None => {
                pre_sales_error =
                    Some("Financial API key is required. Open Settings to configure it.".to_string());
            }
            Some(enc) if enc.trim().is_empty() => {
                pre_sales_error =
                    Some("Financial API key is required. Open Settings to configure it.".to_string());
            }
            Some(enc) => match unprotect(enc) {
                Ok(key) => decrypted_key = Some(key),
                Err(CryptoError::DecryptFailed(msg)) => {
                    sales_key_decrypt_failed = true;
                    pre_sales_error = Some(msg);
                }
                Err(err) => {
                    pre_sales_error = Some(redact_secrets(&err.to_string(), None));
                }
            },
        }
    }

    let can_call_sales = wants_sales && decrypted_key.is_some();

    let mut players_ok = false;
    let mut players_value = None;
    let mut players_error = None;
    let mut sales_ok = false;
    let mut sales_state = None;
    let mut sales_error = pre_sales_error;

    if wants_players && can_call_sales {
        // Run public CCU and Financial API in parallel on scoped threads (zero idle threads afterward!)
        std::thread::scope(|s| {
            let p_handle = s.spawn(|| {
                let transport = WinHttpTransport::new();
                get_current_players(&transport, config.target_app_id, shutdown)
            });

            let s_handle = s.spawn(|| {
                let transport = WinHttpTransport::new();
                let mut working = state_snapshot;
                let key = decrypted_key.as_deref().unwrap();
                let res = refresh_sales(&transport, key, &config, &mut working, shutdown, |msg| {
                    let payload = Box::new((generation, msg.to_string()));
                    unsafe {
                        PostMessageW(
                            hwnd_raw as HWND,
                            WM_APP_PROGRESS,
                            0,
                            Box::into_raw(payload) as LPARAM,
                        );
                    }
                });
                res.map(|()| working)
            });

            match p_handle.join() {
                Ok(Ok(val)) => {
                    players_ok = true;
                    players_value = val;
                }
                Ok(Err(e)) => {
                    players_error = Some(redact_secrets(&e, None));
                }
                Err(_) => {
                    players_error = Some("Players fetch failed.".to_string());
                }
            }

            match s_handle.join() {
                Ok(Ok(st)) => {
                    sales_ok = true;
                    sales_state = Some(st);
                    sales_error = None;
                }
                Ok(Err(e)) => {
                    sales_error = Some(redact_secrets(&e, decrypted_key.as_deref()));
                }
                Err(_) => {
                    sales_error = Some("Sales sync failed.".to_string());
                }
            }
        });
    } else {
        if wants_players {
            let transport = WinHttpTransport::new();
            match get_current_players(&transport, config.target_app_id, shutdown) {
                Ok(val) => {
                    players_ok = true;
                    players_value = val;
                }
                Err(e) => {
                    players_error = Some(redact_secrets(&e, None));
                }
            }
        }
        if can_call_sales {
            let transport = WinHttpTransport::new();
            let mut working = state_snapshot;
            let key = decrypted_key.as_deref().unwrap();
            match refresh_sales(&transport, key, &config, &mut working, shutdown, |msg| {
                let payload = Box::new((generation, msg.to_string()));
                unsafe {
                    PostMessageW(
                        hwnd_raw as HWND,
                        WM_APP_PROGRESS,
                        0,
                        Box::into_raw(payload) as LPARAM,
                    );
                }
            }) {
                Ok(()) => {
                    sales_ok = true;
                    sales_state = Some(working);
                    sales_error = None;
                }
                Err(e) => {
                    sales_error = Some(redact_secrets(&e, Some(key)));
                }
            }
        }
    }

    RefreshResult {
        generation,
        wants_players,
        wants_sales,
        players_ok,
        players_value,
        players_error,
        sales_ok,
        sales_state,
        sales_error,
        sales_key_decrypt_failed,
    }
}

unsafe extern "system" fn widget_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetApp };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *ptr };

    if app.activate_msg != 0 && msg == app.activate_msg {
        app.show_widget();
        return 0;
    }

    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            // Layered window content is presented atomically via UpdateLayeredWindow;
            // just validate the paint region here.
            let mut ps = PAINTSTRUCT {
                hdc: ptr::null_mut(),
                fErase: 0,
                rcPaint: RECT::default(),
                fRestore: 0,
                fIncUpdate: 0,
                rgbReserved: [0; 32],
            };
            unsafe {
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
            }
            return 0;
        }
        WM_DPICHANGED => {
            let new_dpi = loword(wparam) as u32;
            if new_dpi > 0 && new_dpi != app.fonts.window_dpi {
                app.fonts = FontSet::new(
                    new_dpi,
                    app.config.compact_mode,
                    app.config.active_scale_percent(),
                );
                app.apply_widget_sizing(true);
            }
            return 0;
        }
        WM_SETCURSOR => {
            if loword(lparam as usize) == HTCLIENT {
                let edge = if app.resizing != ResizeEdge::None {
                    app.resizing
                } else {
                    let mut pt = POINT::default();
                    unsafe {
                        GetCursorPos(&mut pt);
                    }
                    app.hit_test_resize_edge(pt)
                };
                unsafe {
                    let cursor = LoadCursorW(ptr::null_mut(), edge.cursor_id() as *const u16);
                    SetCursor(cursor);
                }
                return 1;
            }
        }
        WM_LBUTTONDOWN => {
            if !app.config.lock_position {
                let mut pt = POINT::default();
                let mut rc = RECT::default();
                unsafe {
                    GetCursorPos(&mut pt);
                    GetWindowRect(hwnd, &mut rc);
                    SetCapture(hwnd);
                }
                let edge = app.hit_test_resize_edge(pt);
                if edge != ResizeEdge::None {
                    app.resizing = edge;
                    app.resize_start_cursor = pt;
                    app.resize_start_rect = rc;
                    app.resize_start_scale = app.config.active_scale_percent();
                } else {
                    app.dragging = true;
                    app.drag_moved = false;
                    app.drag_cursor = pt;
                    app.drag_origin = POINT {
                        x: rc.left,
                        y: rc.top,
                    };
                }
            }
            return 0;
        }
        WM_MOUSEMOVE => {
            if app.resizing != ResizeEdge::None {
                let mut pt = POINT::default();
                unsafe {
                    GetCursorPos(&mut pt);
                }
                app.apply_interactive_resize(pt);
                return 0;
            }
            if app.dragging {
                let mut pt = POINT::default();
                unsafe {
                    GetCursorPos(&mut pt);
                }
                let dx = pt.x - app.drag_cursor.x;
                let dy = pt.y - app.drag_cursor.y;
                if !app.drag_moved && dx.abs() < 3 && dy.abs() < 3 {
                    return 0;
                }
                app.drag_moved = true;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        app.drag_origin.x + dx,
                        app.drag_origin.y + dy,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            return 0;
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if app.resizing != ResizeEdge::None {
                app.resizing = ResizeEdge::None;
                if msg == WM_LBUTTONUP {
                    unsafe {
                        ReleaseCapture();
                    }
                }
                app.save_window_placement();
                return 0;
            }
            if app.dragging {
                app.dragging = false;
                if msg == WM_LBUTTONUP {
                    unsafe {
                        ReleaseCapture();
                    }
                }
                if app.drag_moved {
                    let mut rc = RECT::default();
                    unsafe {
                        GetWindowRect(hwnd, &mut rc);
                    }
                    let (cx, cy) = clamp_to_monitor(rc.left, rc.top, rc.width(), rc.height());
                    if cx != rc.left || cy != rc.top {
                        unsafe {
                            SetWindowPos(
                                hwnd,
                                ptr::null_mut(),
                                cx,
                                cy,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                    app.save_window_placement();
                }
            }
            return 0;
        }
        WM_LBUTTONDBLCLK => {
            app.begin_refresh("manual");
            return 0;
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            let mut pt = POINT::default();
            unsafe {
                GetCursorPos(&mut pt);
            }
            app.show_context_menu(pt.x, pt.y);
            return 0;
        }
        WM_APP_TRAY => {
            let tray_event = (lparam as u32) & 0xFFFF;
            match tray_event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => app.show_widget(),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let mut pt = POINT::default();
                    unsafe {
                        GetCursorPos(&mut pt);
                    }
                    app.show_context_menu(pt.x, pt.y);
                }
                _ => {}
            }
            return 0;
        }
        WM_TIMER => {
            match wparam {
                TIMER_REFRESH => {
                    if now_unix_secs() >= app.next_refresh_utc {
                        app.begin_refresh("timer");
                    } else {
                        app.arm_dynamic_refresh_timer();
                    }
                }
                TIMER_NET_DEBOUNCE => {
                    unsafe {
                        KillTimer(hwnd, TIMER_NET_DEBOUNCE);
                    }
                    let recently_ok = app.failure_count == 0
                        && now_unix_secs() - app.last_successful_auto_refresh_utc
                            < AUTO_NET_COOLDOWN_SECS;
                    if !recently_ok {
                        app.begin_refresh("network");
                    }
                }
                TIMER_IDLE_TRIM => {
                    unsafe {
                        KillTimer(hwnd, TIMER_IDLE_TRIM);
                    }
                    if !app.refresh_in_flight {
                        set_eco_qos(true);
                        trim_working_set();
                    }
                }
                _ => {}
            }
            return 0;
        }
        WM_APP_PROGRESS => {
            if lparam != 0 {
                let (generation, text) = unsafe { *Box::from_raw(lparam as *mut (u32, String)) };
                if generation == app.refresh_generation && app.refresh_in_flight {
                    app.health = WidgetHealth::Syncing;
                    app.status_text = text;
                    app.apply_widget_sizing(true);
                }
            }
            return 0;
        }
        WM_APP_REFRESH_DONE => {
            if lparam != 0 {
                let res = unsafe { *Box::from_raw(lparam as *mut RefreshResult) };
                app.on_refresh_done(res);
            }
            return 0;
        }
        WM_APP_NET_CHANGE => {
            app.schedule_debounced_network_refresh();
            return 0;
        }
        WM_POWERBROADCAST => {
            if wparam == PBT_APMRESUMEAUTOMATIC || wparam == PBT_APMRESUMESUSPEND {
                app.schedule_debounced_network_refresh();
            }
            return 1;
        }
        WM_CLOSE => {
            if !app.exit_requested {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return 0;
            }
            unsafe {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_DESTROY => {
            app.save_window_placement();
            app.shutdown.store(true, Ordering::Relaxed);
            unsafe {
                KillTimer(hwnd, TIMER_REFRESH);
                KillTimer(hwnd, TIMER_NET_DEBOUNCE);
                KillTimer(hwnd, TIMER_IDLE_TRIM);
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {}
    }

    let _ = hiword(wparam);
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_tooltip_window(owner: HWND, hinst: crate::win32::HINSTANCE) -> HWND {
    let cls = to_wide("tooltips_class32");
    unsafe {
        let tt = CreateWindowExW(
            WS_EX_TOPMOST,
            cls.as_ptr(),
            ptr::null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            owner,
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        if tt.is_null() {
            return ptr::null_mut();
        }

        let mut empty = to_wide("");
        let ti = TOOLINFOW {
            cbSize: std::mem::size_of::<TOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: owner,
            uId: owner as usize,
            rect: RECT::default(),
            hinst,
            lpszText: empty.as_mut_ptr(),
            lParam: 0,
            lpReserved: ptr::null_mut(),
        };
        SendMessageW(tt, TTM_ADDTOOLW, 0, &ti as *const TOOLINFOW as LPARAM);
        SendMessageW(tt, TTM_SETMAXTIPWIDTH, 0, 460);
        SendMessageW(tt, TTM_SETDELAYTIME, TTDT_AUTOPOP, 12_000);
        SendMessageW(tt, TTM_SETDELAYTIME, TTDT_INITIAL, 350);
        SendMessageW(tt, TTM_SETDELAYTIME, TTDT_RESHOW, 200);
        tt
    }
}

fn update_tooltip_text(tt: HWND, owner: HWND, text: &str) {
    if tt.is_null() {
        return;
    }
    let mut wide = to_wide(text);
    let ti = TOOLINFOW {
        cbSize: std::mem::size_of::<TOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd: owner,
        uId: owner as usize,
        rect: RECT::default(),
        hinst: ptr::null_mut(),
        lpszText: wide.as_mut_ptr(),
        lParam: 0,
        lpReserved: ptr::null_mut(),
    };
    unsafe {
        SendMessageW(tt, TTM_UPDATETIPTEXTW, 0, &ti as *const TOOLINFOW as LPARAM);
    }
}

fn append_menu_item(hmenu: crate::win32::HMENU, id: usize, label: &str, checked: bool, enabled: bool) {
    let mut flags = MF_STRING;
    flags |= if checked { MF_CHECKED } else { MF_UNCHECKED };
    if !enabled {
        flags |= MF_GRAYED;
    }
    let w = to_wide(label);
    unsafe {
        AppendMenuW(hmenu, flags, id, w.as_ptr());
    }
}

fn get_primary_work_area() -> RECT {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            return mi.rcWork;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    }
}

fn get_work_area_for_rect(rc: RECT) -> RECT {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            return mi.rcWork;
        }
    }
    get_primary_work_area()
}

fn clamp_to_monitor(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let area = unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            mi.rcWork
        } else {
            get_primary_work_area()
        }
    };
    let max_x = (area.right - w).max(area.left);
    let max_y = (area.bottom - h).max(area.top);
    (x.clamp(area.left, max_x), y.clamp(area.top, max_y))
}

fn last_seen_text(prefix: &str, last: Option<i64>) -> String {
    match last {
        Some(ts) => format!("{prefix} {}", format_local_hhmm(ts)),
        None => prefix.to_string(),
    }
}

pub fn truncate_tray_tip(text: &str) -> String {
    const MAX_CHARS: usize = 127;
    if text.chars().count() <= MAX_CHARS {
        return text.to_string();
    }
    let mut out: String = text.chars().take(MAX_CHARS - 1).collect();
    out.push('…');
    out
}
