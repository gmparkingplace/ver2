# 차트 보조기 Rust 독립 데스크톱 앱

`rust/desktop`은 GTK3 + WebKitGTK 4.1 백엔드의 `wry` + `tao` 독립 창이다.
`--app`은 Rust 제품 서버를 자식으로 띄우고 **서버가 제공한 HTTP 루트**를 그대로 연다.
기본 화면은 최신 다크 작업 공간과 원본 TradingView 주·보조 차트다. 같은 출처의 `/api/*`로
봉·저장 자료를 읽는다. 앱을 실행할 때 Python·Node·외부 차트 CDN은 필요하지 않다.
`--offline --page rust/ui/web/index.html --page-scheme chart`는 서버 없는 기존 Rust 비교 화면이며
최소 HTML, 온라인 로컬 렌더러, 오프라인 단일 파일(`file://`)도 유지한다.

- 이 crate는 상위 `rust/Cargo.toml`과 독립된 `[workspace]`다.
- 기본 앱은 지정된 DB를 사용한다. [검증](VERIFICATION.md)은 별도 홈과 복사본 DB에서 실행한다.
- 셸이 넣는 JS는 오류 수집·상태 점검용이다. 실제 차트 코드는 서버 내장 자산에서 읽는다.

## 앱 모드와 오프라인 Rust UI

프로젝트 루트에서 실행하는 예:

```sh
# DB는 반드시 존재하는 절대경로다. 검증에서는 준비 DB의 복사본만 쓴다.
rust/desktop/target/debug/chart-assistant-desktop \
  --app --server "$PWD/rust/target/debug/chart-assistant" \
  --db "$PWD/rust/desktop/검증용-복사본.sqlite3"

# 서버 자식 없음. file:// wasm fetch 제한을 chart:// 제공으로 피한다.
rust/desktop/target/debug/chart-assistant-desktop \
  --offline --page rust/ui/web/index.html --page-scheme chart
```

- 기본 `--app` 자식 인자는 `serve --port 0 --ui --shared-db <절대경로>`다.
  검증용 고정 시계나 Python·Node 실행기를 사용하지 않는다. `--static-root`를 명시한 경우에만 내장 화면 대신 별도 정적 폴더를 연다.
- 서버가 stdout으로 준 주소를 그대로 `load_url`에 전달한다. `/index.html`이나
  `?server=`를 붙이지 않으며 HTTP 빈 경로는 루트(`/`)로 요청된다.
- `--db` 없음·상대경로·없는 파일, `--app --offline`은 창/서버 생성 전에 종료 **2**다.
  루트 계약을 흐리는 `--page`·`--page-param`·`--page-scheme`·`--server-arg`도 앱 모드와 충돌한다.
- 오프라인 `--page-scheme` 기본은 **file**로 유지한다. 기존 온라인 로컬 페이지 기본은
  **chart**다. 앱 모드는 이 옵션을 받지 않는다.
- `chart://` 요청은 페이지 폴더만 읽는다. 퍼센트 디코딩 후 `..`와 실제 경로의 폴더 밖
  접근(심볼릭 링크 포함)을 차단한다. 범용 파일 접근 권한을 켜지 않는다.
- UI의 내부 모드 값 `file`과 화면의 `내장 자료 모드(file://)`는 비-http 스킴 공통 표시다.
  오프라인 UI의 실제 주소는 `chart://localhost/index.html`이다.
- 내장 자료 화면과 API 오류 표시는 실제 장중 시세 성공을 뜻하지 않는다.

## 기존 기능과 범위

