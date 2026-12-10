use std::ptr;

use crate::config::{AppConfig, HeaderStyle, TextAlignment, WidgetDisplayMode};
use crate::profile::ProfileOptions;
use crate::render::create_font;
use crate::startup;
use crate::steam::{WinHttpTransport, lookup_app_name};
use crate::win32::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
    BST_CHECKED, BST_UNCHECKED, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, CBS_HASSTRINGS, COLOR_BTNFACE, CreateWindowExW, DefWindowProcW, DeleteObject,
    DestroyWindow, DispatchMessageW, EM_SETCUEBANNER, EN_CHANGE, ES_AUTOHSCROLL, ES_LEFT,
    ES_NUMBER, ES_PASSWORD, EnableWindow, FW_NORMAL, GetDpiForWindow, GetMessageW, GetModuleHandleW,
    GetMonitorInfoW, GetSysColor, GetSysColorBrush, GetWindowLongPtrW, GetWindowRect, HFONT,
    HICON, HWND, IDC_ARROW, IDCANCEL, IDYES, IsDialogMessageW, LPARAM, LRESULT, LoadCursorW,
    MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNOCANCEL, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MSG, MessageBoxW, MonitorFromPoint, POINT, PostMessageW, RECT, RegisterClassExW, SW_SHOW,
    SendMessageW, SetBkColor, SetFocus, SetForegroundWindow, SetTextColor, SetWindowLongPtrW,
    ShowWindow, SS_LEFT, TranslateMessage, UINT, UpdateWindow, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_GETTEXT, WM_GETTEXTLENGTH, WM_SETFONT, WM_SETTEXT,
    WNDCLASSEXW, WPARAM, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME,
    WS_GROUP, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL, hiword, loword, to_wide,
};

const WM_APP_LOOKUP_DONE: UINT = WM_APP + 101;

const ID_MODE_COMBO: i32 = 101;
const ID_HEADER_COMBO: i32 = 116;
const ID_ALIGN_COMBO: i32 = 119;
const ID_API_KEY_LABEL: i32 = 102;
const ID_API_KEY_EDIT: i32 = 103;
const ID_CLEAR_KEY_BTN: i32 = 104;
const ID_APPID_EDIT: i32 = 105;
const ID_LOOKUP_BTN: i32 = 106;
const ID_APPNAME_EDIT: i32 = 107;
const ID_LOOKUP_STATUS: i32 = 108;
const ID_INTERVAL_EDIT: i32 = 109;
const ID_OPACITY_EDIT: i32 = 110;
const ID_CHK_MINI: i32 = 117;
const ID_CHK_STATUS: i32 = 118;
const ID_CHK_COMMAS: i32 = 120;
const ID_CHK_TOPMOST: i32 = 111;
const ID_CHK_LOCK: i32 = 112;
const ID_CHK_STARTUP: i32 = 113;
const ID_CHK_RETAIL: i32 = 114;
const ID_CHK_REVENUE: i32 = 115;
const ID_BTN_SAVE: i32 = 1;
const ID_BTN_CANCEL: i32 = 2;

pub struct SettingsResult {
    pub new_api_key: Option<String>,
    pub clear_saved_api_key: bool,
    pub target_app_id: i32,
    pub app_name: String,
    pub poll_interval_minutes: i32,
    pub opacity_percent: i32,
    pub display_mode: WidgetDisplayMode,
    pub header_style: HeaderStyle,
    pub text_alignment: TextAlignment,
    pub use_thousands_separator: bool,
    pub show_status_line: bool,
    pub compact_mode: bool,
    pub always_on_top: bool,
    pub lock_position: bool,
    pub start_with_windows: bool,
    pub include_retail_key_activations: bool,
    pub show_net_revenue_usd: bool,
}

struct LookupPayload {
    seq: u32,
    app_id: i32,
    name: Option<String>,
}

struct DialogState {
    has_saved_key: bool,
    clear_saved_key: bool,
    lookup_seq: u32,
    accepted: bool,
    done: bool,
    result: Option<SettingsResult>,

    font_ui: HFONT,
    font_hint: HFONT,

