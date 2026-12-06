# 초보자 차트 보조기

주식·코인 차트에서 진입 조건, 저점 회복·상승, 플래그·삼각수렴, 지지·저항과 매물대를 확인하는 로컬 앱입니다. 데스크톱 PC용이며 모바일 사용은 지원하지 않습니다. 신호는 조건 검토를 위한 표시이며 주문을 실행하지 않습니다.

배포판에는 API 키·토큰·계좌/보유/매매 내역·관심목록·조회 캐시·개인 개발 기록을 포함하지 않습니다. 내장 차트는 **합성 예시 데이터이며 실제 시세가 아닙니다.**

## 설치와 실행

Python 3.11 이상을 권장합니다. 채팅 분석 도구와 개발 검사는 Node.js 22 이상이 필요합니다. 차트만 사용할 때 Node.js 설치는 필요하지 않습니다.

```bash
git clone https://github.com/gmparkingplace/Stock-Newbby.git
cd Stock-Newbby
python3 setup.py
cp .local.example.json .local.json
bash start.sh
```

Windows에서는 `python setup.py`, `.local.example.json`을 `.local.json`으로 복사한 뒤 `start.bat`을 실행합니다. 브라우저에서 `http://127.0.0.1:8734/chart-first.html`을 엽니다. 기본 브라우저 하나를 사용하며, 종료는 실행 터미널의 Ctrl+C입니다.

키 없이 실행하면 주식·코인은 yfinance로 조회합니다. 설치 없이 합성 예시만 보려면 `python3 run.py --offline`을 실행합니다. 월봉도 합성 예시이며 예측 자료가 아닙니다. 기본 포트를 사용 중이면 `python3 run.py --port 8735`로 변경합니다.

기본 과거 봉은 주식·코인·지수 모두 **Yahoo Finance**입니다. 일봉·주봉·월봉과 5분~4시간봉 전체에 적용하며, `.local.json`의 기본값은 `marketProvider: "yfinance"`, `h4Provider: "yfinance"`입니다. `h4Provider`는 이름과 달리 전체 분봉에 적용됩니다. 주·월봉은 Yahoo 일봉에서, 4시간봉은 Yahoo 60분봉 6개월 자료에서 집계합니다. Yahoo 오류 때 토스 봉으로 자동 대체하거나 공급처를 섞지 않습니다.

**토스는 기본적으로 지원 주식의 실시간 시세만 담당**합니다. 전 주기 실시간 시세를 지원하는 서버에서는 자동갱신이 켜진 최신 차트에서 구독하며 과거 보기·스크리너 복기·숨긴 탭에서는 해제합니다. 연결 상태는 봉의 확정을 뜻하지 않습니다. 실시간 체결가로 Yahoo OHLCV·기술 지표를 덮지 않습니다. Yahoo 조회는 `exchange-calendars`의 한국·미국 정규장 캘린더로 휴장일·단축장·서머타임과 봉 확정을 처리합니다. 캘린더는 실시간 거래소 운영 상태가 아니며, 시세 지연·확정봉 재조회 검사는 계속 적용됩니다.

야후 과거 봉에 가격·거래량 오류가 있으면 마지막 오류 봉 뒤의 정상 구간부터 지표·패턴을 다시 계산합니다. 상단 자료 안내와 출처 상세에 제외한 구간을 표시합니다. 최신 봉이 잘못됐거나 정상 자료가 부족하면 판단을 보류합니다.

야후 주식 4시간봉에서도 저점 매수·플래그·삼각수렴을 분석합니다. 거래소 개장 시각에 맞춘 봉을 사용하며 장 마감·주말·휴장·단축장·서머타임은 정상 간격으로 처리합니다. 조회 기간이 장중부터 시작하면 불완전한 첫 거래일을 제외하고 화면에 안내합니다. 실제 거래 봉이 누락되면 해당 구간 뒤에서 분석을 다시 준비합니다.

## 토스 API 설정 — 배포판은 빈 값