| 포함 | 제외 |
|---|---|
| 오프라인 모드: 서버 없이 `offline.html`(file://) 차트·상호작용 | 트레이 (**환경 제약으로 미구현**, [TRAY-RESEARCH.md](TRAY-RESEARCH.md)) |
| GTK 메뉴(파일·보기·도움말) + X 이벤트로 항목 활성화 | 메뉴 포인터 팝업 클릭(키보드 활성화로 검증, 아래 참고) |
| 메뉴에서 PNG/CSV 내보내기(`--export-on-ready`와 같은 함수) | 설치본 전환·바로가기·배포 |
| 창 크기·위치를 `--state-dir`에 저장·복원 | Windows/macOS 창 |
| 페이지 로드 타임아웃(종료 4)·기본 15초 서버 타임아웃 실측 | 렌더러 `code=` 실시간 경로(오프라인 서버 미제공) |
| 2단계 기능(단일 인스턴스·내보내기·chart://·재기동) 회귀 유지 | Wayland 네이티브 세션 |
| `--app` 제품 서버 HTTP 루트·same-origin API 연결 | 실제 Yahoo/Toss 호출·장중 성공 시세 |

## 파일 구성

```
rust/desktop/
├── src/
│   ├── main.rs           창·웹뷰, 이벤트 상태 기계, 메뉴/오프라인/상태 저장 연결
│   ├── cli.rs            인자 해석(--offline·--state-dir·--export-* 등, 홈 기본값 없음)
│   ├── server.rs         자식 기동·stdout 주소 파싱·종료 감시
│   ├── page.rs           내장 HTML, chart:// 제공(온라인), file:// URL(오프라인)
│   ├── single_instance.rs 잠금 파일 + 유닉스 소켓 IPC(포커스)
│   ├── window_state.rs   window-state.json 저장·복원(원자적 쓰기)
│   ├── menu.rs           GTK 메뉴·가속기·메뉴 액션
│   ├── export.rs         PNG 스냅샷, 서버 자료 CSV, HTTP GET
│   └── log.rs            `[desktop]`/`[server:*]` 검증 로그
├── examples/
│   ├── wm_close.rs       WM_DELETE_WINDOW 전송
│   ├── x11_focus.rs      입력 포커스·스태킹 순서 조회
│   ├── x11_overlay.rs    앱 위에 겹치는 시험용 창
│   ├── x11_input.rs      XTEST로 키·휠·드래그·메뉴 니모닉 주입
│   └── x11_move.rs       창 위치 이동
├── dev-env/gen.sh        이 컨테이너 전용 pkg-config/링크 스텁
├── tests/fixtures/       페이지·가짜 서버(즉시 사망·무응답·15초 지연)
├── verification/         verify.sh, 로그·스크린샷·내보내기 증거
├── README.md · VERIFICATION.md · TRAY-RESEARCH.md
```

## 동작 흐름

1. 인자 파싱: 서버 실행 파일은 `--server`/`CHART_ASSISTANT_SERVER`로 주입받는다.
   `--offline`이면 서버 없이 동작한다. `--state-dir`·`--export-dir`도 명시 인자로만 받고
   **사용자 홈을 암묵적 기본값으로 쓰지 않는다.**
2. 단일 인스턴스(옵션): `--state-dir`이 있으면 창 생성 전에 `desktop.lock`(create_new)과
   유닉스 소켓 `desktop.sock`을 잡는다. 두 번째 실행은 포커스만 요청하고 종료 코드 0.
3. 창 상태 복원: `--state-dir/window-state.json`이 있으면 크기·위치를 복원한다.
   `--width`/`--height`를 명시하면 그 값이 우선한다. 창을 닫을 때 현재 크기·위치를 저장한다.
4. 창·메뉴·웹뷰 생성: GTK 메뉴를 창 상단에 붙이고 WebKitGTK 뷰를 그 아래에 붙인다.
   메뉴가 29px를 차지해 1280x800 창의 웹뷰 보이는 영역은 1280x771이 된다.
5. 온라인 모드: `serve --offline --port 0`을 자식으로 띄우고 stdout의
   `http://127.0.0.1:<포트>`를 파싱해 페이지에 `?server=`로 넘긴다. 오프라인 모드:
   서버 없이 `file://…/offline.html`을 직접 열고 `?server=`를 붙이지 않는다.
6. 페이지 로드 완료 뒤 0.9초 뒤 상태 점검, 1.2초 뒤 `--export-on-ready` 1회 실행.
7. 창 닫기·메뉴 종료 → 자식 회수(SIGKILL+wait) → 창 상태 저장 → 종료 코드 0.
8. 서버가 비정상 종료하면 1회 재기동, 페이지 로드/서버 주소 대기 타임아웃은 종료 4/3.

### 오프라인 모드와 단일 파일

`rust/renderer/web/offline.html`은 wasm을 base64로 내장하고 생성 글루·로더까지 한 파일에
담은 빌드 산출물이다(약 1.08MB). 네트워크 요청이 없어 `file://`로 직접 열 수 있다.
셸은 `--offline --page <offline.html>`에서 이 파일을 **전용 스킴 없이** `file://`로 연다
(실측: 차트 `000660.KS D · 봉 160개` 렌더, JS 오류 0). 온라인 모드의 `chart://` 제공은
그대로 유지한다: 서버 모드의 `index.html`은 `?server=`와 `code=`를 쓰고 wasm fetch가
필요하기 때문이다.

오프라인 모드의 한계: `offline.html`은 빌드에 내장된 공개 자료(14종목 마지막 160봉)만
그린다. 서버 API·실시간 조회·CSV 내보내기는 서버가 없으므로 동작하지 않는다
(`--offline`과 `--export-on-ready csv` 조합은 CLI에서 거부한다). PNG 스냅샷은 동작한다.

### 메뉴

창 상단 GTK 메뉴: **파일**(PNG 내보내기 `Ctrl+Shift+P`, CSV 내보내기 `Ctrl+Shift+C`,
종료 `Ctrl+Q`), **보기**(새로고침 `Ctrl+R`, 확대 `Ctrl+equal`, 축소 `Ctrl+minus`),
**도움말**(정보 `F1`). 메뉴 항목은 `--export-on-ready`와 같은 내보내기 함수를 호출한다.

검증은 XTEST(`examples/x11_input.rs`)로 실제 X 키 이벤트를 주입했다.
- 가속기: Ctrl+Shift+P/Ctrl+Shift+C로 PNG/CSV 생성
- 메뉴 탐색: Alt+F → Enter(첫 항목)로 PNG 추가 생성
- 니모닉: Alt+F → P로 PNG 추가 생성
포인터로 팝업 메뉴를 열어 클릭하는 경로는 창 관리자·좌표 의존이라 이번 검증에서 쓰지
않았다. 키보드 활성화(가속기·메뉴 탐색·니모닉)는 모두 GTK 메뉴 항목의 `activate` 경로를
실제로 탄다.

### 창 상태

`--state-dir/window-state.json`에 `width`·`height`·`x`·`y`를 원자적으로 저장한다.
잠금 파일·소켓과 같은 폴더지만 파일은 분리된다. 실측: 900x600·(60,40)으로 저장한 뒤
같은 state-dir로 재기동하면 xwininfo에서 900x600·(60,40) 복원을 확인했다.
`--width`/`--height`를 명시한 실행은 저장값보다 우선한다.

### 타임아웃

- 서버 주소 대기: 기본 15,000ms. 지연 주입 가짜 서버(첫 실행 16초 지연, 둘째 즉시)로
  **15.166초**에 타임아웃이 발생하고 1회 재기동 뒤 정상 동작함을 측정했다.
- 페이지 로드 완료 대기: `--page-timeout-ms 1`로 **종료 코드 4**와 로그
  `페이지 로드 완료 신호 시간 초과: 1ms`를 실제 발생시켰다.

## 빌드

이 컨테이너에는 WebKitGTK 4.1 / GTK3 / GLib / libdbus의 **런타임 `.so`만 있고 개발 패키지가
없다**. `dev-env/gen.sh`가 crate 디렉터리 안에만 최소 pkg-config 스텁과 `lib*.so` 심볼릭
링크를 만든다(생성물은 `.gitignore`). `libgtk-3-dev`·`libwebkit2gtk-4.1-dev` 등이 있는
배포판에서는 `gen.sh`와 `PKG_CONFIG_PATH` 없이 빌드된다.

```sh
cd rust/desktop
./dev-env/gen.sh
PKG_CONFIG_PATH=$PWD/dev-env/pkgconfig cargo build
PKG_CONFIG_PATH=$PWD/dev-env/pkgconfig cargo test
PKG_CONFIG_PATH=$PWD/dev-env/pkgconfig cargo build --examples
```

## 실행

```sh
export PROJECT=/path/to/Stock-Newbby
cd "$PROJECT/rust/desktop"

# 온라인: 서버 자식 + 렌더러 차트
./target/debug/chart-assistant-desktop \
  --server "$PROJECT/rust/target/debug/chart-assistant" \
  --state-dir /tmp/chart-assistant-state \
  --page "$PROJECT/rust/renderer/web/index.html" --page-param demo=1

# 오프라인: 서버 없이 빌드 생성 단일 파일
./target/debug/chart-assistant-desktop \
  --offline \
  --page "$PROJECT/rust/renderer/web/offline.html" \
  --state-dir /tmp/chart-assistant-state \
  --export-dir /tmp/chart-assistant-export --export-on-ready png
```

- `--state-dir`를 생략하면 단일 인스턴스와 창 상태 저장이 꺼진다(홈을 쓰지 않는다).
- `--export-on-ready`는 로드 완료 뒤 1회 내보내는 자동화 훅이다. 메뉴에서 같은 함수를
  호출하므로 UI 트리거도 생겼다.
- 서버 기본 인자는 `serve --offline --port 0`이며 `--server-arg`를 여러 번 주면 뒤에 붙는다.

### 인자

| 인자 | 뜻 |
|---|---|
| `--server <경로>` | 서버 실행 파일(`CHART_ASSISTANT_SERVER` 대체 가능, `--offline`이면 생략) |
| `--app`·`--db <절대경로>` | 공유 DB 제품 서버 + 내장 UI HTTP 루트. 서로 필수 조합 |
| `--offline` | 자식 서버 없이 `--page` 로드. CSV 내보내기 금지 |
| `--page-scheme chart\|file` | 오프라인 기본 file, 온라인 로컬 페이지 기본 chart. UI wasm은 chart 사용 |
| `--page <경로>` | 로컬 HTML. 없으면 내장 최소 HTML |
| `--page-param <키=값>` | 페이지 URL에 덧붙일 질의(반복 가능, `--page` 필요) |
| `--title`, `--width`, `--height` | 창 제목·크기(기본 1280x800). 명시 크기는 저장값보다 우선 |
| `--state-dir <폴더>` | 단일 인스턴스 잠금·소켓, `window-state.json` 폴더(없으면 기능 끔) |
| `--export-dir <폴더>` | PNG·CSV 출력 폴더 |
| `--export-on-ready <목록>` | 로드 완료 뒤 1회 내보내기(`png` 또는 `png,csv`) |
| `--csv-endpoint <경로>` | CSV로 쓸 서버 자료 경로(기본 `/api/package`) |
| `--server-arg`, `--server-timeout-ms`, `--page-timeout-ms` | 서버 인자·대기 한도 |

### 종료 코드

| 코드 | 뜻 |
|---|---|
| 0 | 창 닫기·메뉴 종료 정상 종료(자식 회수) 또는 두 번째 실행이 포커스만 전달 |
| 2 | 인자·환경 오류, 창/웹뷰/메뉴 생성 실패 |
| 3 | 서버 기동 실패(최초 실패 또는 비정상 종료 뒤 1회 재기동까지 실패) |
| 4 | 페이지 로드 완료 신호를 시간 안에 받지 못함(실측) |
| 5 | 단일 인스턴스 IPC 실패(잠금 소유 프로세스가 응답하지 않음) |

## 내보내기

- **PNG**: wry가 만든 WebKitGTK 뷰의 `webkit_web_view_get_snapshot`(보이는 영역) → cairo
  `write_to_png`. 메뉴가 29px를 차지하므로 1280x800 창의 PNG는 **1280x771**이다.
- **CSV**: 자식 서버 HTTP GET(`--csv-endpoint`, 기본 `/api/package`) → `key,value` 3행.
  오프라인 모드에서는 서버가 없어 CLI에서 거부한다.
- 출력 폴더는 `--export-dir`로만 받고 만들며 사용자 홈을 쓰지 않는다.

## 트레이

**계속 미구현.** `tray-icon` 기본 feature는 `libappindicator`(pkg-config
`ayatana-appindicator3-0.1` 필요)이고, `ksni` 대안도 세션 DBus의 `StatusNotifierWatcher`
(패널)가 필요하다. 이 컨테이너에는 개발 패키지가 없고, Xvfb에는 패널이 없으며, 사용자 실제
세션 버스에 등록하면 사용자 화면을 건드리게 되어 검증할 수 없다. 상세는
[TRAY-RESEARCH.md](TRAY-RESEARCH.md).

## 검증

현재 내장 UI가 반영된 제품 서버를 desktop 아래에 빌드한다. 기존 공용 실행파일은 오래된
UI를 내장할 수 있으므로 검증 기본 경로로 쓰지 않는다.

```sh
# 프로젝트 루트
CARGO_TARGET_DIR="/tmp/chart-desktop-server-target" \
  cargo build --manifest-path rust/Cargo.toml -p chart-assistant --locked --offline
cd rust/desktop
./verification/verify.sh
```

Xvfb `:97` 안에서만 창을 띄운다. 스크립트는 시작 시 `GDK_BACKEND=x11`·`WAYLAND_DISPLAY`
없음을 검사하고 앱 `/proc/<pid>/environ`에서도 확인한다. 검증용 HOME/XDG는 이 폴더 아래
일회용 경로로 격리하며 직접 띄운 Xvfb는 종료 때 회수한다. A–R 시나리오 상세 수치·해시는
[VERIFICATION.md](VERIFICATION.md).

- A–E: 내장 HTML·`--page`·서버 즉시 사망·1회 재기동·주소 타임아웃(2단계 회귀)
- F–K: 렌더러 로드/차트·단일 인스턴스+raise·잔여 잠금·경합·내보내기(2단계 회귀)
- L: 오프라인 `offline.html`(file://)·차트·휠/드래그 상호작용·오프라인 PNG
- M: 메뉴 가속기/탐색/니모닉으로 PNG·CSV 생성, 확대/축소·새로고침·정보·종료
- N: 900x600·(60,40) 저장 후 재기동 복원
- O: 페이지 로드 타임아웃(종료 4) / P: 기본 15초 서버 타임아웃 실측
- Q: TradingView 주·보조 차트·가격 지표·전략 화살표·스크리너·같은 출처 API·서버 자식 회수
- R: 서버 없는 비교 화면 `chart://`·내장 14종목·실제 캔버스·화면 오류 0
- 이번 전환에서 데스크톱 단위 시험 **54/54**, Q/R **2/2**를 확인했다. A–P 이전 결과와 이번 검증의 차이는 [검증 기록](VERIFICATION.md)에 남겼다.

## 미검증 범위

- Q와 바로가기 검증은 격리 창에서 화면 연결을 확인하며, 내장 자료 표시를 실시세 성공으로 세지 않는다. 실제 서버 수집과 기본 브라우저의 저장 자료 표시는 [별도 검증](../verification/embedded-ui/README.md)에 기록했다.
- 실제 사용자의 화면·프로필을 이용한 확인(Xvfb에서 격리해 검증)
- 트레이(미구현), 메뉴 포인터 팝업 클릭(키보드 메뉴 활성화로 대체 검증)
- 렌더러 실시간 `code=` 경로(서버 `/api/screener/frames` 미제공). 오프라인은 내장 자료만
- 창 관리자가 없는 Xvfb의 입력 포커스(전면화는 스태킹 순서로 검증)
- Wayland 네이티브 세션, Windows/macOS, 설치본 전환·배포
- 콘솔 오류 수: wry 콘솔 수신 API가 없어 초기화 스크립트의 `window.__desktopErrors`로 확인.
  `CHART_ASSISTANT_DESKTOP_DEBUG_CONSOLE=1`이면 WebKit 콘솔을 stdout으로 볼 수 있다.
- `rust-anything gate`는 생성 메타파일이 없어 종료 2로 실패한다. 통과로 주장하지 않는다.
- WebKitGTK 내부 캐시는 HOME/XDG를 시도할 수 있다. 셸은 `--state-dir`·`--export-dir` 밖에
  파일을 쓰지 않으며, 검증 K는 `HOME=/nonexistent-home`에서 동작을 확인했다.

## 실행기·바탕화면 아이콘 (2026-12-04)

GTK3·WebKitGTK 및 Rust 빌드 의존성이 설치된 환경에서, 저장소 루트에서 빌드한다.

```sh
python3 -B tools/embed-ui.py
CARGO_TARGET_DIR="$PWD/rust/target" cargo build --offline --locked --release \
  --manifest-path rust/Cargo.toml -p chart-assistant --bins
PKG_CONFIG_PATH="$PWD/rust/desktop/dev-env/pkgconfig" CARGO_TARGET_DIR="$PWD/rust/desktop/target" \
  cargo build --offline --locked --release --manifest-path rust/desktop/Cargo.toml --bins
```

- 저장소 루트의 `chart-assistant.sh`가 실행기다. 바탕화면 아이콘
  (`~/바탕화면/초보자 차트 보조기.desktop`)과 `~/.local/share/applications/chart-assistant.desktop`이
  이 파일을 가리킨다.
- 실행기는 릴리스 실행 파일(`rust/target/release/chart-assistant`,
  `rust/desktop/target/release/chart-assistant-desktop`)로 다음을 실행한다.
  `serve --port 0 --ui --shared-db logs/market-cache.sqlite3 --yahoo-live --yahoo-budget 200`
- 앱 모드 옵션: `--live`(`--app` 전용, 서버에 `--yahoo-live` 전달),
  `--yahoo-budget N`(1..=500, `--live`와 함께, 실행기는 200), `--catalog <절대경로>`
  (섹터 탐색 카탈로그). 생략하면 서버 기본 3회다.
- DB를 바꾸려면 `CHART_DB=/절대/경로.sqlite3`로 실행한다.
