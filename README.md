# agy_meter

**English** | [한국어](README.ko.md)

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square)](#prerequisites)
[![Python](https://img.shields.io/badge/Python-3.11%2B-3776AB?style=flat-square)](#quick-start)
[![License: MIT](https://img.shields.io/badge/License-MIT-4E9F78?style=flat-square)](LICENSE.md)

**`agy_meter`** is a lightweight, minimalist Windows desktop widget for tracking and managing **Google Antigravity (`agy` CLI)** quota usage over time.

It connects to `agy` through a **single persistent `agy acp` process**, records usage locally in SQLite, separates curves per account when you switch profiles, scales **Pro (100%) / Ultra 5x (500%) / Ultra 20x (2000%)** onto a unified axis, and visualizes your **5-hour limit band** alongside weekly remaining quota.

<p align="center">
  <img src="docs/screenshot.png" alt="agy_meter Windows desktop widget" width="560" />
</p>

---

## Key Features

- **Single Persistent `agy acp` Process**
  Reuses one long-lived `agy acp` subprocess for `/usage` polling (~0.5s refresh, zero token cost) instead of spawning a new CLI process on every tick. Reuses a single saved session per account so conversation databases do not pile up.
- **Zero-Spawn Account Switch Detection**
  Monitors only the `LastWritten` metadata timestamp of the Windows Credential Manager entry (`gemini:antigravity-unified`) without reading credential contents. `agy acp` is restarted strictly when the signed-in email actually changes.
- **Unified Weekly Axis (`100%` / `500%` / `2000%`) + 5-Hour Limit Band**
  Automatically scales **Pro (`1x` / `100%`)**, **Ultra (`5x` / `500%`)**, and **Ultra 20x (`20x` / `2000%`)** onto a comparable axis (with per-account manual override). Displays the active **5-hour quota window as a horizontal highlight band** behind the weekly curve — when the curve hits the dashed lower line (`5h limit`), the 5-hour bucket is exhausted.
- **Cumulative Multi-Account History, Burn Rate & ETA**
  Stores samples in local SQLite (`%LOCALAPPDATA%\agy_meter\usage.db`), breaks lines cleanly on account switches with distinct colors per account, and computes burn rate (`%/h`) and estimated exhaustion time relative to the scheduled reset.
- **Early / Unscheduled Google Reset Detection**
  Logs and highlights cases where Google restores quota more than 5 minutes before the scheduled reset time with a banner, chart marker, tray alert, and dedicated history tab.
- **Exhausted-to-Usable Recovery Alerts**
  Sends a tray notification and displays a dismissible banner when a depleted (`0%`) or disabled bucket recovers and becomes usable again.
- **Low-Overhead Post-Reset Auto-Start (Warmup)**
  Evaluated strictly on regular poll ticks (no burst polling). When enabled, sends a single minimal `"ok"` prompt using the lowest-cost model in the group with an isolated empty `cwd`, `--include-default-customizations=false`, short session rotation, and automatic denial of any tool permission requests. Includes a clear live preview of the next action in Settings.
- **Minimalist Desktop UX & Localization**
  Frameless dark and light themes with monochrome vector icons, 8-way edge/corner resizing (only the graph area resizes), system tray icon with remaining-quota ring, always-on-top support (including Settings), and automatic **English / Korean** language sync (defaults to English on non-Korean systems).

---

## Prerequisites

- **Windows 10 / 11** (64-bit)
- [**Antigravity CLI (`agy`)**](https://antigravity.google) installed and available on `PATH`
- Initial sign-in completed once via `agy login`

---

## Quick Start

### Option 1: Prebuilt Windows Release
1. Download the latest `agy_meter-v*-win64.zip` from Releases and extract it anywhere.
2. Run `agy_meter\agy_meter.exe`.
3. Optionally enable **Launch on Windows startup** under **Settings → General**.

### Option 2: Run from Source
```powershell
git clone https://github.com/fbcore/agy_meter.git
cd agy_meter
python -m pip install "PySide6>=6.6"
pythonw run_widget.pyw
```
To run with console output for debugging:
```powershell
python -m agy_meter.main
```

---

## Controls & Interactions

| Action | Result |
| :--- | :--- |
| **Click title area** (account / plan badge) | Collapse full widget into compact mini-bar |
| **Click mini-bar body** | Expand back to full widget |
| **Drag title area / mini-bar** | Move widget (drag > 4px does not toggle view) |
| **Drag any edge or corner** (expanded view) | Resize widget — only the graph area changes size |
| **Click `5-Hour` or `Weekly` card** | Toggle reset time between **Absolute** and **Remaining** |
| **Click `Quota` / `Rate` & `1H`–`ALL`** | Switch chart mode and time window |
| **Click account legend pill** | Show / hide that account's series |
| **Shift + Click Refresh** | One-off precise sync via `agy usage --json` |
| **Click `Auto` in footer** | Open **Auto-Start** settings tab |
| **Click early reset banner** | Open **Resets** history tab filtered to early resets |

---

## Building a Release Package

Creates an isolated `.build-venv` containing only `PySide6` and `PyInstaller` and outputs both a standalone folder and a distributable ZIP:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build_release.ps1
```

---

## Running Tests

```powershell
python -m pip install "pytest>=8.0"
python -m pytest -v
```

---

## Data & Privacy

- All configuration, logs, and cumulative SQLite history stay strictly local in **`%LOCALAPPDATA%\agy_meter\`**.
- No external telemetry or third-party servers are contacted — `agy_meter` only talks to your local `agy` CLI.
- When checking for account switches, `agy_meter` reads only the Windows Credential Manager `LastWritten` metadata field and **never reads or stores OAuth tokens**.

---

## License

Released under the [MIT License](LICENSE.md).

## Disclaimer

`agy_meter` is an independent open-source utility and is not affiliated with, endorsed by, or sponsored by Google.
