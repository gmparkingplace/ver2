# 원장·내보내기 파일 경계

독립 `[workspace]`인 `chart-ledger-export`다. 원장·거래·해설의 값 계산은 기존 `chart-trades-journal`에 맡기고, 이 crate는 디렉터리·파일명·내용 서식·쓰기 방식만 담당한다. 루트 작업공간·앱·화면·설치본에는 연결하지 않았다.

## 공개 API

모든 결과 디렉터리는 `&Path` 명시 인자다. 환경변수·홈·설정·DB를 찾아보거나 디렉터리를 자동 생성하지 않는다. 상위 호출자가 CLI 또는 환경변수에서 읽어 원본 `RES`에 해당하는 디렉터리를 주입한다.

| API | 입력과 반환 | 동작 |
| --- | --- | --- |
| `write_ledger(dir, rows)` | `&Path`, `&[Value]` → `io::Result<usize>` | `ledger.jsonl`에 새 ID 행을 append하고 `ledger_table.md`를 덮어씀. 추가 행 수 반환 |
| `render_ledger_table(rows)` | `&[Value]` → `io::Result<String>` | 원장 표 전체 문자열 |
| `write_trades_summary(dir, rows)` | `&Path`, `&[Value]` → `io::Result<()>` | `trades_summary.md` 덮어쓰기 |
| `render_trades_summary(rows)` | `&[Value]` → `io::Result<String>` | 원본 초기자본 10,000 표기의 거래 요약. 각 행은 `{strategy, stats}` |
| `write_commentary(dir, ledger_filename, rows)` | `&Path`, `&str`, `&[Value]` → `io::Result<PathBuf>` | 완성된 해설 기록을 대응 파일에 덮어쓰기 |
| `commentary_filename(ledger_filename)` | `&str` → `io::Result<String>` | 파일명 내 모든 `ledger`를 `commentaries`로 치환 |
| `ledger_files(dir)` | `&Path` → `io::Result<Vec<PathBuf>>` | `ledger_*.jsonl` 정렬 우선, 없으면 존재하는 `ledger.jsonl` 하나 |
| `render_json(value)` | `&Value` → `io::Result<String>` | Python JSON 공백·키 삽입 순서·정수/소수·유니코드 유지 |
| `render_commentary_prompt(event)` | `&Value` → `io::Result<String>` | 원본 프롬프트 문자열 |
| `write_prompt_file(dir, token, prompt)` | `&Path`, `&str`, `&str` → `io::Result<PathBuf>` | `tmp{token}.txt`, 배타 생성, 끝 개행 없음 |
| `with_prompt_file(dir, token, prompt, consume)` | 수신 클로저 → `io::Result<T>` | 정상 반환·오류 반환 모두 파일 회수. 외부 프로세스 호출 없음 |

`rows`의 JSON 키는 삽입 순서로 전달해야 한다. 원장 `event_id`는 원본 계산에서 생성하는 문자열이다. 해설 기록은 `event_id`, `backend`, `model`, `commentary`, `generated_at` 순서다. `generated_at`은 호출자가 선택한 문자열이며 이 crate가 벽시계를 읽지 않는다.

## 계산 재사용

- 원장 값: `chart_trades_journal::journal::build(input)?["events"]`.
- 거래 통계: `chart_trades_journal::trades::build(rows, sig_col, options, false)?[1]`. 사이징은 동일 API의 마지막 인자를 `true`로 한다. 백테스트는 기존 `trades::backtest`를 그대로 쓴다. 이 crate에 계산식을 복제하지 않았다.
- 해설 기록: `chart_trades_journal::commentary::record(event, generated_at)`.
- 표 안 Python 객체·숫자 표기는 기존 `repr`·`text`, JSON 숫자 표기는 기존 `chart-json-compat`을 재사용한다.
- 검증용 실행 파일만 `journal_input`, `trade_rows`를 받아 위 계산을 호출한다. 제품 앱/CLI 연결은 아니다.

## 경로·파일 내용 규칙

1. 원본 `RES` 대신 `dir`만 받는다. `results/exp002`를 자동 선택하거나 탐색하지 않는다. 없는 디렉터리는 오류다.
2. 원장은 기존 파일을 바꾸지 않고 append한다. 기존 ID만 제외하므로 같은 호출 안의 중복 ID는 모두 기록한다. 기존 끝 개행이 없어도 보충하지 않는다. 원장 입력 순서를 날짜로 다시 정렬하지 않는다.
3. 원장 표는 누적 원장이 아닌 이번 `rows` 전부로 덮어쓴다. 제목·표 머리·정렬 구분행·공백·끝 LF를 보존한다. 파이프·개행 문자열을 Markdown 이스케이프로 바꾸지 않는다.
4. 거래 요약·해설은 덮어쓰기다. 원장 0행은 빈 JSONL 파일, 해설 0행은 LF 한 바이트다. 표와 거래 요약은 끝 LF가 있다.
5. UTF-8, BOM 없음, LF를 사용한다. 검증한 환경은 Linux다. Windows 원본 기본 텍스트 모드의 CRLF 변환은 검증하지 않았다.
6. 해설 파일명은 전체 치환이다. 예: `ledger_ledger_한글🙂.jsonl` → `commentaries_commentaries_한글🙂.jsonl`. 파일명 인자에는 디렉터리 성분을 허용하지 않아 명시 디렉터리를 이탈하지 않는다.
7. Python 임시 프롬프트 이름의 무작위 부분 대신 호출자가 고유 `token`을 준다. `create_new`로 충돌을 오류로 반환한다. 원본 무작위 이름 재시도·임시 위치 자동 선택·외부 모델 실행은 이식하지 않는다.

## 검증 재실행

프로젝트 루트에서 실행한다. 의존성 추가 설치 없이 기존 캐시만 사용한다.

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo build --offline --locked --manifest-path rust/ledger-export/Cargo.toml
PYTHONDONTWRITEBYTECODE=1 .venv/bin/python -B rust/ledger-export/verification/compare.py
cargo test --offline --locked --manifest-path rust/ledger-export/Cargo.toml
cargo fmt --check --manifest-path rust/ledger-export/Cargo.toml
cargo clippy --offline --locked --manifest-path rust/ledger-export/Cargo.toml --all-targets -- -D warnings
```

결과: 원본 두 번과 **39/39사례·59파일 전체 바이트 일치**, Rust 계약 시험 **14 통과·0 실패·0 무시**, fmt·clippy 성공. 상세는 [검증 기록](VERIFICATION.md), [대조 보고서](verification/comparison-report.json), [파일 지문](SHA256SUMS)에 있다.

실제 결과 폴더 쓰기, 앱/CLI 연결, 외부 모델 호출, 동시 쓰기·잠금은 미검증이다. `rust-anything gate`는 메타파일이 없어 종료 코드 2이며 통과가 아니다.