    hwnd_mode: HWND,
    hwnd_header: HWND,
    hwnd_align: HWND,
    hwnd_api_label: HWND,
    hwnd_api_edit: HWND,
    hwnd_clear_btn: HWND,
    hwnd_appid: HWND,
    hwnd_lookup_btn: HWND,
    hwnd_appname: HWND,
    hwnd_lookup_status: HWND,
    hwnd_interval: HWND,
    hwnd_opacity: HWND,
    hwnd_chk_mini: HWND,
    hwnd_chk_status: HWND,
    hwnd_chk_commas: HWND,
    hwnd_chk_topmost: HWND,
    hwnd_chk_lock: HWND,
    hwnd_chk_startup: HWND,
    hwnd_chk_retail: HWND,
    hwnd_chk_revenue: HWND,
}

impl DialogState {
    fn selected_mode(&self) -> WidgetDisplayMode {
        let idx = unsafe { SendMessageW(self.hwnd_mode, CB_GETCURSEL, 0, 0) as i32 };
        WidgetDisplayMode::from_index(idx)
    }

    fn selected_header_style(&self) -> HeaderStyle {
        let idx = unsafe { SendMessageW(self.hwnd_header, CB_GETCURSEL, 0, 0) as i32 };
        HeaderStyle::from_index(idx)
    }

    fn selected_alignment(&self) -> TextAlignment {
        let idx = unsafe { SendMessageW(self.hwnd_align, CB_GETCURSEL, 0, 0) as i32 };
        TextAlignment::from_index(idx)
    }

    fn needs_financial(&self) -> bool {
        matches!(
            self.selected_mode(),
            WidgetDisplayMode::PlayersAndUnits | WidgetDisplayMode::UnitsOnly
        )
    }

    fn update_mode_controls(&self) {
        let needs_fin = self.needs_financial();
        let mini = is_checked(self.hwnd_chk_mini);
        let en_fin = if needs_fin { 1 } else { 0 };
        let en_full = if !mini { 1 } else { 0 };
        unsafe {
            EnableWindow(self.hwnd_header, en_full);
            EnableWindow(self.hwnd_chk_status, en_full);
            EnableWindow(self.hwnd_api_edit, en_fin);
            EnableWindow(self.hwnd_clear_btn, if needs_fin && self.has_saved_key { 1 } else { 0 });
            EnableWindow(self.hwnd_chk_retail, en_fin);
            EnableWindow(self.hwnd_chk_revenue, if needs_fin && !mini { 1 } else { 0 });
        }
        self.update_api_label();
    }

    fn update_api_label(&self) {
        let typed = !get_window_text(self.hwnd_api_edit).trim().is_empty();
        let label = if !self.needs_financial() {
            "Financial API key (not required in Players only mode)"
        } else if self.clear_saved_key && !typed {
            "Financial API key (saved key will be removed on Save)"
        } else if self.has_saved_key {
            "Financial API key (blank = keep saved key)"
        } else {
            "Financial API key (from Steamworks Financial API Group)"
        };
        set_window_text(self.hwnd_api_label, label);
    }

    fn start_lookup(&mut self, dlg: HWND) {
        let app_id = get_window_text(self.hwnd_appid)
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        if app_id <= 0 {
            set_window_text(self.hwnd_lookup_status, "Enter a Steam App ID greater than 0 first.");
            return;
        }
        self.lookup_seq = self.lookup_seq.wrapping_add(1);
        let seq = self.lookup_seq;
        unsafe {
            EnableWindow(self.hwnd_lookup_btn, 0);
        }
        set_window_text(self.hwnd_lookup_status, &format!("Looking up App ID {app_id}..."));

        let hwnd_raw = dlg as usize;
        std::thread::spawn(move || {
            let transport = WinHttpTransport::new();
            let name = lookup_app_name(&transport, app_id);
            let payload = Box::new(LookupPayload { seq, app_id, name });
            unsafe {
                PostMessageW(
                    hwnd_raw as HWND,
                    WM_APP_LOOKUP_DONE,
                    0,
                    Box::into_raw(payload) as LPARAM,
                );
            }
        });
    }

