# 초보자 차트 보조기 (Chart Assistant v0.7.0)

주식·ETF·코인 차트에서 **추세추종 돌파·눌림·저점 회복 조건, 지지·저항·갭, 금액별 매물대, 추세 채널·프라이스 액션**을 한 화면에서 검토하는 데스크톱 차트 분석 도구입니다.

- **주 차트 & 보조지표:** TradingView Lightweight Charts 5.0.8 (완전 로컬 내장, 외부 CDN 불필요)
- **실행 방식:** Rust 네이티브 서버 + GTK3/WebKitGTK 독립 데스크톱 앱(권장) 또는 Python 로컬 서버 + 브라우저 / Qt 창
- **안전 설계:** 주문을 실행하지 않는 조건 검토 전용 도구이며, 배포판에는 API 키·토큰·개인 관심종목·조회 캐시 DB·개발 기록이 포함되어 있지 않습니다. 내장 초기 데이터는 **합성 예시(실제 시세 아님)**입니다.

---

## 주요 기능

### 1. 5단계 진입 조건 점등 & 판단 근거 해설
- **5-Lamp 점등 스텝퍼:** 자료·봉 확정 → 추세 배열 → 기준선 돌파 → 거래량 확인 → 이탈 방어·RSI 5단계를 LED 점등과 단계별 진행률·대기 상태로 표시합니다.
- **통합 판정 & 자연어 로직 해설:** 메인 판단 카드와 우측 `판단 근거 ›` 상세 드로어의 등급을 하나로 통일하고, *"현재 왜 진입/관망/주의 상태인지"*를 구체적 수치와 함께 문장으로 설명합니다.
- **매수·매도 시그널 동시 추적:** A(추세 전환)·B(침체 반등)·돌파 전략과 R/H 저점 매수, 이탈·손절·추격 주의 신호를 함께 표시합니다.

### 2. 차트 직접 오버레이 & 우측 레이어 ON/OFF
- **우측 사이드 `차트 표시` 토글 카드:** `이평선 (SMA)` / `매물대` / `지지·저항·갭` / `진입 구간` / `추세 채널` / `프라이스 액션` 6개 레이어를 각각 ON/OFF 할 수 있으며 설정이 자동 저장됩니다.
- **차트 가로 오버레이:** 진입 적정 구간(기준선~추격 한계선), 지지·저항 슬림 밴드, 미채움/핵심 갭(돌파·지속·소진 갭)을 차트 전체 가로 밴드로 표시하고, 배지를 차트 내부에 배치해 우측 가격축·SMA 라벨과의 겹침을 방지합니다.
- **금액별 매물대 (Volume Profile):** 가격대별 거래량 비중(`%`), 추정 거래대금(`$B/$M` 또는 `₩조/억`), 가격 범위를 차트 좌측 그라데이션 바로 표시합니다.
- **추세 채널 & 프라이스 액션:** 상승·하락 평행 채널, 삼각수렴, 휩쏘·거짓 돌파·일일 반전(One-Day Reversal)·스프링·풀백 마커를 벡터 오버레이로 렌더링합니다.

### 3. 리스크 관리 & 멀티 타임프레임
- **실증 지표 배지:** 50일선 대비 ATR 이격 과열 경고, 기준 지수 대비 20일 상대강도(RS), 1R 포지션 사이징 및 ADR%, 2-Day Away 구조적 트레일링 스톱·라운드 넘버 회피 손절가를 제공합니다.
- **4시간봉(`H4`) 하위 주기 조기 신호 로그:** 4시간봉 조회 시 `15m · 1h` 하위 타임프레임의 선행 돌파·이탈 이벤트를 별도 로그로 요약합니다.
- **종목 계산 LRU 캐시:** 이미 분석한 종목을 다시 열 때 중복 연산을 생략해 종목 전환 속도를 유지합니다.
- **관심종목 & 섹터 관찰:** Yahoo 원격 티커 검색 및 직접 티커 추가, 미국 대형 섹터 ETF 11종 관찰과 스크리너를 지원합니다.

---

## 빠른 시작 (Quick Start)

### 방법 1. Rust 서버 + 독립 데스크톱 앱 (Linux 권장)

> 필요 환경: Rust (`cargo`), Python 3.11+ (초기 UI 자산 내장용), Linux GTK3 + WebKitGTK 4.1 개발 패키지

```bash
git clone https://github.com/gmparkingplace/ver2.git
cd ver2

# 1) 대시보드 UI 자산을 Rust 서버에 내장
python3 -B tools/embed-ui.py

# 2) Rust 서버 및 독립 데스크톱 앱 빌드
CARGO_TARGET_DIR="$PWD/rust/target" cargo build --release --manifest-path rust/Cargo.toml -p chart-assistant --bins
(cd rust/desktop && cargo build --release)

# 3) 데스크톱 앱 실행 (로컬 포트 기본 18735, 상태·localStorage 자동 보존)
bash chart-assistant.sh
```

