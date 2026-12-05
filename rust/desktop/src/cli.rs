//! 실행 인자 해석.
//!
//! 서버 실행 파일 경로는 하드코딩하지 않는다. `--server` 인자 또는
//! `CHART_ASSISTANT_SERVER` 환경 변수로만 받는다.
//! 상태(단일 인스턴스)와 내보내기 경로도 `--state-dir`·`--export-dir`로만 받고
//! 사용자 홈 등 암묵적 경로를 쓰지 않는다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::export::ExportKind;

pub const DEFAULT_TITLE: &str = "차트 보조기";
pub const DEFAULT_WIDTH: u32 = 1280;
pub const DEFAULT_HEIGHT: u32 = 800;
pub const DEFAULT_SERVER_TIMEOUT_MS: u64 = 15_000;
pub const DEFAULT_PAGE_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_CSV_ENDPOINT: &str = "/api/package";

const MIN_WIDTH: u32 = 320;
const MIN_HEIGHT: u32 = 240;
const MAX_SIZE: u32 = 7_680;
const MAX_TIMEOUT_MS: u64 = 600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageScheme {
    File,
    Chart,
}

#[derive(Debug, Clone)]
pub struct Args {
    /// `--offline` 이면 None 이다(서버 자식 없이 페이지 로드).
    pub server: Option<PathBuf>,
    pub offline: bool,
    pub app: bool,
    pub db: Option<PathBuf>,
    /// 앱 모드에서 서버에 `--yahoo-live`를 넘긴다.
    pub live: bool,
    /// 앱 모드에서 서버의 Yahoo 요청 상한을 바꾼다(1..=500).
    pub yahoo_budget: Option<u32>,
    /// 앱 모드에서 서버에 넘길 섹터 카탈로그 절대경로.
    pub catalog: Option<PathBuf>,
    /// 서버 고정 포트(1..=65535). 지정하지 않으면 0(임시 포트)을 사용한다.
    pub port: Option<u16>,
    /// 앱 모드에서 내장 UI 대신 이 폴더의 정적 페이지를 서버 루트로 연다.
    pub static_root: Option<PathBuf>,
    /// 오프라인은 file, 기존 서버+로컬 페이지는 chart가 기본이다.
    pub page_scheme: PageScheme,
    /// 사용자가 크기를 명시했는지. 창 상태 복원보다 명시 값이 우선한다.
    pub width_given: bool,
    pub height_given: bool,
    pub server_args: Vec<String>,
    pub page: Option<PathBuf>,
    /// `--page` URL에 덧붙일 추가 질의(키, 값) 쌍.
    pub page_params: Vec<(String, String)>,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub server_timeout: Duration,
    pub page_timeout: Duration,
    /// 단일 인스턴스 잠금·IPC 폴더. 없으면 단일 인스턴스 기능을 끈다(홈 기본값 없음).
    pub state_dir: Option<PathBuf>,
    /// 내보내기 폴더. 없으면 내보내기를 끈다(홈 기본값 없음).
    pub export_dir: Option<PathBuf>,
    /// 페이지 로드 완료 뒤 1회 내보낼 형식 목록(검증·자동화용).
    pub export_on_ready: Vec<ExportKind>,
    /// CSV로 쓸 서버 자료 엔드포인트.
    pub csv_endpoint: String,
}

#[derive(Debug)]
pub enum Parsed {
    Run(Args),
    Help,
    Version,
}

pub const USAGE: &str = "\
사용법: chart-assistant-desktop --server <실행 파일> [옵션]

Rust 데스크톱 셸. `serve --offline --port 0` 계열 Rust 서버를 자식 프로세스로
띄우고, 표준 출력의 `http://127.0.0.1:<포트>` 주소를 읽어 로컬 페이지를 표시한다.
업무 로직 JS는 넣지 않는다.

필수:
  --server <경로>        서버 실행 파일(예: rust/target/debug/chart-assistant)
                         없으면 환경 변수 CHART_ASSISTANT_SERVER 를 쓴다.
                         --offline 이면 생략할 수 있다(서버 자식을 띄우지 않는다).
앱 모드:
  --app                  서버 내장 TradingView 화면을 http://127.0.0.1:<포트>/ 루트에서 연다.
  --db <절대경로>       --app 필수. 존재하는 공유 SQLite DB(상대경로 거부).
                         자식 인자: serve --port 0 --ui --shared-db <절대경로>
                         --offline·--page·--page-param·--page-scheme·--server-arg와 충돌.
