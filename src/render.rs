use std::ffi::c_void;
use std::ptr;

use crate::config::{TextAlignment, WidgetDisplayMode};
use crate::win32::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, COLORREF, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection,
    CreateFontIndirectW, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_TOP, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, GdiFlush, GetDC, GetTextMetricsW,
    HDC, HFONT, HWND, LOGFONTW, OUT_DEFAULT_PRECIS, POINT, RECT, ReleaseDC, SIZE, SelectObject,
    SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT, ULW_ALPHA, UpdateLayeredWindow,
    copy_wide_into, rgb, to_wide,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetHealth {
    Unconfigured,
    Syncing,
    Healthy,
    Degraded,
    Error,
}

pub const SURFACE_RGB: (u8, u8, u8) = (18, 20, 24);
pub const BORDER_RGB: (u8, u8, u8) = (55, 70, 88);
pub const TITLE_COLOR: COLORREF = rgb(155, 164, 178);
pub const VALUE_COLOR: COLORREF = rgb(255, 255, 255);
pub const SLASH_COLOR: COLORREF = rgb(91, 101, 116);
pub const REVENUE_COLOR: COLORREF = rgb(110, 231, 183);
pub const STATUS_NORMAL_COLOR: COLORREF = rgb(132, 142, 156);
pub const STATUS_SYNC_COLOR: COLORREF = rgb(125, 185, 224);
pub const STATUS_WARN_COLOR: COLORREF = rgb(217, 168, 92);
pub const STATUS_ERR_COLOR: COLORREF = rgb(224, 122, 122);

/// Apple continuous corner (superellipse / squircle) exponent.
/// Because a superellipse pulls the 45° diagonal inward less than a circular arc of the same `r`,
/// pairing `p = 3.6` with a wider transition radius reproduces Apple's G2 continuous shoulder cleanly
/// at both standard and small widget sizes.
const SQUIRCLE_EXPONENT: f32 = 3.6;

pub struct FontSet {
    pub window_dpi: u32,
    pub dpi: u32,
    pub compact: bool,
    pub title: HFONT,
    pub value: HFONT,
    pub revenue: HFONT,
    pub status: HFONT,
}

impl FontSet {
    pub fn new(window_dpi: u32, compact: bool, scale_percent: i32) -> Self {
        let window_dpi = window_dpi.max(96);
        let scale_percent = scale_percent.clamp(50, 300);
        let eff_dpi = (((window_dpi as f64) * (scale_percent as f64) / 100.0).round() as u32).max(48);
        let (t_pt, v_pt, r_pt, s_pt) = if compact {
            (7.0, 16.0, 8.0, 7.0)
        } else {
            (8.0, 24.0, 9.5, 8.0)
        };
        Self {
            window_dpi,
            dpi: eff_dpi,
            compact,
            title: create_font("Segoe UI", t_pt, FW_BOLD, eff_dpi),
            value: create_font("Segoe UI Semibold", v_pt, FW_BOLD, eff_dpi),
            revenue: create_font("Segoe UI Semibold", r_pt, FW_SEMIBOLD, eff_dpi),
            status: create_font("Segoe UI", s_pt, FW_NORMAL, eff_dpi),
        }
    }

    pub fn scale(&self, logical_px: i32) -> i32 {
        (((logical_px as f64) * (self.dpi as f64) / 96.0).round() as i32).max(1)
    }

    pub fn scale_physical(&self, logical_px: i32) -> i32 {
        (((logical_px as f64) * (self.window_dpi as f64) / 96.0).round() as i32).max(1)
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            if !self.title.is_null() {
                DeleteObject(self.title);
            }
            if !self.value.is_null() {
                DeleteObject(self.value);
            }
            if !self.revenue.is_null() {
                DeleteObject(self.revenue);
            }
            if !self.status.is_null() {
                DeleteObject(self.status);
            }
        }
    }
}

pub fn create_font(face: &str, pt_size: f64, weight: i32, dpi: u32) -> HFONT {
    let height = -((pt_size * (dpi as f64) / 72.0).round() as i32);
    let mut lf = LOGFONTW {
        lfHeight: height,
        lfWidth: 0,
        lfEscapement: 0,
        lfOrientation: 0,
        lfWeight: weight,
        lfItalic: 0,
        lfUnderline: 0,
        lfStrikeOut: 0,
        lfCharSet: DEFAULT_CHARSET,
        lfOutPrecision: OUT_DEFAULT_PRECIS,
        lfClipPrecision: CLIP_DEFAULT_PRECIS,
        lfQuality: CLEARTYPE_QUALITY,
        lfPitchAndFamily: DEFAULT_PITCH,
        lfFaceName: [0u16; 32],
    };
    copy_wide_into(&mut lf.lfFaceName, face);
    unsafe { CreateFontIndirectW(&lf) }
}

