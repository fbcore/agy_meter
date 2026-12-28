# agy_meter

**English** | [한국어](README.ko.md)

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square)](#prerequisites)
[![Rust](https://img.shields.io/badge/Rust-2021%20%28eframe%2Fegui%29-CE422B?style=flat-square)](#building-from-source)
[![Release](https://img.shields.io/github/v/release/fbcore/agy_meter?style=flat-square&color=5B8DEF)](https://github.com/fbcore/agy_meter/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-4E9F78?style=flat-square)](LICENSE.md)

**`agy_meter`** is a lightweight, native **Rust** Windows desktop widget for tracking and managing **Google Antigravity (`agy` CLI)** quota usage over time.

It ships as a single standalone `.exe` built with `eframe`/`egui` and `rusqlite` — zero Python or browser runtime required — connects to `agy` through a **single persistent `agy acp` process**, records usage locally in SQLite, separates curves per account when you switch profiles, scales **Pro (100%) / Ultra 5x (500%) / Ultra 20x (2000%)** onto a unified axis, and visualizes your **5-hour limit band** alongside weekly remaining quota.

<p align="center">
  <img src="docs/screenshot.png" alt="agy_meter Windows desktop widget" width="560" />
</p>

---

## Key Features

- **Native Single-EXE Rust Architecture**
  Built in pure Rust (`eframe`/`egui` + `rusqlite` + `windows` Win32/COM APIs) with no external runtime dependencies, instant startup, and low memory overhead.
- **Single Persistent `agy acp` Process**
  Reuses one long-lived `agy acp` subprocess for `/usage` polling (~0.5s refresh, zero token cost) instead of spawning a new CLI process on every tick. Reuses a single saved session per account so conversation databases do not pile up.
- **Fast Zero-Spawn External Account Switch Detection**
  Monitors only the `LastWritten` metadata timestamp of the Windows Credential Manager entry (`gemini:antigravity-unified`) via `CredReadW` and the mtime of the 0-byte `~/.gemini/antigravity-unified-session` sentinel file every **2 seconds** (never reading credential contents). Debounces transitions cleanly, applies a 2-second grace period on atomic delete→write switches, preserves state on transient CLI errors, and immediately reflects the target account before `agy acp` finishes restarting.
- **Instant Windows Logon Autostart (Task Scheduler COM)**
  Registers a per-user `AtLogOn` scheduled task via native Win32 COM (`ITaskService`, no admin rights, zero delay, `PT0S` unlimited runtime, no PowerShell calls) to bypass Explorer's sequential `HKCU\Run` startup delay. Falls back to `HKCU\Run` only if blocked by policy.
- **Unified Weekly Axis (`100%` / `500%` / `2000%`) + 5-Hour Limit Band**
  Automatically scales **Pro (`1x` / `100%`)**, **Ultra (`5x` / `500%`)**, and **Ultra 20x (`20x` / `2000%`)** onto a comparable axis (with per-account manual override). Displays the active **5-hour quota window as a horizontal highlight band** behind the weekly curve — when the curve hits the dashed lower line (`5h limit`), the 5-hour bucket is exhausted.
- **Cumulative Multi-Account History, Burn Rate & ETA**
  Stores samples in local SQLite (`%LOCALAPPDATA%\agy_meter\usage.db`), breaks lines cleanly on account switches with distinct colors per account, and computes burn rate (`%/h`) and estimated exhaustion time relative to the scheduled reset.
- **Early / Unscheduled Google Reset Detection**
  Logs and highlights cases where Google restores quota more than 5 minutes before the scheduled reset time with a banner, chart marker, toast alert, and dedicated history tab.
- **Exhausted-to-Usable Recovery Alerts**
  Sends a Windows toast notification and displays a dismissible banner when a depleted (`0%`) or disabled bucket recovers and becomes usable again.
- **Low-Overhead Post-Reset Auto-Start (Warmup)**
  Evaluated strictly on regular poll ticks (no burst polling). When enabled, sends a single minimal `"ok"` prompt using the lowest-cost model in the group with an isolated empty `cwd`, `--include-default-customizations=false`, short session rotation, and automatic cancellation of any tool permission requests.
- **Minimalist Desktop UX & Localization**
  Frameless dark and light themes with monochrome vector icons, 8-way edge/corner resizing (only the graph area resizes), dynamic system tray quota-ring icon, always-on-top support (including Settings), single-instance Named Mutex/Pipe wake, and automatic **English / Korean** language sync (defaults to English on non-Korean systems).

---

## Prerequisites

- **Windows 10 / 11** (64-bit)
- [**Antigravity CLI (`agy`)**](https://antigravity.google) installed and available on `PATH`
- Initial sign-in completed once via `agy login`

---

## Quick Start

Download `agy_meter-v0.3.0-win64.zip` (~3.0 MB ZIP / single ~6.1 MB `.exe`) from [Releases](https://github.com/fbcore/agy_meter/releases/latest), extract it, and run **`agy_meter.exe`**.

Optional CLI flags:
- `agy_meter.exe --version` — Print version
- `agy_meter.exe --register-autostart` — Register immediate Windows logon autostart task
- `agy_meter.exe --remove-autostart` — Remove Windows logon autostart task and `HKCU\Run` entry

---

## Building from Source

Requires the Rust toolchain (`x86_64-pc-windows-msvc`) and MSVC build tools.

```powershell
# Run tests
cargo test

# Build optimized release binary
cargo build --release

# Stage dist/agy_meter and create distributable ZIP
powershell -ExecutionPolicy Bypass -File scripts\build_release.ps1
```

---

## Controls

| Action | Result |
| --- | --- |
| **Click title area** (account / badge) | Collapse to compact mini-bar |
| **Click mini-bar body** | Expand back to full widget |
| **Drag window** | Reposition (saved automatically) |
| **Drag any edge or corner** | Resize (only the chart area stretches) |
| **Click 5-Hour / Weekly card** | Toggle absolute ↔ remaining reset time |
| **Shift + Click Refresh** | One-off precise sync via `agy usage --json` |
| **Click `Auto` in footer** | Open **Auto-Start** settings tab |
| **Click early reset banner** | Open **Resets** history tab filtered to early resets |

---

## Data & Privacy

- All configuration, logs, and cumulative SQLite history stay strictly local in **`%LOCALAPPDATA%\agy_meter\`** (100% schema-compatible with earlier Python versions).
- No external telemetry or third-party servers are contacted — `agy_meter` only talks to your local `agy` CLI.
- When checking for account switches, `agy_meter` reads only the Windows Credential Manager `LastWritten` metadata field and the modification timestamp of `~/.gemini/antigravity-unified-session` — it **never reads or stores OAuth tokens**.

---

## License

Released under the [MIT License](LICENSE.md).
