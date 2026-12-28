# agy_meter

[English](README.md) | **한국어**

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square)](#사전-요구-사항)
[![Rust](https://img.shields.io/badge/Rust-2021%20%28eframe%2Fegui%29-CE422B?style=flat-square)](#소스에서-빌드하기)
[![Release](https://img.shields.io/github/v/release/fbcore/agy_meter?style=flat-square&color=5B8DEF)](https://github.com/fbcore/agy_meter/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-4E9F78?style=flat-square)](LICENSE.md)

**`agy_meter`** 는 **Google Antigravity(`agy` CLI)** 의 사용량과 한도 잔여량을 누적 추적하고 시각화하는 **순수 Rust 네이티브 Windows 데스크탑 위젯**입니다.

`eframe`/`egui`와 `rusqlite`로 만든 **단일 `.exe` 실행 파일**(Python·웹뷰 런타임 불필요)로 동작하며, **단일 상주 `agy acp` 프로세스**를 재사용해 로컬 SQLite에 사용량을 기록하고, 계정 전환 시 계열을 분리해 표시하며 **Pro(100%) / Ultra 5x(500%) / Ultra 20x(2000%)** 를 통합 축과 **5시간 한도 하이라이트 밴드**로 직관적으로 보여줍니다.

<p align="center">
  <img src="docs/screenshot.png" alt="agy_meter Windows desktop widget" width="560" />
</p>

---

## 주요 기능

- **순수 Rust 네이티브 단일 실행 파일**
  `eframe`/`egui` + `rusqlite` + 네이티브 Win32/COM(`windows`)으로 구현되어 별도 런타임이 필요 없고 기동이 빠르며 메모리 사용량이 낮습니다.
- **단일 상주 `agy acp` 프로세스 재사용**
  `/usage` 조회를 하나의 상주 `agy acp` 프로세스로 처리하여 빠른 응답(~0.5초)과 토큰 소모 0을 유지합니다. 계정별 전용 세션을 재사용해 대화 DB 파일이 누적되지 않습니다.
- **빠른 무부하 외부 계정 전환 감지**
  `CredReadW`로 Windows 자격 증명 관리자(`gemini:antigravity-unified`)의 `LastWritten` 메타데이터와 `~/.gemini/antigravity-unified-session`(0바이트 파일) 수정 시각만 **2초 주기**로 감시합니다(토큰 본문 미열람). 디바운스·2초 유예 기간·일시적 CLI 오류 내성·전환 중 즉시 UI 갱신으로 외부 계정 전환이 매끄럽게 처리됩니다.
- **즉시 실행 Windows 시작 자동 등록 (작업 스케줄러 COM)**
  PowerShell 호출 없이 네이티브 Win32 COM(`ITaskService`)으로 현재 사용자 `AtLogOn` 작업(지연 없음, 관리자 권한 불필요, `PT0S` 무제한 실행)을 등록해 탐색기의 `HKCU\Run` 순차 지연 큐를 우회합니다. 정책상 차단된 경우에만 `HKCU\Run`으로 폴백합니다.
- **주간 통합 축(`100%` / `500%` / `2000%`) + 5시간 한도 가로 밴드**
  **Pro(`1x` / `100%`)**, **Ultra(`5x` / `500%`)**, **Ultra 20x(`20x` / `2000%`)** 배율을 자동 환산합니다(설정에서 계정별 수동 지정 가능). 주간 잔여량 곡선 뒤에 현재 5시간 한도 구간을 가로 하이라이트 밴드로 표시하며, **하단 점선(`5h 하한`)에 곡선이 닿으면 5시간 한도가 소진**됩니다.
- **다중 계정 누적 그래프 · 소진률 · 예상 소진 시점(ETA)**
  로컬 SQLite(`%LOCALAPPDATA%\agy_meter\usage.db`)에 기록을 누적하고, 계정 전환 구간에서 선을 끊어 별도 색상 계열로 표시합니다. 현재 추세 기반 소진률(`%/h`)과 예상 소진 시점을 리셋 시각과 비교해 안내합니다.
- **Google 비정기(조기) 리셋 감지**
  예정 리셋 시각보다 5분 이상 일찍 한도가 복구된 기록을 감지해 상단 배너, 차트 마커(◆), 토스트 알림, 전용 **리셋 기록** 탭에 저장·표시합니다.
- **소진 후 사용 가능 복구 알림**
  `0%` 또는 비활성 상태였다가 리셋으로 다시 사용 가능해지면 Windows 토스트 알림과 닫을 수 있는 상단 배너를 표시합니다.
- **저부하 리셋 후 자동 카운터 시작(워밍업)**
  정기 폴링 시점에만 동작하며 추가 집중 폴링을 하지 않습니다. 빈 작업 폴더(`empty_cwd`), `--include-default-customizations=false`, 최저 비용 모델, 짧은 세션 회전, 도구 권한 요청 자동 거절로 입력 토큰 소모를 최소화합니다.
- **미니멀 UX 및 다국어 지원**
  단색 벡터 아이콘이 적용된 다크/라이트 테마, 8방향 테두리/모서리 리사이즈(그래프 영역만 크기 조절), 잔여량 링 트레이 아이콘, 설정창 항상 위 유지, 단일 인스턴스(Named Mutex/Pipe), 시스템 언어 자동 동기화(**기본 영문 / 한국어**)를 지원합니다.

---

## 사전 요구 사항

- **Windows 10 / 11** (64-bit)
- [**Antigravity CLI (`agy`)**](https://antigravity.google) 설치 및 `PATH` 등록
- 최초 1회 `agy login` 완료

---

## 빠른 시작

[Releases](https://github.com/fbcore/agy_meter/releases/latest)에서 `agy_meter-v0.3.0-win64.zip`(~3.0 MB ZIP / 단일 ~6.1 MB `.exe`)을 내려받아 압축 해제 후 **`agy_meter.exe`** 를 실행하세요.

선택적 CLI 옵션:
- `agy_meter.exe --version` — 버전 출력
- `agy_meter.exe --register-autostart` — Windows 로그온 즉시 실행 작업 등록
- `agy_meter.exe --remove-autostart` — 자동 실행 작업 및 `HKCU\Run` 항목 제거

---

## 소스에서 빌드하기

Rust 툴체인(`x86_64-pc-windows-msvc`) 및 MSVC 빌드 도구가 필요합니다.

```powershell
# 테스트 실행
cargo test

# 최적화 릴리즈 바이너리 빌드
cargo build --release

# dist/agy_meter 구성 및 배포 ZIP 생성
powershell -ExecutionPolicy Bypass -File scripts\build_release.ps1
```

---

## 조작 방법

| 동작 | 결과 |
| --- | --- |
| **상단 타이틀 영역 클릭** (계정명/배지) | 미니바로 축소 |
| **미니바 본문 클릭** | 전체 위젯으로 복원 |
| **창 드래그** | 위치 이동 (자동 저장) |
| **테두리 / 모서리 드래그** | 크기 조절 (그래프 영역만 신축) |
| **5시간 / 주간 카드 클릭** | 절대 시각 ↔ 남은 시간 토글 |
| **Shift + 새로고침 클릭** | `agy usage --json`으로 1회 고정밀 동기화 |
| **하단 `자동` 버튼 클릭** | **자동 시작** 설정 탭 열기 |
| **조기 리셋 배너 클릭** | **리셋 기록** 탭 열기 |

---

## 데이터 및 개인정보

- 모든 설정, 로그, 누적 SQLite 데이터는 로컬 경로 **`%LOCALAPPDATA%\agy_meter\`** 에만 저장됩니다(기존 Python 버전과 DB/설정 스키마 100% 호환).
- 외부 서버나 텔레메트리를 사용하지 않으며 로컬 `agy` CLI와만 통신합니다.
- 계정 전환 감지는 Windows 자격 증명 관리자의 `LastWritten` 메타데이터와 `~/.gemini/antigravity-unified-session` 수정 시각만 확인하며, **OAuth 토큰 본문을 읽거나 저장하지 않습니다**.

---

## 라이선스

[MIT License](LICENSE.md)에 따라 배포됩니다.