pub struct CardView<'a> {
    pub title: Option<&'a str>,
    pub display_mode: WidgetDisplayMode,
    pub alignment: TextAlignment,
    pub players_text: &'a str,
    pub sales_text: &'a str,
    pub revenue_text: Option<&'a str>,
    pub status_text: Option<&'a str>,
    pub health: WidgetHealth,
}

struct RowMetrics {
    pad_x: i32,
    pad_y: i32,
    title_h: i32,
    hero_size: SIZE,
    hero_cap_top_offset: i32,
    hero_optical_h: i32,
    rev_w: i32,
    rev_h: i32,
    status_h: i32,
}

fn measure_font_metrics(hdc: HDC, font: HFONT) -> TEXTMETRICW {
    let mut tm = TEXTMETRICW::default();
    unsafe {
        let old = SelectObject(hdc, font);
        GetTextMetricsW(hdc, &mut tm);
        SelectObject(hdc, old);
    }
    tm
}

fn compute_metrics(hdc: HDC, fonts: &FontSet, view: &CardView<'_>) -> RowMetrics {
    let pad_x = fonts.scale(if fonts.compact { 12 } else { 13 });
    let pad_y = fonts.scale(if fonts.compact { 12 } else { 9 });

    let title_h = if view.title.is_some() {
        let pad = fonts.scale(4);
        let floor = fonts.scale(18);
        (measure_text(hdc, fonts.title, "STEAM APP").cy + pad).max(floor)
    } else {
        0
    };

    let hero_size = match view.display_mode {
        WidgetDisplayMode::PlayersOnly => measure_text(hdc, fonts.value, view.players_text),
        WidgetDisplayMode::UnitsOnly => measure_text(hdc, fonts.value, view.sales_text),
        WidgetDisplayMode::PlayersAndUnits => {
            let p = measure_text(hdc, fonts.value, view.players_text);
            let s = measure_text(hdc, fonts.value, " / ");
            let u = measure_text(hdc, fonts.value, view.sales_text);
            SIZE {
                cx: p.cx + s.cx + u.cx,
                cy: p.cy.max(u.cy),
            }
        }
    };

    let tm = measure_font_metrics(hdc, fonts.value);
    let cap_h = (tm.tmAscent - tm.tmInternalLeading).max(1);
    let visual_cap_h = ((tm.tmAscent as f64) * 0.72).round() as i32;
    let visual_top_offset = (tm.tmAscent - visual_cap_h).max(tm.tmInternalLeading);
    let comma_tail = fonts.scale(1);
    let hero_optical_h = if fonts.compact {
        (visual_cap_h + comma_tail).max(cap_h.min(hero_size.cy))
    } else {
        hero_size.cy
    };

    let (rev_w, rev_h) = if let Some(rev) = view.revenue_text {
        let sz = measure_text(hdc, fonts.revenue, rev);
        (sz.cx, (sz.cy + fonts.scale(2)).max(fonts.scale(18)))
    } else {
        (0, 0)
    };

    let status_h = if view.status_text.is_some() {
        let pad = fonts.scale(4);
        let floor = fonts.scale(18);
        (measure_text(hdc, fonts.status, "updated 00:00").cy + pad).max(floor)
    } else {
        0
    };

    RowMetrics {
        pad_x,
        pad_y,
        title_h,
        hero_size,
        hero_cap_top_offset: visual_top_offset,
        hero_optical_h,
        rev_w,
        rev_h,
        status_h,
    }
}

