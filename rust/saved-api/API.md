# 저장 자료 열람 서버

`chart-assistant serve --saved-db <DB절대경로> [--catalog <카탈로그절대경로>] [--provider yfinance|toss] [--port 0]`. 시작 시 `http://127.0.0.1:<포트>` 한 줄을 출력한다. DB 열람 동의와 실제 수집 동의는 다르다. 이 모드는 `MarketStore::open`, 수집기, 개인 설정, 감시·연구 서비스, 설치 경로를 호출하지 않는다. 경로가 없어도 DB와 부모 폴더를 만들지 않는다. 조회 시 해당 파일의 현재 버전만 읽는다. `--pattern-db`(설정 쓰기 가능), `--offline`과 함께 쓸 수 없다.

- GET `/api/screener/frames?codes=…`: 기본 `yfinance` 저장 일봉. `toss`는 다른 공급처로 대체하지 않는다.
- POST `/api/screener/prepare`: 원본의 메서드·질의·명시 헤더·전송·본문·중복 키·코드·공급처 검사 순서를 보존한다. 유효한 `yfinance` 요청도 이 모드에서는 수집기 없음으로 **503 `prepare-unavailable`**, 같은 코드의 3초 안 재시도는 429 `prepare-duplicate`와 `Retry-After: 3`. `toss`는 409 `unsupported-provider-mode`. 합성 수집기의 성공과 실제 수집 연결은 별도 검산이다.
- `--catalog`로 명시한 경우에만 `/api/sector-explorer/v2/catalog|overview|node`를 연다. 목록은 카탈로그만 읽으며 DB·달력·조회 시계를 호출하지 않는다. 경로는 실행 파일의 빌드 장소에서 찾지 않는다. 명시하지 않으면 이 접두사의 요청은 404 `sector-explorer-disabled`다. 저장 조회에서 차트나 연구 작업을 시작하지 않는다.
- PUT은 같은 처리기에서 405, HEAD는 정적 404, 디스크 DB는 받은 파일을 그대로 사용한다. `Server`는 원본의 호환 헤더이고 `Date`는 실제 HTTP 시각이다. `saved_clock <DB절대경로> <카탈로그절대경로또는-> <공급처> <고정UTC>`는 본문 시계만 고정하는 개발용 예제(포트 0)다. 개인 설정이나 외부 자료를 넣지 않는다.

원본 기준: [스크리너](../verification/screener-http/QUESTIONS.md) · [스크리너 라이브러리](../screener-data/API.md) · [탐색 라이브러리](../sector-explorer/API.md). 실제 화면·외부 조회·설치 전환은 이 접점에 포함하지 않는다.
