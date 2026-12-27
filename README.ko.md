# agy_meter

[English](README.md) | **한국어**

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square)](#사전-요구-사항)
[![Python](https://img.shields.io/badge/Python-3.11%2B-3776AB?style=flat-square)](#빠른-시작)
[![License: MIT](https://img.shields.io/badge/License-MIT-4E9F78?style=flat-square)](LICENSE.md)

**`agy_meter`** 는 **Google Antigravity(`agy` CLI)** 의 사용량과 한도 잔여량을 누적 추적하고 시각화하는 미니멀한 **Windows 전용 데스크탑 위젯**입니다.

매 폴링마다 새 CLI 프로세스를 띄우는 대신 **단일 상주 `agy acp` 프로세스**를 재사용해 로컬 SQLite에 사용량을 기록하며, 계정 전환 시 계열을 분리해 표시하고 **Pro(100%) / Ultra 5x(500%) / Ultra 20x(2000%)** 를 통합 축과 **5시간 한도 하이라이트 밴드**로 직관적으로 보여줍니다.

<p align="center">
  <img src="docs/screenshot.png" alt="agy_meter Windows desktop widget" width="560" />
</p>

---

## 주요 기능

- **단일 상주 `agy acp` 프로세스 재사용**
  `/usage` 조회를 하나의 상주 `agy acp` 프로세스로 처리하여 빠른 응답(~0.5초)과 토큰 소모 0을 유지합니다. 계정별 전용 세션을 재사용해 대화 DB 파일이 누적되지 않습니다.
- **무부하 계정 전환 자동 감지**
  Windows 자격 증명 관리자(`gemini:antigravity-unified`)의 `LastWritten` 메타데이터 타임스탬프만 감시하며(토큰 본문 미열람), 실제로 로그인 이메일이 변경되었을 때만 `agy acp` 프로세스를 1회 재기동합니다.
- **주간 통합 축(`100%` / `500%` / `2000%`) + 5시간 한도 가로 밴드**
  **Pro(`1x` / `100%`)**, **Ultra(`5x` / `500%`)**, **Ultra 20x(`20x` / `2000%`)** 배율을 자동 환산합니다(설정에서 계정별 수동 지정 가능). 주간 잔여량 곡선 뒤에 현재 5시간 한도 구간을 가로 하이라이트 밴드로 표시하며, **하단 점선(`5h 하한`)에 곡선이 닿으면 5시간 한도가 소진**됩니다.
- **다중 계정 누적 그래프 · 소진률 · 예상 소진 시점(ETA)**
  로컬 SQLite(`%LOCALAPPDATA%\agy_meter\usage.db`)에 기록을 누적하고, 계정 전환 구간에서 선을 끊어 별도 색상 계열로 표시합니다. 현재 추세 기반 소진률(`%/h`)과 예상 소진 시점을 리셋 시각과 비교해 안내합니다.
- **Google 비정기(조기) 리셋 감지**
  예정 리셋 시각보다 5분 이상 일찍 한도가 복구된 기록을 감지해 상단 배너, 차트 마커(◆), 트레이 알림, 전용 **리셋 기록** 탭에 저장·표시합니다.
- **소진 후 사용 가능 복구 알림**
  `0%` 또는 비활성 상태였다가 리셋으로 다시 사용 가능해지면 Windows 트레이 알림과 닫을 수 있는 상단 배너를 표시합니다.
- **저부하 리셋 후 자동 카운터 시작(워밍업)**
  정기 폴링 시점에만 동작하며 추가 집중 폴링을 하지 않습니다. 빈 작업 폴더(`empty_cwd`), `--include-default-customizations=false`, 최저 비용 모델, 짧은 세션 회전, 도구 권한 요청 자동 거절로 입력 토큰 소모를 최소화합니다. 설정 탭에서 현재 기준 다음 동작을 실시간 미리보기로 확인할 수 있습니다.
- **미니멀 UX 및 다국어 지원**
  단색 벡터 아이콘이 적용된 다크/라이트 테마, 8방향 테두리/모서리 리사이즈(그래프 영역만 크기 조절), 잔여량 링 트레이 아이콘, 설정창 항상 위 유지, 시스템 언어 자동 동기화(**기본 영문 / 한국어**)를 지원합니다.

---

## 사전 요구 사항

- **Windows 10 / 11** (64-bit)
- [**Antigravity CLI (`agy`)**](https://antigravity.google) 설치 및 `PATH` 등록
- 최초 1회 `agy login` 완료

---

## 빠른 시작

### 방법 1: 배포판 실행
1. Releases에서 최신 `agy_meter-v*-win64.zip`을 내려받아 압축을 풉니다.
2. `agy_meter\agy_meter.exe`를 실행합니다.
3. 필요 시 **설정 → 일반**에서 **Windows 시작 시 자동 실행**을 켭니다.

### 방법 2: 소스에서 실행
```powershell
git clone https://github.com/fbcore/agy_meter.git
cd agy_meter
python -m pip install "PySide6>=6.6"
pythonw run_widget.pyw
```
디버깅용 콘솔 출력이 필요할 때:
```powershell
python -m agy_meter.main
```

---

## 조작 방법

| 조작 | 동작 |
| :--- | :--- |
| **타이틀 영역 클릭** (계정·플랜 배지) | 미니바로 축소 |
| **미니바 본문 클릭** | 풀 사이즈 위젯으로 복원 |
| **타이틀 / 미니바 드래그** | 창 이동 (`4px` 이상 이동 시 뷰 전환되지 않음) |
| **테두리 / 모서리 드래그** (확장 뷰) | 창 크기 조절 (그래프 영역만 조절됨) |
| **`5시간` / `주간` 카드 클릭** | 리셋 시간 **절대 시각 ↔ 남은 시간** 토글 |
| **`잔여량` / `소진률` 및 `1H`–`ALL` 클릭** | 차트 모드 및 조회 범위 전환 |
| **계정 범례 클릭** | 해당 계정 계열 표시/숨김 |
| **Shift + 새로고침 클릭** | `agy usage --json`으로 1회 고정밀 동기화 |
| **하단 `자동` 버튼 클릭** | **자동 시작** 설정 탭 열기 |
| **조기 리셋 배너 클릭** | **리셋 기록** 탭 열기 |

---

## 배포 패키지 빌드

`PySide6`와 `PyInstaller`만 설치한 격리 환경(`.build-venv`)을 사용해 실행 폴더와 배포용 ZIP을 생성합니다.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build_release.ps1
```

---

## 테스트 실행

```powershell
python -m pip install "pytest>=8.0"
python -m pytest -v
```

---

## 데이터 및 개인정보

- 모든 설정, 로그, 누적 SQLite 데이터는 로컬 경로 **`%LOCALAPPDATA%\agy_meter\`** 에만 저장됩니다.
- 외부 서버나 텔레메트리를 사용하지 않으며 로컬 `agy` CLI와만 통신합니다.
- 계정 전환 감지는 Windows 자격 증명 관리자의 `LastWritten` 메타데이터만 확인하며, **OAuth 토큰 본문을 읽거나 저장하지 않습니다**.

---

## 라이선스

[MIT License](LICENSE.md)에 따라 배포됩니다.

## 면책 조항

`agy_meter`는 독립적인 오픈소스 유틸리티이며 Google과 제휴하거나 Google의 보증·후원을 받지 않습니다.
