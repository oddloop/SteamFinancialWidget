# Steam Financial Widget

[한국어 README](README.ko.md)

> Unofficial third-party open-source utility for Steamworks developers. Not affiliated with Valve Corporation.

An ultra-lightweight, standalone native Windows 10/11 floating desktop widget for monitoring your Steam game's **live concurrent players (CCU)** and **net units sold** directly on your desktop — without keeping a Steamworks browser tab open.

Written in **Pure Rust + Win32 FFI + WinHTTP** with **zero external crates** and **zero runtime installations** (~313 KB standalone `.exe`, `< 1 MB` idle working set, `0.00%` idle CPU).

![Steam Financial Widget Preview](assets/preview.png)

---

## Download

Grab the latest standalone `SteamFinancialWidget.exe` (Windows x64) from [GitHub Releases](https://github.com/oddloop/SteamFinancialWidget/releases/latest) — no installer or runtime required.

---

## Features

- **Zero-dependency native footprint**: Single **~313 KB** standalone executable. No .NET Runtime, no WebView2, no Electron, no GDI+/Direct2D bloat, and zero third-party Rust crates. Calls Windows built-in `winhttp.dll` (TLS 1.3 + HTTP/2 + system proxy), `crypt32.dll` (DPAPI), `gdi32.dll` + `UpdateLayeredWindow` (ClearType 32-bit DIB + Apple-style continuous squircle curvature), and `shell32.dll` (system tray) directly.
- **Idle power & memory efficiency**: Dynamic refresh timer (no 1-second polling loop), scoped background worker threads (zero idle worker threads), automatic Windows EcoQoS + idle working-set trimming, and debounced sleep/resume & network-change recovery.
- **Minimalism, Mini mode & free scaling**:
  - Toggle **Mini mode (numbers only)** from the top of the right-click menu or Settings for a borderless numeric badge (full details stay available on hover).
  - Drag any edge or corner to proportionally resize the widget (**50%–300%**, remembered independently for Standard and Mini modes) with continuous Apple squircle curvature preserved even at minimum scale.
  - Choose header density: **App name only** (clean default), **App name + metric labels**, or **Hidden (numbers only)**.
  - Choose text/number alignment (**Left**, **Center**, or **Right** — default `Right`) and toggle **thousands separator (`,`)** (`12,340` vs `12340`).
  - Clean text-only status footer (`updated HH:mm` when healthy; automatically switches to subtly tinted text like `syncing...`, `sales err`, or `offline` on issues; can also be hidden).
- **3 display modes**:
  - **Players + Net Units** — live CCU (`GetNumberOfCurrentPlayers`) + cumulative net units (`IPartnerFinancialsService`)
  - **Net Units only** — Steamworks financial data only
  - **Players only** — uses the public Steam Web API (**no Financial API key required**, great for trying the widget immediately on any AppID)
- **Fast incremental sync**: Uses `GetChangedDatesForPartner` + `GetDetailedSales` with `highwatermark` pagination, **HTTP/2 & Keep-Alive session reuse** for multi-day catch-up syncs, automatic `429` (`Retry-After`) / transient `5xx` backoff retries, and per-source error isolation.
- **Rich hover & tray tooltips**: Hover the widget to see **Today (UTC) delta**, **7-day delta**, **latest recorded day**, optional **Net Revenue (USD)** (off by default for safe streaming/screen sharing), and full readable error diagnostics.
- **Encrypted local key storage**: Your Steamworks Financial API key is encrypted at rest using **Windows DPAPI** (`CryptProtectData`, scoped to the current Windows user) and automatically redacted from all error messages and state files.
- **Steam Store name lookup**: Enter an AppID in Settings and click **Lookup** to auto-fill the public Store title (unreleased/private games can enter any custom name).
- **Multi-game support via profiles**: Run multiple widgets side by side using `--profile <name>`.

---

## What It Counts

When using `IPartnerFinancialsService` (`GetDetailedSales`), the widget matches records where `primary_appid` or `appid` equals your configured AppID and `line_item_type` is `Package`:

- **`package_sale_type = Steam`**: Sums `net_units_sold` (refunds are excluded; falls back to `gross_units_sold - gross_units_returned` if needed) and exact-cent `net_sales_usd` (shown only if **Show net revenue (USD)** is enabled).
- **`package_sale_type = Retail`**: Off by default. Enable **Include retail key activations** in Settings to include `gross_units_activated`.

---

## Getting a Steamworks Financial API Key

Standard Steam Web API keys cannot access financial data.

1. In **Steamworks Admin → Users & Permissions → Manage Groups**, create or select a group with **View Financial Info** permission.
2. Generate a **Financial Web API Key** for that group (and check your IP whitelist if enabled).
3. Launch `SteamFinancialWidget.exe` → right-click → **Settings...** → paste the key and enter your **App ID**.

> Your key is never written to source code or plaintext files. It is encrypted with Windows DPAPI inside `%LOCALAPPDATA%\SteamFinancialWidget\config.json`.

---

## Usage Tips

- **Left-drag**: Move the widget anywhere on screen, or drag any edge/corner to scale smoothly (**50%–300%**, saved separately for Standard and Mini modes; disable both via right-click → **Lock position**).
- **Double-click**: Refresh immediately.
- **Right-click**: Quick toggles at the top (**Mini mode**, **Always on top**, **Lock position**, **Start with Windows**), followed by **Refresh now**, **Hide/Show widget**, **Copy summary**, **Open Steam Store page**, **Settings...**, and **Exit**.
- **Multiple games**:
  ```powershell
  .\SteamFinancialWidget.exe --profile game2
  ```
  Each profile keeps its own position, scale, AppID, cache, and optional startup entry under `%LOCALAPPDATA%\SteamFinancialWidget\profiles\<name>\`.

---

## Build & Test

Requires **Windows 10/11**, **Rust (MSVC toolchain)**, and **Windows 10/11 SDK** (`rc.exe` via Visual Studio Build Tools). Zero crates are downloaded.

```powershell
# Run unit tests + build optimized release EXE
.\build.ps1 -Test

# Or directly with Cargo
cargo test
cargo build --release
```

Output: `target\release\SteamFinancialWidget.exe`.

---

## License

[MIT](LICENSE)