[토스 연결 안내](docs/TOSS.md)를 따라 **사용자 자신의 키**를 설정합니다. 빈 양식은 `toss-credentials.example.txt`입니다.

```text
Client Id:
Client Secret:
```

양식을 프로젝트 바깥의 개인 파일로 복사해 값을 입력한 뒤 경로를 등록합니다.

```bash
python3 tools/configure-toss.py "/개인/설정/폴더/toss-credentials.txt"
```

설정 후 서버를 다시 실행합니다. 키는 외부 파일에 남고 서버만 읽습니다. 브라우저·스킬·Git에 키를 넣지 않습니다. 키를 등록해도 기본 과거 봉은 yfinance이며, 토스 실시간 구독과 과거 봉 공급처는 별개입니다. 고급 호환 설정 `auto | toss | yfinance`와 우선 적용되는 환경변수 `CHART_MARKET_PROVIDER`·`CHART_H4_PROVIDER`는 남아 있습니다. `.local.json`, `logs/`, `work/`는 각 사용자의 로컬 설정·자료이며 배포에서 제외됩니다.

## 화면과 데스크톱 앱

짙은 회색 다크 화면과 둥근 차트 경계를 사용합니다. 선택은 파랑, 매수 조건은 초록, 홀드는 청록, 매도는 빨강, 관망은 중성색, 보류·주의는 주황이며 문구를 함께 표시합니다. 가격 상승 빨강·하락 파랑은 별도로 유지합니다. Pretendard 글꼴과 선형 아이콘은 앱에 포함되어 외부 요청 없이 표시됩니다.

차트의 가격·기본 지표를 먼저 표시하고 패턴은 뒤에서 계산합니다. 결과는 현재 종목·주기·자료와 일치할 때만 반영하며 확대 범위는 유지합니다. 패턴 오류가 나도 가격 차트는 유지합니다. 자동갱신 OFF에서도 이미 시작한 계산 결과는 받을 수 있지만 현재 잠정 판단의 안전 제한은 유지됩니다.

독립 창을 사용하려면 아래 두 가지 방법 중 하나를 선택합니다.

- **Rust 독립 데스크톱 앱 (Linux GTK3/WebKitGTK 4.1 권장):**
  ```bash
  python3 -B tools/embed-ui.py
  CARGO_TARGET_DIR="$PWD/rust/target" cargo build --release --manifest-path rust/Cargo.toml -p chart-assistant --bins
  (cd rust/desktop && cargo build --release)
  bash chart-assistant.sh
  ```
- **Python Qt 독립 창:** `python3 setup.py --desktop` 후 Linux/macOS는 `bash desktop-qt.sh`, Windows는 `desktop-qt.bat`을 실행합니다. PySide6 설치는 선택 사항이며 기본 브라우저 실행(`bash start.sh`)도 계속 지원합니다.

기존 사용자는 업데이트 후 앱·서버를 완전히 종료하고 다시 실행합니다.

## 주요 기능

- 일봉·주봉·월봉·5/15/30분봉·1/2/4시간봉과 과거 기준일 비교
- A 추세 전환·B 침체 반등·돌파 전략, A/B 신호 이후 최대 3봉 검토
- R 저점 회복·재시험·반등 돌파, H 높은 저점·중간 고점 돌파
- SMA/EMA/WMA 20·60·120·200, 볼린저밴드·돈치안 채널
- RSI·ATR·거래량·MACD·OBV, 금액별 매물대
- 최근 3개월 플래그·삼각수렴 영역, 지지·저항 돌파와 사건 이력
- 관심종목과 서버 일봉 패턴 감시, 로컬 채팅 제어·저장 자료 분석
- 미국 대형 섹터 ETF 11종 관찰과 등록 업종·소형주 스크리너. IWM은 소형주 비교 기준입니다. 관찰판은 저장된 Yahoo 확정 일봉만 읽으며 일괄 수집하지 않습니다. 섹터 수치 계산에는 별도 로컬 Rust 실행기가 필요합니다. 검증된 소스를 갖고 있다면 `python3 tools/install-sector-engine.py --engine-root /path/to/chart-entry-rs/sector`로 설치합니다. 실행 중 자동 빌드나 다운로드는 하지 않습니다.