pub fn measure_card_size(hdc: HDC, fonts: &FontSet, view: &CardView<'_>) -> SIZE {
    let m = compute_metrics(hdc, fonts, view);

    let title_w = view
        .title
        .map(|t| measure_text(hdc, fonts.title, t).cx)
        .unwrap_or(0);
    let status_w = view
        .status_text
        .map(|s| measure_text(hdc, fonts.status, s).cx)
        .unwrap_or(0);

    if fonts.compact {
        let w = (m.hero_size.cx + m.pad_x * 2).max(fonts.scale(48));
        let h = m.hero_optical_h + m.pad_y * 2;
        return SIZE { cx: w, cy: h };
    }

    let min_w = if view.title.is_some() || view.status_text.is_some() {
        fonts.scale(164)
    } else {
        fonts.scale(124)
    };

    let content_w = m.hero_size.cx.max(title_w).max(status_w).max(m.rev_w);
    let w = (content_w + m.pad_x * 2 + fonts.scale(4)).max(min_w);
    let h = m.title_h + m.hero_size.cy + m.rev_h + m.status_h + m.pad_y * 2 + fonts.scale(2);
    SIZE { cx: w, cy: h }
}

/// Renders the card into a 32-bit premultiplied BGRA DIB with Apple continuous (squircle)
/// corner alpha masking and presents it atomically via `UpdateLayeredWindow`.
pub fn present_layered_card(
    hwnd: HWND,
    pos: POINT,
    width: i32,
    height: i32,
    alpha: u8,
    fonts: &FontSet,
    view: &CardView<'_>,
) {
    if hwnd.is_null() || width <= 0 || height <= 0 {
        return;
    }

    unsafe {
        let screen_dc = GetDC(ptr::null_mut());
        if screen_dc.is_null() {
            return;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(ptr::null_mut(), screen_dc);
            return;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            bmiColors: [0],
        };

        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, ptr::null_mut(), 0);
        if hbmp.is_null() || bits_ptr.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
            return;
        }

        let old_bmp = SelectObject(mem_dc, hbmp);
        let pixel_count = (width as usize) * (height as usize);
        let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, pixel_count);

        let bg_pixel = pack_bgra(SURFACE_RGB.0, SURFACE_RGB.1, SURFACE_RGB.2, 255);
        pixels.fill(bg_pixel);

        SetBkMode(mem_dc, TRANSPARENT);
        let m = compute_metrics(mem_dc, fonts, view);
        let inner_left = m.pad_x;
        let inner_right = (width - m.pad_x).max(inner_left);

        let align_flag = match view.alignment {
            TextAlignment::Left => DT_LEFT,
            TextAlignment::Center => DT_CENTER,
            TextAlignment::Right => DT_RIGHT,
        };

        // 1. Optional Title row
        if let Some(title) = view.title {
            let title_rect = RECT {
                left: inner_left,
                top: m.pad_y,
                right: inner_right,
                bottom: m.pad_y + m.title_h,
            };
            draw_text_line(
                mem_dc,
                fonts.title,
                TITLE_COLOR,
                title,
                title_rect,
                align_flag | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }

        // 2. Hero numeric value row
        let (value_top, value_bottom, v_align_flag) = if fonts.compact {
            let optical_top = ((height - m.hero_optical_h) / 2) - m.hero_cap_top_offset;
            (optical_top, optical_top + m.hero_size.cy, DT_TOP)
        } else {
            let t = m.pad_y + m.title_h;
            let b = (height - m.pad_y - m.status_h - m.rev_h).max(t);
            (t, b, DT_VCENTER)
        };
        let value_rect = RECT {
            left: inner_left,
            top: value_top,
            right: inner_right,
            bottom: value_bottom,
        };
        match view.display_mode {
            WidgetDisplayMode::PlayersOnly => {
                draw_text_line(
                    mem_dc,
                    fonts.value,
                    VALUE_COLOR,
                    view.players_text,
                    value_rect,
                    align_flag | v_align_flag | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            WidgetDisplayMode::UnitsOnly => {
                draw_text_line(
                    mem_dc,
                    fonts.value,
                    VALUE_COLOR,
                    view.sales_text,
                    value_rect,
                    align_flag | v_align_flag | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            WidgetDisplayMode::PlayersAndUnits => {
                let players_w = measure_text(mem_dc, fonts.value, view.players_text).cx;
                let slash_w = measure_text(mem_dc, fonts.value, " / ").cx;
                let sales_w = measure_text(mem_dc, fonts.value, view.sales_text).cx;
                let total_w = players_w + slash_w + sales_w;
                let avail_w = (inner_right - inner_left).max(0);

                let start_x = match view.alignment {
                    TextAlignment::Left => inner_left,
                    TextAlignment::Center => inner_left + ((avail_w - total_w) / 2).max(0),
                    TextAlignment::Right => (inner_right - total_w).max(inner_left),
                };

                let players_rect = RECT {
                    left: start_x,
                    top: value_top,
                    right: (start_x + players_w).min(inner_right),
                    bottom: value_bottom,
                };
                let slash_rect = RECT {
                    left: players_rect.right,
                    top: value_top,
                    right: (players_rect.right + slash_w).min(inner_right),
                    bottom: value_bottom,
                };
                let sales_rect = RECT {
                    left: slash_rect.right,
                    top: value_top,
                    right: (slash_rect.right + sales_w).min(inner_right),
                    bottom: value_bottom,
                };

                draw_text_line(
                    mem_dc,
                    fonts.value,
                    VALUE_COLOR,
                    view.players_text,
                    players_rect,
                    DT_LEFT | v_align_flag | DT_SINGLELINE | DT_NOPREFIX,
                );
                draw_text_line(
                    mem_dc,
                    fonts.value,
                    SLASH_COLOR,
                    " / ",
                    slash_rect,
                    DT_CENTER | v_align_flag | DT_SINGLELINE | DT_NOPREFIX,
                );
                draw_text_line(
                    mem_dc,
                    fonts.value,
                    VALUE_COLOR,
                    view.sales_text,
                    sales_rect,
                    DT_LEFT | v_align_flag | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
        }

        // 3. Optional Net Revenue USD row
        if let Some(rev) = view.revenue_text {
            let rev_rect = RECT {
                left: inner_left,
                top: height - m.pad_y - m.status_h - m.rev_h,
                right: inner_right,
                bottom: height - m.pad_y - m.status_h,
            };
            draw_text_line(
                mem_dc,
                fonts.revenue,
                REVENUE_COLOR,
                rev,
                rev_rect,
                align_flag | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }

        // 4. Optional Status row
        if let Some(status_text) = view.status_text {
            let status_top = (height - m.pad_y - m.status_h).max(m.pad_y);
            let status_bottom = height - m.pad_y;
            let status_rect = RECT {
                left: inner_left,
                top: status_top,
                right: inner_right,
                bottom: status_bottom,
            };
            draw_text_line(
                mem_dc,
                fonts.status,
                status_text_color(view.health),
                status_text,
                status_rect,
                align_flag | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }

        GdiFlush();

        // GDI DrawTextW clears the alpha byte on drawn pixels; restore solid opaque alpha inside the card
        // so ClearType text remains 100% sharp before applying the Apple squircle outer alpha mask.
        for px in pixels.iter_mut() {
            *px |= 0xFF00_0000;
        }

        // Apply Apple continuous-curvature (squircle) mask + optional border (borderless in Mini mode).
        // Enforce a physical minimum radius floor so the continuous curve stays distinct even when scaled down.
        let corner_r = if fonts.compact {
            let target = (fonts.scale(16) as f32).max(fonts.scale_physical(12) as f32);
            target.min((height as f32) * 0.48).min((width as f32) * 0.42)
        } else {
            let target = (fonts.scale(18) as f32).max(fonts.scale_physical(14) as f32);
            target.min((height as f32) * 0.36).min((width as f32) * 0.30)
        };
        let border_stroke = if fonts.compact {
            0.0
        } else {
            ((fonts.window_dpi as f32) / 96.0).round().max(1.0)
        };
        apply_squircle_alpha_and_border(
            pixels,
            width,
            height,
            corner_r,
            border_stroke,
            BORDER_RGB,
        );

        let size = SIZE {
            cx: width,
            cy: height,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA,
        };

        UpdateLayeredWindow(
            hwnd,
            screen_dc,
            &pos,
            &size,
            mem_dc,
            &src_pt,
            0,
            &blend,
            ULW_ALPHA,
        );

        SelectObject(mem_dc, old_bmp);
        DeleteObject(hbmp);
        DeleteDC(mem_dc);
        ReleaseDC(ptr::null_mut(), screen_dc);
    }
}

fn status_text_color(health: WidgetHealth) -> COLORREF {
    match health {
        WidgetHealth::Healthy | WidgetHealth::Unconfigured => STATUS_NORMAL_COLOR,
        WidgetHealth::Syncing => STATUS_SYNC_COLOR,
        WidgetHealth::Degraded => STATUS_WARN_COLOR,
        WidgetHealth::Error => STATUS_ERR_COLOR,
    }
}

fn measure_text(hdc: HDC, font: HFONT, text: &str) -> SIZE {
    if text.is_empty() {
        return SIZE::default();
    }
    let wide = to_wide(text);
    let mut rc = RECT::default();
    unsafe {
        let old = SelectObject(hdc, font);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            (wide.len() - 1) as i32,
            &mut rc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
    SIZE {
        cx: rc.width(),
        cy: rc.height(),
    }
}

fn draw_text_line(hdc: HDC, font: HFONT, color: COLORREF, text: &str, mut rc: RECT, flags: u32) {
    if text.is_empty() || rc.width() <= 0 || rc.height() <= 0 {
        return;
    }
    let wide = to_wide(text);
    unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        DrawTextW(hdc, wide.as_ptr(), (wide.len() - 1) as i32, &mut rc, flags);
        SelectObject(hdc, old);
    }
}

#[inline]
fn pack_bgra(r: u8, g: u8, b: u8, a: u8) -> u32 {
    (b as u32) | ((g as u32) << 8) | ((r as u32) << 16) | ((a as u32) << 24)
}

/// First-order Euclidean signed distance to an Apple-style continuous rounded rectangle (superellipse corner).
#[inline]
fn squircle_sd(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = (px - bx).max(0.0);
    let qy = (py - by).max(0.0);
    if qx > 0.0 && qy > 0.0 {
        let p = SQUIRCLE_EXPONENT;
        let g = (qx.powf(p) + qy.powf(p)).powf(1.0 / p);
        if g <= 1e-6 {
            return -r;
        }
        let gx = (qx / g).powf(p - 1.0);
        let gy = (qy / g).powf(p - 1.0);
        let grad_len = (gx * gx + gy * gy).sqrt().max(1e-6);
        (g - r) / grad_len
    } else {
        (px - bx).max(py - by) - r
    }
}

fn apply_squircle_alpha_and_border(
    pixels: &mut [u32],
    w: i32,
    h: i32,
    radius: f32,
    stroke: f32,
    border_rgb: (u8, u8, u8),
) {
    let hw = (w as f32) * 0.5;
    let hh = (h as f32) * 0.5;
    let r = radius.min(hw).min(hh).max(1.0);
    let bx = (hw - r).max(0.0);
    let by = (hh - r).max(0.0);
    let margin = (r + stroke + 3.0).ceil() as i32;

    for y in 0..h {
        let on_v_band = y < margin || y >= h - margin;
        let py = ((y as f32 + 0.5) - hh).abs();
        for x in 0..w {
            if !on_v_band && x >= margin && x < w - margin {
                continue;
            }
            let px = ((x as f32 + 0.5) - hw).abs();
            let sd = squircle_sd(px, py, bx, by, r);

            // Outside the squircle shape
            let fill_alpha = (0.5 - sd).clamp(0.0, 1.0);
            let idx = (y as usize) * (w as usize) + (x as usize);
            if fill_alpha <= 0.001 {
                pixels[idx] = 0;
                continue;
            }

            let dst = pixels[idx];
            let mut db = (dst & 0xFF) as f32;
            let mut dg = ((dst >> 8) & 0xFF) as f32;
            let mut dr = ((dst >> 16) & 0xFF) as f32;

            // Blend uniform-thickness border cleanly along the inner rim of the squircle
            if stroke > 0.0 {
                let inner_cov = (0.5 - (sd + stroke)).clamp(0.0, 1.0);
                let border_mix = (1.0 - inner_cov).clamp(0.0, 1.0);
                if border_mix > 0.001 {
                    let inv = 1.0 - border_mix;
                    dr = (border_rgb.0 as f32) * border_mix + dr * inv;
                    dg = (border_rgb.1 as f32) * border_mix + dg * inv;
                    db = (border_rgb.2 as f32) * border_mix + db * inv;
                }
            }

            // Premultiply RGB by alpha as required by AC_SRC_ALPHA / UpdateLayeredWindow
            if fill_alpha >= 0.999 {
                pixels[idx] = pack_bgra(
                    dr.round().clamp(0.0, 255.0) as u8,
                    dg.round().clamp(0.0, 255.0) as u8,
                    db.round().clamp(0.0, 255.0) as u8,
                    255,
                );
            } else {
                let a_u8 = (fill_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                let a_f = (a_u8 as f32) / 255.0;
                let pr = (dr * a_f).round().clamp(0.0, a_u8 as f32) as u8;
                let pg = (dg * a_f).round().clamp(0.0, a_u8 as f32) as u8;
                let pb = (db * a_f).round().clamp(0.0, a_u8 as f32) as u8;
                pixels[idx] = pack_bgra(pr, pg, pb, a_u8);
            }
        }
    }
}