페이지:
  --page-scheme <스킴>   chart 또는 file. 오프라인 기본 file, 기존 온라인 기본 chart.
                         wasm fetch가 필요한 오프라인 UI는 chart를 지정한다.
  --page <경로>          로컬 HTML 파일. 주면 파일을, 안 주면 내장 최소 HTML을 띄운다.
                         페이지 주소에는 ?server=<서버 주소> 가 붙는다.
  --page-param <키=값>   페이지 주소에 덧붙일 질의. 여러 번 쓸 수 있다(예: demo=1).
  --offline              자식 서버 없이 --page(예: rust/renderer/web/offline.html)를
                         file://로 직접 로드한다. CSV 내보내기는 서버가 필요해 금지된다.
  --live                 --app 전용. 서버에 --yahoo-live를 넘겨 실제 Yahoo 수집을 켠다.
  --yahoo-budget <N>     --live 요청 상한(1..=500, 기본 200). 생략하면 서버 기본 3이다.
  --catalog <절대경로>   --app 전용. 서버의 섹터 카탈로그 JSON 경로(섹터 탐색 활성화).
  --static-root <절대경로> --app 전용. 내장 UI 대신 이 폴더의 정적 페이지를 서버 루트로 연다.
창:
  --title <제목>         창 제목 (기본: 차트 보조기)
  --width <픽셀>         창 너비 (기본: 1280, 320..=7680)
  --height <픽셀>        창 높이 (기본: 800, 240..=7680)
서버:
  --server-arg <인자>    서버 기본 인자 뒤에 덧붙일 인자. 여러 번 쓸 수 있다.
  --server-timeout-ms <밀리초>  서버 주소 대기 한도 (기본: 15000)
  --page-timeout-ms <밀리초>    페이지 로드 완료 대기 한도 (기본: 30000)
단일 인스턴스:
  --state-dir <폴더>     잠금 파일·유닉스 소켓을 둘 폴더. 지정해야 단일 인스턴스가 켜진다.
                         사용자 홈을 암묵적으로 쓰지 않으므로 기본값이 없다.
내보내기:
  --export-dir <폴더>    PNG·CSV를 쓸 폴더.
  --export-on-ready <목록>  페이지 로드 완료 뒤 1회 내보내기. 예: png,csv
  --csv-endpoint <경로>  CSV로 쓸 서버 자료 경로 (기본: /api/package)
기타:
  -h, --help             이 도움말
  -V, --version          버전

서버 기본 인자: serve --offline --port 0
종료 코드:
  0  창 닫기 요청으로 정상 종료(서버 자식 회수) 또는 기존 인스턴스에 포커스 전달
  2  인자·환경 오류 또는 창 생성 실패
  3  서버 기동 실패(최초 실패/종료 뒤 1회 재기동까지 실패)
  4  페이지 로드 완료 신호를 시간 안에 받지 못함
  5  단일 인스턴스 IPC 실패(잠금 소유 프로세스가 응답하지 않음)
";

impl Args {
    /// 앱 기본은 원본 차트 화면이며, 외부 Yahoo 수집은 `--live`에서만 요청한다.
    pub fn child_args(&self) -> Vec<String> {
        let port_str = self.port.unwrap_or(0).to_string();
        if self.app {
            let mut argv = vec!["serve".into(), "--port".into(), port_str];
            match &self.static_root {
                Some(root) => {
                    argv.push("--static".into());
                    argv.push(root.to_string_lossy().into_owned());
                }
                None => argv.push("--ui".into()),
            }
            argv.extend([
                "--shared-db".into(),
                self.db
                    .as_ref()
                    .expect("파싱 시 DB 확인")
                    .to_string_lossy()
                    .into_owned(),
            ]);
            if self.live {
                argv.push("--yahoo-live".into());
                argv.push("--yahoo-budget".into());
                argv.push(self.yahoo_budget.unwrap_or(200).to_string());
            }
            if let Some(catalog) = &self.catalog {
                argv.push("--catalog".into());
                argv.push(catalog.to_string_lossy().into_owned());
            }
            argv
        } else {
            let mut argv = vec![
                "serve".into(),
                "--offline".into(),
                "--port".into(),
                port_str,
            ];
            argv.extend(self.server_args.iter().cloned());
            argv
        }
    }
}