`.local.example.json`은 공유 캐시와 패턴·감시 기능을 활성화하는 예시입니다. 서버 감시는 화면 자동갱신과 별도이며 등록·시작해야 작동합니다. 저점 매수는 기본 화면의 **추세추종 | 저점 매수**에서 선택하고 세부 조건은 **표시 설정**, 근거·자료는 **상세 보기**에서 확인합니다. 관심목록은 카테고리 아래 **종목 추가**로 등록합니다. 용어 설명은 `?`에서 확인합니다.

앱은 수집 시각·판단 봉·확정 여부를 구별합니다. 장중 판단은 잠정이며 공급처 지연을 보증하지 않습니다. 캐시 분석을 실시간 시세로 표시하지 않습니다. 신호의 수익성은 검증되지 않았습니다.

## AI 사업 분석 — 선택 기능과 전송 주의

`run.py`와 데스크톱 앱은 `scripts/research_supervisor.py`를 통해 `scripts/research_service.py`를 별도 로컬 프로세스로 시작하고 종료 시 함께 정리합니다. 서비스는 `127.0.0.1`의 별도 포트를 사용하며 실패해도 차트는 계속 동작합니다. **로컬 서비스라는 뜻이지 AI 추론까지 로컬이라는 뜻은 아닙니다.** `--offline`도 AI 실행을 차단하는 보안 설정은 아닙니다.

- 최초 화면·종목 전환·패널 열기는 해당 종목의 저장 분석을 자동으로 읽을 뿐 새 AI를 실행하지 않습니다. 종목별 캐시와 요청·작업 식별자를 확인해 다른 종목이나 늦은 응답이 현재 화면을 덮지 않게 합니다. 자료 확인 시각과 저장 분석 기준 시각은 별도입니다.
- **AI 분석 실행**을 누르면 공시·재무·시장·상대 성과·발표 자료를 수집하고 분석합니다. **자료 새로 수집**을 끄면 최근 수집 자료를 재사용할 수 있지만 AI 생성 자체는 실행됩니다. 미국 주식 중심이며 자료가 없는 종목의 분석을 보장하지 않습니다.
- 화면 실행의 기본 연결은 **Codex CLI**입니다. `setup.py`는 고정 Python 의존성을 설치하지만 Codex CLI·로그인·로컬 모델을 설치하거나 계정을 제공하지 않습니다. Codex CLI를 별도로 설치·로그인해야 하며 계정 사용량·요금·한도를 따릅니다. Gemini 전용 실행 경로는 없습니다.
- 하락·기준·상승의 동일 미래 평가일 시나리오와 실적·순현금·희석후 주식수·미래 배수 가정을 표시합니다. 서버가 주당가치를 재계산하며 근거 부족은 이유로 남깁니다. 현재 관측 배수가 있으면 같은 미래 실적에 현재 배수를 유지한 가격과 미래 배수 적용 가격의 차이도 표시합니다. 이전 저장 결과에 없는 시나리오는 자동으로 채우지 않습니다.
- 차트 기술 신호는 독립입니다. AI 요약을 함께 표시해도 매수·매도 코드를 바꾸지 않고, 현재 AI와 과거 차트를 합치지 않습니다. 인용 식별자·산술 검증은 사업 전망·미래 배수의 타당성이나 수익을 보증하지 않습니다. DCF·사업별 합산·시장 목표가 비교는 미구현입니다.

