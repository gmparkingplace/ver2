# 토스증권 연결

배포 기본값은 미설정입니다. `toss-credentials.example.txt`의 Client Id·Client Secret은 비어 있습니다. 외부 개인 파일에 자신의 값을 입력하고 `python3 tools/configure-toss.py "/키/파일/경로"`로 등록하거나 `TOSS_CREDENTIALS_FILE` 환경변수에 파일 경로를 지정합니다.

`.local.json`은 외부 파일 경로만 저장합니다. 토큰은 서버 메모리에만 보관합니다. 설정 도구는 인증하지 않으며 실제 시세 요청이 시작되면 서버가 인증합니다. 브라우저에는 인증 정보를 전달하지 않습니다. 계좌·보유·주문 API는 지원하지 않습니다.

## 과거 봉과 실시간 시세 분리

- **기본 과거 봉은 모두 Yahoo Finance**입니다. 주식·코인·지수의 일·주·월봉과 5분~4시간봉에 적용합니다. 키를 등록해도 이 기본값은 바뀌지 않습니다. `marketProvider: "yfinance"`, `h4Provider: "yfinance"`이며 후자는 전체 분봉 설정입니다.
- 주·월봉은 Yahoo 일봉에서, H4는 Yahoo 60분봉 6개월 자료에서 집계합니다. 기본 경로는 토스 1분봉 최초 이력 수집을 실행하지 않습니다. Yahoo 오류를 토스 봉으로 자동 대체하지 않으며 저장 자료도 공급처별로 분리합니다.
- **토스는 기본적으로 지원 국내·미국 주식의 실시간 시세를 담당**합니다. 자동갱신이 켜진 현재 분봉 화면에서만 연결하며 일·주·월봉·과거 보기·숨긴 탭에서는 해제합니다. 서버 WebSocket 수신을 화면에 SSE로 전달합니다. 같은 종목의 체결 시세·수신 시각과 봉 판단용 가격은 구별하며 Yahoo OHLCV나 기술 지표에 실시간 체결가를 합치지 않습니다. 틱과 캔들·지표의 원자적 동기화는 보장하지 않습니다.
- 고급 호환 설정 `auto | toss | yfinance`는 유지하며 `CHART_MARKET_PROVIDER`·`CHART_H4_PROVIDER`가 파일 설정보다 우선합니다. 명시적으로 토스 과거 봉을 선택하면 기존 수집 경로를 사용합니다. 토스 조회 실패를 Yahoo 봉으로 자동 대체하지 않습니다.

서버 하나에서 WebSocket 연결을 공유합니다. 429 응답의 재시도 시각과 백오프를 따릅니다. 키·권한·허용 IP·공급처 설정을 변경한 뒤에는 서버를 다시 실행합니다. 화면 자동갱신과 서버 감시는 별도이며 감시는 시작/일시정지 설정을 사용합니다.

## AI와 개인정보

토스 키는 AI 분석용 인증이 아닙니다. 화면의 AI 분석 실행은 별도 설치·로그인한 Codex CLI를 사용하며 해당 계정의 사용량·요금·한도를 따릅니다. 로컬 분석 서비스가 떠 있다고 로컬 모델만 사용하는 것은 아닙니다. 선택 폴더나 허용 경로에서 가져온 개인 텍스트·문단도 분석 근거가 되며 **AI 실행 때 Codex 또는 선택한 외부 AI 제공자에게 전송될 수 있습니다.** 키·계좌 정보·개인 식별정보·비공개 문서를 가져오지 말고 제공자의 자료 처리 정책을 확인하세요. 기능 전체가 무료·로컬 전용이라는 보증은 없습니다. 자세한 실행·저장 결과 계약은 [기능 안내](FEATURES.md)를 확인하세요.

공식 명세: [REST](https://openapi.tossinvest.com/openapi-docs/latest/openapi.json), [WebSocket](https://openapi.tossinvest.com/openapi-docs/latest/asyncapi.json), [연동 안내](https://openapi.tossinvest.com/openapi-docs/overview.md).