pub fn parse(raw: Vec<OsString>) -> Result<Parsed, String> {
    let mut server: Option<PathBuf> = None;
    let mut page: Option<PathBuf> = None;
    let mut page_params: Vec<(String, String)> = Vec::new();
    let mut title: Option<String> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut width_given = false;
    let mut height_given = false;
    let mut offline = false;
    let mut app = false;
    let mut db: Option<PathBuf> = None;
    let mut live = false;
    let mut yahoo_budget: Option<u32> = None;
    let mut catalog: Option<PathBuf> = None;
    let mut static_root: Option<PathBuf> = None;
    let mut page_scheme = None;
    let mut server_args: Vec<String> = Vec::new();
    let mut server_timeout_ms: Option<u64> = None;
    let mut page_timeout_ms: Option<u64> = None;
    let mut state_dir: Option<PathBuf> = None;
    let mut export_dir: Option<PathBuf> = None;
    let mut export_on_ready: Option<Vec<ExportKind>> = None;
    let mut port: Option<u16> = None;
    let mut csv_endpoint: Option<String> = None;

    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.to_str() else {
            return Err(format!("UTF-8 이 아닌 인자: {arg:?}"));
        };
        match text {
            "-h" | "--help" => return Ok(Parsed::Help),
            "-V" | "--version" => return Ok(Parsed::Version),
            "--offline" => offline = true,
            "--app" => app = true,
            "--db" => db = Some(PathBuf::from(next_value(&mut iter, "--db")?)),
            "--live" if !live => live = true,
            "--catalog" if catalog.is_none() => {
                catalog = Some(PathBuf::from(next_value(&mut iter, "--catalog")?));
            }
            "--static-root" if static_root.is_none() => {
                static_root = Some(PathBuf::from(next_value(&mut iter, "--static-root")?));
            }
            "--yahoo-budget" if yahoo_budget.is_none() => {
                let raw = next_value(&mut iter, "--yahoo-budget")?;
                if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(format!(
                        "--yahoo-budget 는 1..=500 정수여야 합니다: {raw:?}"
                    ));
                }
                let value = raw
                    .parse::<u32>()
                    .map_err(|_| format!("--yahoo-budget 는 1..=500 정수여야 합니다: {raw:?}"))?;
                if !(1..=500).contains(&value) {
                    return Err(format!(
                        "--yahoo-budget 는 1..=500 범위여야 합니다: {value}"
                    ));
                }
                yahoo_budget = Some(value);
            }
            "--page-scheme" => {
                page_scheme = Some(match next_value(&mut iter, "--page-scheme")?.as_str() {
                    "chart" => PageScheme::Chart,
                    "file" => PageScheme::File,
                    other => {
                        return Err(format!(
                            "--page-scheme 은 chart 또는 file이어야 합니다: {other}"
                        ))
                    }
                });
            }
            "--server" => {
                server = Some(PathBuf::from(next_value(&mut iter, "--server")?));
            }
            "--page" => {
                page = Some(PathBuf::from(next_value(&mut iter, "--page")?));
            }
            "--page-param" => {
                let value = next_value(&mut iter, "--page-param")?;
                let (key, value) = value
                    .split_once('=')
                    .ok_or_else(|| format!("--page-param 은 키=값 형식이어야 합니다: {value:?}"))?;
                if key.is_empty() || key.contains(['&', '?', '#', '=']) {
                    return Err(format!("--page-param 키가 올바르지 않습니다: {key:?}"));
                }
                page_params.push((key.to_owned(), value.to_owned()));
            }
            "--title" => {
                title = Some(next_value(&mut iter, "--title")?);
            }
            "--width" => {
                width = Some(parse_size(&next_value(&mut iter, "--width")?, "--width")?);
                width_given = true;
            }
            "--height" => {
                height = Some(parse_size(&next_value(&mut iter, "--height")?, "--height")?);
                height_given = true;
            }
            "--server-arg" => {
                server_args.push(next_value(&mut iter, "--server-arg")?);
            }
            "--server-timeout-ms" => {
                server_timeout_ms = Some(parse_timeout(
                    &next_value(&mut iter, "--server-timeout-ms")?,
                    "--server-timeout-ms",
                )?);
            }
            "--page-timeout-ms" => {
                page_timeout_ms = Some(parse_timeout(
                    &next_value(&mut iter, "--page-timeout-ms")?,
                    "--page-timeout-ms",
                )?);
            }
            "--state-dir" => {
                let value = next_value(&mut iter, "--state-dir")?;
                state_dir = Some(nonempty_dir_arg(&value, "--state-dir")?);
            }
            "--port" => {
                let value = next_value(&mut iter, "--port")?;
                let parsed: u16 = value
                    .parse()
                    .map_err(|_| format!("--port 는 1..=65535 정수여야 합니다: {value}"))?;
                if parsed == 0 {
                    return Err("--port 는 1..=65535 정수여야 합니다: 0".into());
                }
                port = Some(parsed);
            }
            "--export-dir" => {
                let value = next_value(&mut iter, "--export-dir")?;
                export_dir = Some(nonempty_dir_arg(&value, "--export-dir")?);
            }
            "--export-on-ready" => {
                let value = next_value(&mut iter, "--export-on-ready")?;
                export_on_ready = Some(parse_export_kinds(&value)?);
            }
            "--csv-endpoint" => {
                let value = next_value(&mut iter, "--csv-endpoint")?;
                if !value.starts_with('/') || value.contains([' ', '?', '#']) {
                    return Err(format!(
                        "--csv-endpoint 는 `/`로 시작하는 경로여야 합니다(공백·?·# 금지): {value}"
                    ));
                }
                csv_endpoint = Some(value);
            }
            other if other.starts_with('-') => {
                return Err(format!("알 수 없는 인자: {other}\n\n{USAGE}"));
            }
            other => {
                return Err(format!(
                    "위치 인자는 받지 않습니다: {other}\n서버 경로는 --server 로 지정하세요.\n\n{USAGE}"
                ));
            }
        }
    }

    if app && offline {
        return Err("--app 과 --offline 은 함께 쓸 수 없습니다.".into());
    }
    if app {
        let db = db
            .as_ref()
            .ok_or("--app 에는 --db <절대경로>가 필요합니다.")?;
        if !db.is_absolute() {
            return Err("--db 는 절대경로여야 합니다.".into());
        }
        if !db.is_file() {
            return Err(format!("--db 파일이 없습니다: {}", db.display()));
        }
        if page.is_some()
            || !page_params.is_empty()
            || page_scheme.is_some()
            || !server_args.is_empty()
        {
            return Err("--app 은 서버 루트를 그대로 엽니다. --page·--page-param·--page-scheme·--server-arg 는 함께 쓸 수 없습니다.".into());
        }
    } else if db.is_some() {
        return Err("--db 는 --app 과 함께 써야 합니다.".into());
    }
    if (live || yahoo_budget.is_some()) && !app {
        return Err("--live·--yahoo-budget 은 --app 과 함께 써야 합니다.".into());
    }
    if catalog.is_some() && !app {
        return Err("--catalog 는 --app 과 함께 써야 합니다.".into());
    }
    if static_root.is_some() && !app {
        return Err("--static-root 는 --app 과 함께 써야 합니다.".into());
    }
    if let Some(root) = &static_root {
        if !root.is_absolute() || !root.is_dir() {
            return Err(format!(
                "--static-root 는 존재하는 절대 폴더여야 합니다: {}",
                root.display()
            ));
        }
    }
    if page_scheme.is_some() && page.is_none() {
        return Err("--page-scheme 은 --page 와 함께 써야 합니다.".into());
    }
    let page_scheme = page_scheme.unwrap_or(if offline {
        PageScheme::File
    } else {
        PageScheme::Chart
    });
    let server = match server {
        Some(path) => Some(path),
        None if offline => None,
        None => match std::env::var_os("CHART_ASSISTANT_SERVER") {
            Some(value) => Some(PathBuf::from(value)),
            None => {
                return Err(format!(
                    "--server 가 필요합니다(또는 --offline). 인자나 CHART_ASSISTANT_SERVER 환경 변수로 서버 실행 파일 경로를 주세요.\n\n{USAGE}"
                ));
            }
        },
    };
    if !offline {
        let path = server.as_ref().expect("offline 이 아니면 서버가 있다");
        if path.as_os_str().is_empty() {
            return Err("--server 경로가 비어 있습니다.".into());
        }
        // 경로 구분자가 있으면 존재 여부를 미리 확인한다. 맨 이름이면 PATH 탐색에 맡긴다.
        if has_separator(path) && !path.is_file() {
            return Err(format!(
                "서버 실행 파일이 없습니다: {}\n--server 에 실제 파일 경로를 주세요.",
                path.display()
            ));
        }
    }
    if !page_params.is_empty() && page.is_none() {
        return Err("--page-param 은 --page 와 함께 써야 합니다.".into());
    }
    if let Some(page) = &page {
        if !page.is_file() {
            return Err(format!(
                "--page 로 준 로컬 HTML 파일이 없습니다: {}",
                page.display()
            ));
        }
    }

    let width = width.unwrap_or(DEFAULT_WIDTH);
    let height = height.unwrap_or(DEFAULT_HEIGHT);
    for (value, flag, min) in [
        (width, "--width", MIN_WIDTH),
        (height, "--height", MIN_HEIGHT),
    ] {
        if !(min..=MAX_SIZE).contains(&value) {
            return Err(format!(
                "{flag} 는 {min}..={MAX_SIZE} 범위여야 합니다: {value}"
            ));
        }
    }

    let export_on_ready = export_on_ready.unwrap_or_default();
    if !export_on_ready.is_empty() && export_dir.is_none() {
        return Err(
            "--export-on-ready 를 쓰려면 --export-dir 로 출력 폴더를 지정해야 합니다.".into(),
        );
    }
    if offline && export_on_ready.contains(&ExportKind::Csv) {
        return Err(
            "--offline 모드에서는 CSV 내보내기에 서버가 필요합니다. png만 지정하세요.".into(),
        );
    }

    Ok(Parsed::Run(Args {
        server,
        offline,
        app,
        db,
        live,
        yahoo_budget,
        catalog,
        port,
        static_root,
        page_scheme,
        width_given,
        height_given,
        server_args,
        page,
        page_params,
        title: title.unwrap_or_else(|| DEFAULT_TITLE.to_owned()),
        width,
        height,
        server_timeout: Duration::from_millis(
            server_timeout_ms.unwrap_or(DEFAULT_SERVER_TIMEOUT_MS),
        ),
        page_timeout: Duration::from_millis(page_timeout_ms.unwrap_or(DEFAULT_PAGE_TIMEOUT_MS)),
        state_dir,
        export_dir,
        export_on_ready,
        csv_endpoint: csv_endpoint.unwrap_or_else(|| DEFAULT_CSV_ENDPOINT.to_owned()),
    }))
}