    fn try_save(&mut self, dlg: HWND) {
        let app_id = get_window_text(self.hwnd_appid)
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        if app_id <= 0 {
            show_msgbox(
                dlg,
                "Please enter a valid Steam App ID (greater than 0).",
                "Steam Financial Widget",
                MB_OK | MB_ICONWARNING,
            );
            unsafe {
                SetFocus(self.hwnd_appid);
            }
            return;
        }

        let typed_key = get_window_text(self.hwnd_api_edit).trim().to_string();
        let new_api_key = if typed_key.is_empty() { None } else { Some(typed_key) };
        let clear_saved_api_key = self.clear_saved_key && new_api_key.is_none();
        let mut display_mode = self.selected_mode();
        let needs_fin = matches!(
            display_mode,
            WidgetDisplayMode::PlayersAndUnits | WidgetDisplayMode::UnitsOnly
        );
        let has_effective_key = new_api_key.is_some() || (self.has_saved_key && !clear_saved_api_key);

        if needs_fin && !has_effective_key {
            let choice = show_msgbox(
                dlg,
                "No Steamworks Financial API key is configured.\n\nSwitch to 'Players only' mode (uses public Steam API without a key)?",
                "API Key Missing",
                MB_YESNOCANCEL | MB_ICONQUESTION,
            );
            if choice == IDCANCEL {
                return;
            }
            if choice == IDYES {
                display_mode = WidgetDisplayMode::PlayersOnly;
            }
        }

        let poll_interval_minutes = get_window_text(self.hwnd_interval)
            .trim()
            .parse::<i32>()
            .unwrap_or(5)
            .clamp(1, 1440);
        let opacity_percent = get_window_text(self.hwnd_opacity)
            .trim()
            .parse::<i32>()
            .unwrap_or(96)
            .clamp(40, 100);

        self.result = Some(SettingsResult {
            new_api_key,
            clear_saved_api_key,
            target_app_id: app_id,
            app_name: get_window_text(self.hwnd_appname).trim().to_string(),
            poll_interval_minutes,
            opacity_percent,
            display_mode,
            header_style: self.selected_header_style(),
            text_alignment: self.selected_alignment(),
            use_thousands_separator: is_checked(self.hwnd_chk_commas),
            show_status_line: is_checked(self.hwnd_chk_status),
            compact_mode: is_checked(self.hwnd_chk_mini),
            always_on_top: is_checked(self.hwnd_chk_topmost),
            lock_position: is_checked(self.hwnd_chk_lock),
            start_with_windows: is_checked(self.hwnd_chk_startup),
            include_retail_key_activations: is_checked(self.hwnd_chk_retail),
            show_net_revenue_usd: is_checked(self.hwnd_chk_revenue),
        });
        self.accepted = true;
        self.done = true;
        unsafe {
            DestroyWindow(dlg);
        }
    }
}

impl Drop for DialogState {
    fn drop(&mut self) {
        unsafe {
            if !self.font_ui.is_null() {
                DeleteObject(self.font_ui);
            }
            if !self.font_hint.is_null() {
                DeleteObject(self.font_hint);
            }
        }
    }
}

