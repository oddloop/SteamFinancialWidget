# Steam Financial Widget

[English README](README.md)

> Steamworks 개발자를 위한 비공식 서드파티 오픈소스 유틸리티입니다. Valve Corporation과 무관합니다.

브라우저에 Steamworks 대시보드를 계속 띄워두지 않고도, 바탕화면 구석에서 내 스팀 게임의 **실시간 동시접속자(CCU)**와 **누적 순판매량(Net Units)**을 한눈에 확인할 수 있는 초경량 Windows 10/11 네이티브 위젯입니다.

외부 크레이트 없이 **Pure Rust + Win32 FFI + WinHTTP**만으로 작성했으며, 별도 런타임 설치 없이 단일 실행 파일(**~313 KB**, 유휴 워킹셋 `< 1 MB`, 유휴 CPU `0.00%`)로 즉시 실행됩니다.

![Steam Financial Widget 미리보기](assets/preview.png)

---

## 다운로드

[GitHub Releases](https://github.com/oddloop/SteamFinancialWidget/releases/latest)에서 최신 단일 실행 파일 `SteamFinancialWidget.exe`(Windows x64)를 받아 바로 실행할 수 있습니다. 별도 설치나 런타임이 필요하지 않습니다.

---

## 주요 기능

- **제로 의존성 초경량 네이티브 구조**: 단일 **~313 KB** 실행 파일. `.NET Runtime`, `WebView2`, `Electron`, `GDI+`/`Direct2D`, 서드파티 Rust 크레이트 전부 0개. Windows 내장 `winhttp.dll`(TLS 1.3 + HTTP/2 + 시스템 프록시), `crypt32.dll`(DPAPI), `gdi32.dll` + `UpdateLayeredWindow`(ClearType 32-bit DIB + 애플 연속 곡률 스쿼클), `shell32.dll`(트레이)만 직접 호출합니다.
- **극한 유휴 효율**: 1초 폴링 타이머 대신 동적 슬립 타이머, 유휴 시 워커 스레드 0개, 자동 Windows EcoQoS + 유휴 워킹셋 정리, 절전 복귀·네트워크 변경 3초 디바운스 자동 복구를 구현했습니다.
- **미니 모드, 자유 크기 조절 & 깔끔한 커스터마이징**:
  - 우클릭 메뉴 최상단에서 **Mini mode(숫자만 표시)**를 원클릭 전환 — 헤더·상태 줄·외곽선을 모두 없앤 초소형 숫자 배지(호버 툴팁에서 전체 정보 확인).
  - 창 테두리·모서리를 드래그해 **50%–300%** 자유롭게 크기 조절(일반 모드와 미니 모드 크기를 각각 기억, 최소 크기에서도 애플 연속 곡률 스쿼클 유지).
  - 헤더 표시 선택: **앱 이름만(기본값)** / **앱 이름 + 지표 라벨** / **숨김(숫자만 표시)**.
  - 텍스트·숫자 정렬(**좌측 / 가운데 / 우측**, 기본값 `Right`) 및 **천 단위 쉼표(`,`)** 표시 여부 선택(`12,340` vs `12340`).
  - 점 없는 깔끔한 텍스트 상태 줄(`updated HH:mm`, 문제 발생 시 `sales err`/`offline` 등으로 대체 표시, 숨김 가능).
- **3가지 표시 모드**:
  - **Players + Net Units** — 실시간 동접자(`GetNumberOfCurrentPlayers`) + 누적 순판매량(`IPartnerFinancialsService`)
  - **Net Units only** — Steamworks 판매 지표만 표시
  - **Players only** — 공개 Steam API만 사용 (**Financial API 키 없이도 아무 AppID로 바로 실행·체험 가능**)
- **빠른 증분 동기화 & 오류 격리**: `GetChangedDatesForPartner` + `GetDetailedSales` highwatermark 증분 동기화, 밀린 다일 동기화 시 **HTTP/2 · Keep-Alive 연결 재사용**, `429`(`Retry-After`)·`5xx` 지수 백오프 재시도, 두 API 간 독립 오류 격리를 지원합니다.
- **호버 & 트레이 상세 툴팁**: 위젯에 마우스를 올리면 **오늘(UTC) 증감**, **최근 7일 증감**, **최근 기록일**, 선택적 **순매출(USD, 방송/화면공유 안전을 위해 기본 OFF)**, 그리고 마스킹된 정확한 오류 원인을 바로 확인할 수 있습니다.
- **안전한 키 보관**: Steamworks Financial API 키는 현재 Windows 사용자 계정 전용 **Windows DPAPI**(`CryptProtectData`)로 암호화해 `%LOCALAPPDATA%\SteamFinancialWidget\config.json`에 저장하며, 에러 메시지와 상태 파일에서 API 키를 자동 마스킹합니다.
- **AppID 이름 자동 조회 & 다중 게임 프로필**: 설정 창에서 **Lookup** 버튼으로 공개 Steam 스토어 이름을 자동 채울 수 있고, `--profile <이름>`으로 여러 게임을 동시에 띄울 수 있습니다.

---

## 집계 기준

`IPartnerFinancialsService` (`GetDetailedSales`) 응답 중 `primary_appid` 또는 `appid`가 설정한 AppID와 일치하고 `line_item_type`이 `Package`인 행만 집계합니다.

- **`package_sale_type = Steam`**: `net_units_sold` 합산(환불 제외, 필드 부재 시 `gross_units_sold - gross_units_returned` 폴백) 및 정수 센트 기반 `net_sales_usd` 합산(**Show net revenue (USD)** 옵션을 켠 경우에만 표시).
- **`package_sale_type = Retail`**: 기본 제외. 설정에서 **Include retail key activations**를 켜면 `gross_units_activated`를 포함합니다.

---

## Financial API 키 발급 방법

일반 Steam Web API 키로는 매출/판매량 API를 호출할 수 없습니다.

1. **Steamworks 관리자 → 사용자 및 권한 → 그룹 관리**에서 **재무 정보 보기(View Financial Info)** 권한이 있는 그룹을 선택/생성합니다.
2. 해당 그룹에서 **Financial Web API 키**를 발급합니다(IP 화이트리스트 설정 시 본인 공인 IP 확인).
3. `SteamFinancialWidget.exe` 실행 → 우클릭 → **Settings...**에서 키와 **App ID**를 입력합니다.

---

## 사용 팁

- **좌클릭 드래그**: 원하는 화면 위치로 이동하거나, 테두리·모서리를 드래그해 크기(**50%–300%**)를 자유롭게 조절 (일반 모드와 미니 모드 크기를 각각 기억, 우클릭 → **Lock position**으로 이동·크기 고정).
- **더블클릭**: 즉시 수동 새로고침
- **우클릭 메뉴**: 상단 빠른 토글(**Mini mode**, **Always on top**, **Lock position**, **Start with Windows**) 및 **Refresh now**, **Hide/Show widget**, **Copy summary**, **Open Steam Store page**, **Settings...**, **Exit**
- **여러 게임 동시 실행**:
  ```powershell
  .\SteamFinancialWidget.exe --profile game2
  ```
  프로필마다 위치, 크기, AppID, 캐시, 자동 시작 항목이 `%LOCALAPPDATA%\SteamFinancialWidget\profiles\<이름>\` 아래 독립 저장됩니다.

---

## 빌드 및 테스트

Windows 10/11, Rust(MSVC 툴체인), Windows 10/11 SDK(`rc.exe`)가 필요합니다. 외부 크레이트를 내려받지 않습니다.

```powershell
# 단위 테스트 + 최적화 릴리스 EXE 빌드
.\build.ps1 -Test

# 또는 Cargo 직접 실행
cargo test
cargo build --release
```

생성 경로: `target\release\SteamFinancialWidget.exe`

---

## 라이선스

[MIT](LICENSE)