fn next_value(iter: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<String, String> {
    let Some(value) = iter.next() else {
        return Err(format!("{flag} 다음에 값이 필요합니다."));
    };
    value
        .into_string()
        .map_err(|value| format!("{flag} 값이 UTF-8 이 아닙니다: {value:?}"))
}

fn parse_size(text: &str, flag: &str) -> Result<u32, String> {
    text.parse::<u32>()
        .map_err(|_| format!("{flag} 는 0 이상의 정수여야 합니다: {text}"))
}

fn parse_timeout(text: &str, flag: &str) -> Result<u64, String> {
    let value = text
        .parse::<u64>()
        .map_err(|_| format!("{flag} 는 0 이상의 정수 밀리초여야 합니다: {text}"))?;
    if !(1..=MAX_TIMEOUT_MS).contains(&value) {
        return Err(format!(
            "{flag} 는 1..={MAX_TIMEOUT_MS} 범위여야 합니다: {value}"
        ));
    }
    Ok(value)
}

fn nonempty_dir_arg(value: &str, flag: &str) -> Result<PathBuf, String> {
    if value.is_empty() {
        return Err(format!("{flag} 경로가 비어 있습니다."));
    }
    let path = PathBuf::from(value);
    if path.exists() && !path.is_dir() {
        return Err(format!("{flag} 는 폴더여야 합니다: {}", path.display()));
    }
    Ok(path)
}

fn parse_export_kinds(text: &str) -> Result<Vec<ExportKind>, String> {
    let mut kinds = Vec::new();
    for item in text.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some(kind) = ExportKind::parse(item) else {
            return Err(format!(
                "--export-on-ready 값은 png 또는 csv 여야 합니다: {item}"
            ));
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() {
        return Err("--export-on-ready 목록이 비어 있습니다. 예: png,csv".into());
    }
    Ok(kinds)
}

fn has_separator(path: &Path) -> bool {
    path.components().count() > 1 || path.is_absolute()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "chart-desktop-cli-test-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("임시 폴더");
        dir
    }

    fn temp_file(name: &str) -> PathBuf {
        let path = temp_dir("files").join(name);
        std::fs::write(&path, b"x").expect("임시 파일");
        path
    }

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn run_args(items: &[&str]) -> Args {
        match parse(args(items)).expect("파싱") {
            Parsed::Run(args) => args,
            other => panic!("Run 이 아님: {other:?}"),
        }
    }

    #[test]
    fn parses_required_server_and_defaults() {
        let server = temp_file("server");
        let parsed = run_args(&["--server", server.to_str().expect("utf-8")]);
        assert_eq!(parsed.server, Some(server));
        assert!(!parsed.offline);
        assert!(!parsed.width_given);
        assert!(!parsed.height_given);
        assert!(parsed.page.is_none());
        assert!(parsed.page_params.is_empty());
        assert_eq!(parsed.title, DEFAULT_TITLE);
        assert_eq!(parsed.width, DEFAULT_WIDTH);
        assert_eq!(parsed.height, DEFAULT_HEIGHT);
        assert_eq!(
            parsed.server_timeout,
            Duration::from_millis(DEFAULT_SERVER_TIMEOUT_MS)
        );
        assert_eq!(
            parsed.page_timeout,
            Duration::from_millis(DEFAULT_PAGE_TIMEOUT_MS)
        );
        assert!(parsed.server_args.is_empty());
        assert!(parsed.state_dir.is_none());
        assert!(parsed.export_dir.is_none());
        assert!(parsed.export_on_ready.is_empty());
        assert_eq!(parsed.csv_endpoint, DEFAULT_CSV_ENDPOINT);
    }

    #[test]
    fn offline_parses_without_server() {
        let page = temp_file("offline.html");
        let parsed = run_args(&["--offline", "--page", page.to_str().expect("utf-8")]);
        assert!(parsed.offline);
        assert!(parsed.server.is_none());
    }

    #[test]
    fn offline_rejects_csv_export() {
        let export = temp_dir("export-offline");
        let page = temp_file("offline2.html");
        let err = parse(args(&[
            "--offline",
            "--page",
            page.to_str().expect("utf-8"),
            "--export-dir",
            export.to_str().expect("utf-8"),
            "--export-on-ready",
            "png,csv",
        ]))
        .expect_err("오프라인 CSV는 통과하면 안 됨");
        assert!(err.contains("CSV"), "{err}");
    }

    #[test]
    fn rejects_missing_server() {
        let err = parse(args(&[])).expect_err("--server 없이 성공하면 안 됨");
        assert!(err.contains("--server"), "{err}");
    }

    #[test]
    fn rejects_nonexistent_server_path() {
        let err = parse(args(&["--server", "/nonexistent/chart-assistant"]))
            .expect_err("없는 경로가 통과하면 안 됨");
        assert!(err.contains("서버 실행 파일이 없습니다"), "{err}");
    }

    #[test]
    fn accepts_bare_server_name_for_path_lookup() {
        let parsed = parse(args(&["--server", "chart-assistant"])).expect("맨 이름은 PATH 탐색");
        assert!(matches!(parsed, Parsed::Run(_)));
    }

    #[test]
    fn rejects_missing_page_file() {
        let server = temp_file("server2");
        let err = parse(args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--page",
            "/nonexistent/page.html",
        ]))
        .expect_err("없는 페이지가 통과하면 안 됨");
        assert!(err.contains("--page"), "{err}");
    }

    #[test]
    fn rejects_out_of_range_sizes_and_timeouts() {
        let server = temp_file("server3");
        let server = server.to_str().expect("utf-8");
        for bad in [
            vec!["--server", server, "--width", "100"],
            vec!["--server", server, "--height", "9000"],
            vec!["--server", server, "--server-timeout-ms", "0"],
            vec!["--server", server, "--page-timeout-ms", "x"],
        ] {
            assert!(parse(args(&bad)).is_err(), "통과하면 안 됨: {bad:?}");
        }
    }

    #[test]
    fn rejects_unknown_flags_and_positionals() {
        let server = temp_file("server4");
        let server = server.to_str().expect("utf-8");
        assert!(parse(args(&["--server", server, "--bogus"])).is_err());
        assert!(parse(args(&["--server", server, "extra"])).is_err());
    }

    #[test]
    fn keeps_server_args_in_order() {
        let server = temp_file("server5");
        let parsed = run_args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--server-arg",
            "--offline",
            "--server-arg",
            "--port",
        ]);
        assert_eq!(
            parsed.server_args,
            vec!["--offline".to_owned(), "--port".to_owned()]
        );
    }

    #[test]
    fn parses_state_and_export_options() {
        let server = temp_file("server6");
        let state = temp_dir("state");
        let export = temp_dir("export");
        let parsed = run_args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--state-dir",
            state.to_str().expect("utf-8"),
            "--export-dir",
            export.to_str().expect("utf-8"),
            "--export-on-ready",
            "png,csv,png",
            "--csv-endpoint",
            "/api/package",
        ]);
        assert_eq!(parsed.state_dir.as_deref(), Some(state.as_path()));
        assert_eq!(parsed.export_dir.as_deref(), Some(export.as_path()));
        assert_eq!(
            parsed.export_on_ready,
            vec![ExportKind::Png, ExportKind::Csv]
        );
        assert_eq!(parsed.csv_endpoint, "/api/package");
    }

    #[test]
    fn export_requires_export_dir() {
        let server = temp_file("server7");
        let err = parse(args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--export-on-ready",
            "png",
        ]))
        .expect_err("--export-dir 없이 통과하면 안 됨");
        assert!(err.contains("--export-dir"), "{err}");
    }

    #[test]
    fn rejects_bad_export_and_endpoint_values() {
        let server = temp_file("server8");
        let server = server.to_str().expect("utf-8");
        let export = temp_dir("export2");
        let export = export.to_str().expect("utf-8");
        let state_file = temp_file("state-not-dir");
        let state_file = state_file.to_str().expect("utf-8");
        for bad in [
            vec![
                "--server",
                server,
                "--export-on-ready",
                "pdf",
                "--export-dir",
                export,
            ],
            vec![
                "--server",
                server,
                "--export-on-ready",
                "",
                "--export-dir",
                export,
            ],
            vec!["--server", server, "--csv-endpoint", "api/package"],
            vec!["--server", server, "--state-dir", ""],
            vec!["--server", server, "--state-dir", state_file],
        ] {
            assert!(parse(args(&bad)).is_err(), "통과하면 안 됨: {bad:?}");
        }
    }

    #[test]
    fn parses_page_params() {
        let server = temp_file("server9");
        let page = temp_file("page9.html");
        let parsed = run_args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--page",
            page.to_str().expect("utf-8"),
            "--page-param",
            "demo=1",
            "--page-param",
            "code=005930",
        ]);
        assert_eq!(
            parsed.page_params,
            vec![
                ("demo".to_owned(), "1".to_owned()),
                ("code".to_owned(), "005930".to_owned()),
            ]
        );
    }

    #[test]
    fn page_param_requires_page() {
        let server = temp_file("server10");
        let err = parse(args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--page-param",
            "demo=1",
        ]))
        .expect_err("--page 없이 통과하면 안 됨");
        assert!(err.contains("--page"), "{err}");
        let server = temp_file("server11");
        assert!(parse(args(&[
            "--server",
            server.to_str().expect("utf-8"),
            "--page-param",
            "novalue",
        ]))
        .is_err());
    }

    #[test]
    fn app_requires_absolute_existing_db() {
        for tail in [
            vec![],
            vec!["--db", "relative.sqlite3"],
            vec!["--db", "/nonexistent/db.sqlite3"],
        ] {
            let mut input = vec!["--app", "--server", "chart-assistant"];
            input.extend(tail);
            assert!(parse(args(&input)).is_err());
        }
    }

    #[test]
    fn app_has_exact_child_arguments() {
        let db = temp_file("app.sqlite3");
        let db = db.to_str().expect("utf-8");
        let parsed = run_args(&["--app", "--server", "chart-assistant", "--db", db]);
        assert_eq!(
            parsed.child_args(),
            ["serve", "--port", "0", "--ui", "--shared-db", db]
        );
        assert!(parsed.app);
        assert!(!parsed.offline);
    }

    #[test]
    fn app_live_and_budget_extend_child_arguments() {
        let db = temp_file("live.sqlite3");
        let db = db.to_str().expect("utf-8");
        let parsed = run_args(&[
            "--app",
            "--server",
            "chart-assistant",
            "--db",
            db,
            "--live",
            "--yahoo-budget",
            "200",
        ]);
        assert_eq!(
            parsed.child_args(),
            [
                "serve",
                "--port",
                "0",
                "--ui",
                "--shared-db",
                db,
                "--yahoo-live",
                "--yahoo-budget",
                "200",
            ]
        );
        assert!(parsed.live);
        assert_eq!(parsed.yahoo_budget, Some(200));
        let default_budget =
            run_args(&["--app", "--server", "chart-assistant", "--db", db, "--live"]);
        assert_eq!(
            default_budget.child_args().last().map(String::as_str),
            Some("200")
        );
    }

    #[test]
    fn live_flags_require_app_and_bounded_budget() {
        let server = temp_file("server-live");
        let server = server.to_str().expect("utf-8");
        for tail in [
            vec!["--live"],
            vec!["--yahoo-budget", "50"],
            vec!["--offline", "--live"],
        ] {
            let mut input = vec!["--server", server];
            input.extend(tail);
            assert!(parse(args(&input)).is_err());
        }
        let db = temp_file("bounded.sqlite3");
        let db = db.to_str().expect("utf-8");
        for invalid in ["0", "501", "abc", ""] {
            let input = vec![
                "--app",
                "--server",
                "chart-assistant",
                "--db",
                db,
                "--live",
                "--yahoo-budget",
                invalid,
            ];
            assert!(parse(args(&input)).is_err(), "허용되면 안 됨: {invalid}");
        }
    }

    #[test]
    fn app_static_root_serves_page_instead_of_embedded_ui() {
        let db = temp_file("static-root.sqlite3");
        let db = db.to_str().expect("utf-8");
        let root = temp_dir("static-root-dir");
        let root_text = root.to_str().expect("utf-8");
        let parsed = run_args(&[
            "--app",
            "--server",
            "chart-assistant",
            "--db",
            db,
            "--static-root",
            root_text,
        ]);
        assert_eq!(
            parsed.child_args(),
            [
                "serve",
                "--port",
                "0",
                "--static",
                root_text,
                "--shared-db",
                db
            ]
        );
        // 상대경로·없는 폴더는 거부한다.
        assert!(parse(args(&[
            "--app",
            "--server",
            "chart-assistant",
            "--db",
            db,
            "--static-root",
            "relative"
        ]))
        .is_err());
        assert!(parse(args(&[
            "--server",
            "chart-assistant",
            "--static-root",
            root_text
        ]))
        .is_err());
    }

    #[test]
    fn app_rejects_conflicting_options() {
        let db = temp_file("conflicts.sqlite3");
        let db = db.to_str().expect("utf-8");
        let page = temp_file("conflicts.html");
        let page = page.to_str().expect("utf-8");
        for tail in [
            vec!["--offline"],
            vec!["--page", page],
            vec!["--page-param", "x=1"],
            vec!["--page-scheme", "chart"],
            vec!["--server-arg", "--yahoo-live"],
        ] {
            let mut input = vec!["--app", "--server", "chart-assistant", "--db", db];
            input.extend(tail);
            assert!(parse(args(&input)).is_err());
        }
        assert!(parse(args(&["--offline", "--db", db])).is_err());
    }

    #[test]
    fn page_scheme_defaults_and_explicit_values() {
        let page = temp_file("scheme.html");
        let page = page.to_str().expect("utf-8");
        assert_eq!(
            run_args(&["--offline", "--page", page]).page_scheme,
            PageScheme::File
        );
        assert_eq!(
            run_args(&["--offline", "--page", page, "--page-scheme", "chart"]).page_scheme,
            PageScheme::Chart
        );
        assert_eq!(
            run_args(&["--server", "chart-assistant", "--page", page]).page_scheme,
            PageScheme::Chart
        );
        assert_eq!(
            run_args(&[
                "--server",
                "chart-assistant",
                "--page",
                page,
                "--page-scheme",
                "file"
            ])
            .page_scheme,
            PageScheme::File
        );
    }

    #[test]
    fn page_scheme_rejects_invalid_or_missing_page() {
        assert!(parse(args(&["--offline", "--page-scheme", "http"])).is_err());
        assert!(parse(args(&["--offline", "--page-scheme", "chart"])).is_err());
    }

    #[test]
    fn legacy_child_arguments_stay_unchanged() {
        let parsed = run_args(&["--server", "chart-assistant", "--server-arg", "--extra"]);
        assert_eq!(
            parsed.child_args(),
            ["serve", "--offline", "--port", "0", "--extra"]
        );
    }

    #[test]
    fn help_and_version() {
        assert!(matches!(parse(args(&["--help"])), Ok(Parsed::Help)));
        assert!(matches!(parse(args(&["-V"])), Ok(Parsed::Version)));
    }
}