pub fn show_settings_dialog(
    owner: HWND,
    config: &AppConfig,
    profile: &ProfileOptions,
    app_icon: HICON,
) -> Option<SettingsResult> {
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    let class_name = to_wide("SteamFinancialWidgetSettingsDlg");

    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0,
            lpfnWndProc: Some(settings_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: app_icon,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW as *const u16),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: app_icon,
        };
        RegisterClassExW(&wc);
    }

    let dpi = unsafe {
        let d = if !owner.is_null() { GetDpiForWindow(owner) } else { 96 };
        if d == 0 { 96 } else { d }
    };
    let s = |v: i32| -> i32 { ((v as f64) * (dpi as f64) / 96.0).round() as i32 };

    let win_w = s(560);
    let win_h = s(565);

    // Center on monitor where owner/cursor lives
    let (x, y) = center_on_monitor(owner, win_w, win_h);
    let title = to_wide(&format!("Steam Financial Widget Settings{}", profile.display_suffix()));

    let dlg = unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            win_w,
            win_h,
            owner,
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if dlg.is_null() {
        return None;
    }

    let font_ui = create_font("Segoe UI", 9.0, FW_NORMAL, dpi);
    let font_hint = create_font("Segoe UI", 8.0, FW_NORMAL, dpi);

    let pad = s(18);
    let full_w = win_w - pad * 2 - s(16);
    let mut cy = s(14);

    // 1. Display Mode
    let lbl_mode = create_static(dlg, hinst, "Display mode", pad, cy, full_w, s(18), 0, font_ui);
    let _ = lbl_mode;
    cy += s(20);
    let hwnd_mode = create_control(
        dlg,
        hinst,
        "COMBOBOX",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST | CBS_HASSTRINGS,
        0,
        pad,
        cy,
        full_w,
        s(140),
        ID_MODE_COMBO,
        font_ui,
    );
    for item in [
        "Players + Net Units (Public + Financial API)",
        "Net Units only (Financial API)",
        "Players only (Public Steam API — no key required)",
    ] {
        let w = to_wide(item);
        unsafe {
            SendMessageW(hwnd_mode, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
    }
    unsafe {
        SendMessageW(hwnd_mode, CB_SETCURSEL, config.display_mode.as_index() as WPARAM, 0);
    }
    cy += s(32);

    // 1b. Header style + Alignment (side-by-side)
    let align_w = s(136);
    let header_gap = s(12);
    let header_w = full_w - align_w - header_gap;
    let align_x = pad + header_w + header_gap;

    let _ = create_static(dlg, hinst, "Header", pad, cy, header_w, s(18), 0, font_ui);
    let _ = create_static(dlg, hinst, "Alignment", align_x, cy, align_w, s(18), 0, font_ui);
    cy += s(20);
    let hwnd_header = create_control(
        dlg,
        hinst,
        "COMBOBOX",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST | CBS_HASSTRINGS,
        0,
        pad,
        cy,
        header_w,
        s(120),
        ID_HEADER_COMBO,
        font_ui,
    );
    for item in [
        "App name only (clean)",
        "App name + metric labels",
        "Hidden (numbers only)",
    ] {
        let w = to_wide(item);
        unsafe {
            SendMessageW(hwnd_header, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
    }
    unsafe {
        SendMessageW(hwnd_header, CB_SETCURSEL, config.header_style.as_index() as WPARAM, 0);
    }

    let hwnd_align = create_control(
        dlg,
        hinst,
        "COMBOBOX",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST | CBS_HASSTRINGS,
        0,
        align_x,
        cy,
        align_w,
        s(120),
        ID_ALIGN_COMBO,
        font_ui,
    );
    for item in ["Left", "Center", "Right"] {
        let w = to_wide(item);
        unsafe {
            SendMessageW(hwnd_align, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
    }
    unsafe {
        SendMessageW(hwnd_align, CB_SETCURSEL, config.text_alignment.as_index() as WPARAM, 0);
    }
    cy += s(32);

    // 2. Financial API Key + Clear button
    let hwnd_api_label = create_static(dlg, hinst, "Financial API key", pad, cy, full_w, s(18), ID_API_KEY_LABEL, font_ui);
    cy += s(20);
    let clear_w = s(74);
    let gap = s(8);
    let hwnd_api_edit = create_control(
        dlg,
        hinst,
        "EDIT",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_LEFT | ES_AUTOHSCROLL | ES_PASSWORD,
        WS_EX_CLIENTEDGE,
        pad,
        cy,
        full_w - clear_w - gap,
        s(24),
        ID_API_KEY_EDIT,
        font_ui,
    );
    let hwnd_clear_btn = create_control(
        dlg,
        hinst,
        "BUTTON",
        "Clear",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
        0,
        pad + full_w - clear_w,
        cy - s(1),
        clear_w,
        s(26),
        ID_CLEAR_KEY_BTN,
        font_ui,
    );
    cy += s(36);

    // 3. Steam App ID + Lookup + Display Name
    let appid_w = s(120);
    let lookup_w = s(74);
    let name_x = pad + appid_w + gap + lookup_w + s(12);
    let name_w = (pad + full_w) - name_x;

    let _ = create_static(dlg, hinst, "Steam App ID", pad, cy, appid_w, s(18), 0, font_ui);
    let _ = create_static(dlg, hinst, "Display name", name_x, cy, name_w, s(18), 0, font_ui);
    cy += s(20);

    let appid_initial = if config.target_app_id > 0 {
        config.target_app_id.to_string()
    } else {
        String::new()
    };
    let hwnd_appid = create_control(
        dlg,
        hinst,
        "EDIT",
        &appid_initial,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_LEFT | ES_AUTOHSCROLL | ES_NUMBER,
        WS_EX_CLIENTEDGE,
        pad,
        cy,
        appid_w,
        s(24),
        ID_APPID_EDIT,
        font_ui,
    );
    set_cue_banner(hwnd_appid, "e.g. 730");

    let hwnd_lookup_btn = create_control(
        dlg,
        hinst,
        "BUTTON",
        "Lookup",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
        0,
        pad + appid_w + gap,
        cy - s(1),
        lookup_w,
        s(26),
        ID_LOOKUP_BTN,
        font_ui,
    );
    let hwnd_appname = create_control(
        dlg,
        hinst,
        "EDIT",
        &config.app_name,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_LEFT | ES_AUTOHSCROLL,
        WS_EX_CLIENTEDGE,
        name_x,
        cy,
        name_w,
        s(24),
        ID_APPNAME_EDIT,
        font_ui,
    );
    set_cue_banner(hwnd_appname, "Optional (defaults to App <ID>)");
    cy += s(28);

    let hwnd_lookup_status = create_static(
        dlg,
        hinst,
        "Tip: Lookup fetches public Store titles; unreleased apps can enter a custom name.",
        pad,
        cy,
        full_w,
        s(18),
        ID_LOOKUP_STATUS,
        font_hint,
    );
    cy += s(28);

    // 4. Two-column options section
    let left_w = s(170);
    let right_x = pad + left_w + s(24);
    let right_w = (pad + full_w) - right_x;

    let _ = create_static(dlg, hinst, "Poll interval (minutes)", pad, cy, left_w, s(18), 0, font_ui);
    let hwnd_interval = create_control(
        dlg,
        hinst,
        "EDIT",
        &config.poll_interval_minutes.clamp(1, 1440).to_string(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_LEFT | ES_NUMBER,
        WS_EX_CLIENTEDGE,
        pad,
        cy + s(20),
        s(120),
        s(24),
        ID_INTERVAL_EDIT,
        font_ui,
    );

    let _ = create_static(dlg, hinst, "Opacity (40–100%)", pad, cy + s(56), left_w, s(18), 0, font_ui);
    let hwnd_opacity = create_control(
        dlg,
        hinst,
        "EDIT",
        &config.opacity_percent.clamp(40, 100).to_string(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_LEFT | ES_NUMBER,
        WS_EX_CLIENTEDGE,
        pad,
        cy + s(76),
        s(120),
        s(24),
        ID_OPACITY_EDIT,
        font_ui,
    );

    let chk_step = s(22);
    let hwnd_chk_mini = create_checkbox(dlg, hinst, "Mini mode (numbers only)", right_x, cy, right_w, s(20), ID_CHK_MINI, config.compact_mode, font_ui);
    let hwnd_chk_status = create_checkbox(dlg, hinst, "Show status line", right_x, cy + chk_step, right_w, s(20), ID_CHK_STATUS, config.show_status_line, font_ui);
    let hwnd_chk_commas = create_checkbox(dlg, hinst, "Use thousands separator (,)", right_x, cy + chk_step * 2, right_w, s(20), ID_CHK_COMMAS, config.use_thousands_separator, font_ui);
    let hwnd_chk_topmost = create_checkbox(dlg, hinst, "Always on top", right_x, cy + chk_step * 3, right_w, s(20), ID_CHK_TOPMOST, config.always_on_top, font_ui);
    let hwnd_chk_lock = create_checkbox(dlg, hinst, "Lock widget position", right_x, cy + chk_step * 4, right_w, s(20), ID_CHK_LOCK, config.lock_position, font_ui);
    let hwnd_chk_startup = create_checkbox(dlg, hinst, "Start with Windows", right_x, cy + chk_step * 5, right_w, s(20), ID_CHK_STARTUP, startup::is_enabled(profile), font_ui);
    let hwnd_chk_retail = create_checkbox(dlg, hinst, "Include retail key activations", right_x, cy + chk_step * 6, right_w, s(20), ID_CHK_RETAIL, config.include_retail_key_activations, font_ui);
    let hwnd_chk_revenue = create_checkbox(dlg, hinst, "Show net revenue (USD)", right_x, cy + chk_step * 7, right_w, s(20), ID_CHK_REVENUE, config.show_net_revenue_usd, font_ui);

    // 5. Save / Cancel buttons
    let btn_w = s(90);
    let btn_h = s(30);
    let btn_y = win_h - s(80);
    let cancel_x = pad + full_w - btn_w;
    let save_x = cancel_x - btn_w - s(8);

    let _ = create_control(
        dlg,
        hinst,
        "BUTTON",
        "Save",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_GROUP | BS_DEFPUSHBUTTON,
        0,
        save_x,
        btn_y,
        btn_w,
        btn_h,
        ID_BTN_SAVE,
        font_ui,
    );
    let _ = create_control(
        dlg,
        hinst,
        "BUTTON",
        "Cancel",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
        0,
        cancel_x,
        btn_y,
        btn_w,
        btn_h,
        ID_BTN_CANCEL,
        font_ui,
    );

    let state = Box::new(DialogState {
        has_saved_key: config.has_api_key(),
        clear_saved_key: false,
        lookup_seq: 0,
        accepted: false,
        done: false,
        result: None,
        font_ui,
        font_hint,
        hwnd_mode,
        hwnd_header,
        hwnd_align,
        hwnd_api_label,
        hwnd_api_edit,
        hwnd_clear_btn,
        hwnd_appid,
        hwnd_lookup_btn,
        hwnd_appname,
        hwnd_lookup_status,
        hwnd_interval,
        hwnd_opacity,
        hwnd_chk_mini,
        hwnd_chk_status,
        hwnd_chk_commas,
        hwnd_chk_topmost,
        hwnd_chk_lock,
        hwnd_chk_startup,
        hwnd_chk_retail,
        hwnd_chk_revenue,
    });

    state.update_mode_controls();
    let state_ptr = Box::into_raw(state);

    unsafe {
        SetWindowLongPtrW(dlg, crate::win32::GWLP_USERDATA, state_ptr as isize);
        if !owner.is_null() {
            EnableWindow(owner, 0);
        }
        ShowWindow(dlg, SW_SHOW);
        UpdateWindow(dlg);
        SetForegroundWindow(dlg);
        SetFocus(if config.target_app_id <= 0 { hwnd_appid } else { hwnd_api_edit });
    }

    // Modal dialog message loop
    let mut msg = MSG::default();
    unsafe {
        while !(*state_ptr).done && GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(dlg, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !owner.is_null() {
            EnableWindow(owner, 1);
            SetForegroundWindow(owner);
        }
        let mut boxed = Box::from_raw(state_ptr);
        if boxed.accepted { boxed.result.take() } else { None }
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, crate::win32::GWLP_USERDATA) as *mut DialogState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_COMMAND => {
            let id = loword(wparam) as i32;
            let code = hiword(wparam);
            match (id, code) {
                (ID_MODE_COMBO, CBN_SELCHANGE) | (ID_CHK_MINI, BN_CLICKED) => {
                    state.update_mode_controls();
                    return 0;
                }
                (ID_API_KEY_EDIT, EN_CHANGE) => {
                    if !get_window_text(state.hwnd_api_edit).trim().is_empty() && state.clear_saved_key {
                        state.clear_saved_key = false;
                        set_window_text(state.hwnd_clear_btn, "Clear");
                        state.update_api_label();
                    }
                    return 0;
                }
                (ID_CLEAR_KEY_BTN, BN_CLICKED) => {
                    set_window_text(state.hwnd_api_edit, "");
                    state.clear_saved_key = !state.clear_saved_key;
                    set_window_text(
                        state.hwnd_clear_btn,
                        if state.clear_saved_key { "Undo" } else { "Clear" },
                    );
                    state.update_api_label();
                    return 0;
                }
                (ID_LOOKUP_BTN, BN_CLICKED) => {
                    state.start_lookup(hwnd);
                    return 0;
                }
                (ID_BTN_SAVE, BN_CLICKED) => {
                    state.try_save(hwnd);
                    return 0;
                }
                (ID_BTN_CANCEL, BN_CLICKED) => {
                    state.done = true;
                    unsafe {
                        DestroyWindow(hwnd);
                    }
                    return 0;
                }
                _ => {}
            }
        }
        WM_APP_LOOKUP_DONE => {
            if lparam != 0 {
                let payload = unsafe { Box::from_raw(lparam as *mut LookupPayload) };
                if payload.seq == state.lookup_seq {
                    unsafe {
                        EnableWindow(state.hwnd_lookup_btn, 1);
                    }
                    if let Some(name) = payload.name {
                        set_window_text(state.hwnd_appname, &name);
                        set_window_text(state.hwnd_lookup_status, &format!("Found: {name}"));
                    } else {
                        set_window_text(
                            state.hwnd_lookup_status,
                            &format!(
                                "App {} not found on public Store (unreleased apps can type a custom name).",
                                payload.app_id
                            ),
                        );
                    }
                }
            }
            return 0;
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as crate::win32::HDC;
            let ctrl = lparam as HWND;
            unsafe {
                SetBkColor(hdc, GetSysColor(COLOR_BTNFACE));
                if ctrl == state.hwnd_lookup_status {
                    SetTextColor(hdc, crate::win32::rgb(100, 108, 118));
                }
                return GetSysColorBrush(COLOR_BTNFACE) as LRESULT;
            }
        }
        WM_CLOSE => {
            state.done = true;
            unsafe {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_DESTROY => {
            state.done = true;
            unsafe {
                SetWindowLongPtrW(hwnd, crate::win32::GWLP_USERDATA, 0);
            }
            return 0;
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[allow(clippy::too_many_arguments)]
fn create_control(
    parent: HWND,
    hinst: crate::win32::HINSTANCE,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: HFONT,
) -> HWND {
    let class_w = to_wide(class);
    let text_w = to_wide(text);
    unsafe {
        let ctrl = CreateWindowExW(
            ex_style,
            class_w.as_ptr(),
            text_w.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            parent,
            id as usize as crate::win32::HMENU,
            hinst,
            ptr::null_mut(),
        );
        if !ctrl.is_null() && !font.is_null() {
            SendMessageW(ctrl, WM_SETFONT, font as WPARAM, 1);
        }
        ctrl
    }
}

#[allow(clippy::too_many_arguments)]
fn create_static(
    parent: HWND,
    hinst: crate::win32::HINSTANCE,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: HFONT,
) -> HWND {
    create_control(
        parent,
        hinst,
        "STATIC",
        text,
        WS_CHILD | WS_VISIBLE | SS_LEFT,
        0,
        x,
        y,
        w,
        h,
        id,
        font,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_checkbox(
    parent: HWND,
    hinst: crate::win32::HINSTANCE,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    checked: bool,
    font: HFONT,
) -> HWND {
    let ctrl = create_control(
        parent,
        hinst,
        "BUTTON",
        text,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
        0,
        x,
        y,
        w,
        h,
        id,
        font,
    );
    unsafe {
        SendMessageW(
            ctrl,
            BM_SETCHECK,
            if checked { BST_CHECKED } else { BST_UNCHECKED },
            0,
        );
    }
    ctrl
}

fn is_checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, 0, 0) as usize == BST_CHECKED }
}

fn set_window_text(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    unsafe {
        SendMessageW(hwnd, WM_SETTEXT, 0, w.as_ptr() as LPARAM);
    }
}

fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = SendMessageW(hwnd, WM_GETTEXTLENGTH, 0, 0);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = SendMessageW(hwnd, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as LPARAM);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn set_cue_banner(hwnd: HWND, hint: &str) {
    let w = to_wide(hint);
    unsafe {
        SendMessageW(hwnd, EM_SETCUEBANNER, 1, w.as_ptr() as LPARAM);
    }
}

fn show_msgbox(owner: HWND, text: &str, caption: &str, flags: UINT) -> i32 {
    let t = to_wide(text);
    let c = to_wide(caption);
    unsafe { MessageBoxW(owner, t.as_ptr(), c.as_ptr(), flags) }
}

fn center_on_monitor(owner: HWND, w: i32, h: i32) -> (i32, i32) {
    let pt = if !owner.is_null() {
        let mut rc = RECT::default();
        unsafe {
            GetWindowRect(owner, &mut rc);
        }
        POINT {
            x: (rc.left + rc.right) / 2,
            y: (rc.top + rc.bottom) / 2,
        }
    } else {
        POINT::default()
    };

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let work = mi.rcWork;
            let x = work.left + (work.width() - w) / 2;
            let y = work.top + (work.height() - h) / 2;
            return (x.max(work.left), y.max(work.top));
        }
    }
    (200, 150)
}