- 포트를 바꾸려면 `CHART_PORT=18736 bash chart-assistant.sh`처럼 지정할 수 있습니다.
- 로컬 캐시 DB는 기본 `$PWD/logs/market-cache.sqlite3`에 자동 생성됩니다.

### 방법 2. Python 로컬 서버 + 브라우저 / Qt 창 (Linux · macOS · Windows)

> 필요 환경: Python 3.11+ (개발 테스트 실행 시 Node.js 22+ 선택)

```bash
git clone https://github.com/gmparkingplace/ver2.git
cd ver2
python3 setup.py
cp .local.example.json .local.json
bash start.sh
```

- Windows에서는 `python setup.py`, `.local.example.json`을 `.local.json`으로 복사한 뒤 `start.bat`을 실행합니다.
- 기본 브라우저 주소: `http://127.0.0.1:8734/chart-first.html`
- **설치 없이 합성 예시만 보기:** `python3 run.py --offline`
- **Python Qt 독립 창:** `python3 setup.py --desktop` 후 `bash desktop-qt.sh` (Windows: `desktop-qt.bat`)

---

## 데이터 공급처 및 선택 API 설정

### 기본 과거 봉 (별도 API 키 불필요)
- 주식·ETF·코인·지수의 일봉·주봉·월봉 및 5분~4시간봉은 기본적으로 **Yahoo Finance**를 조회합니다.
- 한국·미국 정규장 캘린더를 적용해 휴장일·단축장·서머타임과 봉 확정을 구분하며, 오류 봉 발견 시 정상 구간부터 재계산합니다.

### 토스 증권 실시간 체결 API (선택 · 배포판은 빈 값)
실시간 체결가 연동이 필요한 경우 [docs/TOSS.md](docs/TOSS.md)를 참고해 **본인 키**를 프로젝트 바깥 파일에 저장한 뒤 연결합니다.

```text
# toss-credentials.example.txt 형식
Client Id:
Client Secret:
```

```bash
python3 tools/configure-toss.py "/개인/설정/폴더/toss-credentials.txt"
```

- 키 파일은 외부 경로에만 보관되며 브라우저·Git에 저장되지 않습니다.
- `.local.json`, `logs/`, `work/`는 `.gitignore`로 제외됩니다.

### AI 중장기 사업 분석 (선택 기능)
- `scripts/research_supervisor.py` / `scripts/research_service.py`를 통해 로컬 프로세스로 실행됩니다.
- **개인정보 주의:** AI 분석 실행 시 선택한 자료나 근거 텍스트가 연결된 외부 AI 제공자(Codex CLI 또는 외부 API)로 전송될 수 있습니다. 계좌 정보·키·비공개 개인 문서를 분석 폴더에 넣지 마세요.

---

## 프로젝트 구조

```text
.
├── chart-assistant.sh          # Rust 서버 + 데스크톱 앱 실행기
├── rust/
│   ├── Cargo.toml              # Rust 서버 워크스페이스 (chart-assistant 등)
│   ├── app/                    # HTTP/SSE API 및 정적·내장 UI 서버
│   ├── desktop/                # GTK3 + WebKitGTK (wry/tao) 독립 창
│   ├── ui-assets/              # tools/embed-ui.py가 생성하는 내장 UI 크레이트
│   └── ...                     # 지표·패턴·시장 캘린더·캐시·실시간 크레이트
├── results/dashboard/          # 차트 프론트엔드 (Vanilla JS/CSS + Lightweight Charts)
├── scripts/                    # Python 서버·지표·패턴·수집·AI 분석 모듈
├── config/                     # 섹터 카탈로그 (sector-catalog*.json)
├── tools/                      # UI 내장(embed-ui.py)·배포판 빌드·보안 검사 도구
├── tests/                      # JS/Python 회귀 테스트 스위트
└── docs/                       # 기능 명세(FEATURES.md) 및 토스 연동 안내(TOSS.md)
```

---

## 개발 및 검증

```bash
# JS 지표·패턴·UI 회귀 테스트 (45개 스위트)
npm test

# Rust 서버 빌드 확인
CARGO_TARGET_DIR="$PWD/rust/target" cargo check --manifest-path rust/Cargo.toml -p chart-assistant --bins

# 공개 트리 보안·경로 누출 검사
python3 tools/check-public-tree.py
```

---

## 보안 및 면책 고지

- 이 저장소는 **정보 시각화 및 기술적 조건 검토 도구**이며, 투자 권유나 수익 보장을 목적으로 하지 않습니다.
- 장중 시세 및 지연 데이터는 공급처 사정에 따라 오차가 있을 수 있으며, 모든 투자 판단과 책임은 사용자 본인에게 있습니다.
- 보안 취약점 제보 및 키 관리 원칙은 [SECURITY.md](SECURITY.md)를 참고하세요.