**개인정보:** 폴더 불러오기나 허용 경로에서 가져온 개인 텍스트·문단·출처 정보도 분석 근거에 포함될 수 있습니다. 가져오기는 로컬 저장 동작이지만, 이후 Codex 또는 외부 AI로 분석하면 **선택 폴더의 텍스트를 포함한 개인 자료가 해당 AI 제공자에게 전송될 수 있습니다.** 읽기 전용 실행·임시 폴더·루프백 주소는 이 전송을 막거나 자동 익명화하지 않습니다. 계좌 정보·키·개인 식별정보·비공개 문서를 넣지 말고, 실행 전 자료와 제공자의 보관·학습·요금 정책을 확인하세요. 무조건 로컬 전용이거나 무료인 기능이 아닙니다.

기본 저장소는 `work/ai-research/evidence.sqlite`입니다. CLI는 `--provider codex | local | external`을 지원합니다. `local`은 사용자가 별도로 준비한 OpenAI 호환 모델 서버, `external`은 해당 제공자 API와 키 환경변수가 필요합니다. 연결 설정은 `work/ai-research/ai-config.json`이며 키 값 대신 환경변수 이름을 사용합니다. 설정 이름이 `local`이어도 실제 `base_url`과 서버의 데이터 처리 정책을 확인해야 합니다. 화면 실행은 이 CLI 선택과 별개로 Codex를 사용합니다.

```bash
# 준비한 저장 근거로 요청서를 만들기: 이 명령 자체는 AI를 호출하지 않음
.venv/bin/python scripts/research_analyze.py --ticker AAPL --export work/ai-research/out
# 저장 근거로 명시적 Codex 분석 실행: 외부 전송·사용량 발생 가능
.venv/bin/python scripts/research_analyze.py --ticker AAPL --provider codex
```

내보낸 요청서를 외부 AI에 붙여넣는 경우에도 같은 전송 주의가 적용됩니다. 분석 저장소·원문 캐시·요청서·응답·개인 경로 설정은 Git이나 배포물에 넣지 않습니다.

## 채팅 스킬

```bash
python3 tools/install-chart-skill.py
# 기존 설치본 갱신:
python3 tools/install-chart-skill.py --update
```

Codex에서 `$chart-assistant`로 호출합니다. 화면 제어에는 실행 중인 서버와 차트 탭이 필요합니다. 저장 자료 R/H 분석은 서버·브라우저 없이 실행합니다.

```bash
python3 skills/chart-assistant/scripts/chartctl.py low --symbol BTC-USD --tf H4
```

조회한 캐시가 먼저 있어야 합니다. 설치된 스킬을 직접 실행할 때에는 `low --project "/프로젝트/폴더"`를 지정합니다. 스킬은 키와 주문 권한을 갖지 않습니다.

## 개발과 재배포

```bash
python3 setup.py --dev
npm test
.venv/bin/python -m pytest -q
python3 tools/build-package.py
python3 tools/verify-package.py
```

개발 작업본에서 개인 자료 없는 배포 트리를 만들려면 `python3 tools/build-public-release.py --output /새/배포/폴더`를 실행합니다. 기존 파일이 있는 폴더에는 덮어쓰지 않습니다. 배포 ZIP은 로컬 설정·키·로그를 제외합니다.

화면: `results/dashboard/chart-first.html`, 서버: `scripts/serve_dashboard.py`, 저점 모델: `results/dashboard/low-structure-rules.js`, 기능 계약: [docs/FEATURES.md](docs/FEATURES.md). 차트 라이브러리 출처는 `results/dashboard/lib/SOURCE.txt`입니다.

Yahoo 주식 4시간봉에서도 수평 지지·저항을 계산하고 차트에 표시합니다. 플래그·삼각수렴 목록의 `과거` 항목을 선택하면 확인 당시의 봉과 구조를 볼 수 있습니다. 최신 봉에 유효한 구조가 없는 경우에는 현재 구조 없음으로 표시합니다.

## 보안

외부 웹사이트의 로컬 서버 요청과 폴더 밖 파일 접근을 차단합니다. 키·개인 자료는 저장소에 올리지 않습니다. 지원 범위와 신고 방법은 [보안 안내](SECURITY.md)를 확인하세요.
