use chart_assistant::{run_lines, Engine};
use std::{env, io, process::ExitCode};

mod server;

const USAGE: &str = "초보자 차트 보조기 · Rust 개발본\n\n사용법: chart-assistant <명령>\n  sector    섹터 관찰 JSONL: sectors / bundle / observe\n  entry     일봉 JSONL: frame / decision / evaluate / batch\n  observe   선택한 봉의 관찰 상태와 근거 JSONL\n  serve --offline [--port N]    오프라인 상태·탭 제어 서버\n  serve --saved-db 절대경로 [--catalog 절대경로]    수집 없는 저장 일봉·섹터 조회\n  serve --pattern-db 절대경로 [--features 목록]    별도 저장 패턴·사건 API\n  serve --shared-db 절대경로 [선택 인자]    명시 쓰기 동의: 저장 조회·패턴·분석 작업\n\n계산 명령은 표준 입력에서 한 줄씩 읽고 같은 순서로 결과를 씁니다.\n이 빌드는 데스크톱·브라우저 화면 전체를 대신하지 않습니다.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let cmd = args.first().and_then(|s| s.to_str());
    if cmd == Some("serve") {
        return match server::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err((code, message)) => {
                eprintln!("{message}");
                ExitCode::from(code)
            }
        };
    }
    let engine = match (cmd, args.len()) {
        (Some("-h" | "--help"), 1) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        (Some("-V" | "--version"), 1) => {
            println!("chart-assistant {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        (Some("sector"), 1) => Engine::Sector,
        (Some("entry"), 1) => Engine::Entry,
        (Some("observe"), 1) => Engine::Observe,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    match run_lines(engine, stdin.lock(), io::BufWriter::new(stdout.lock())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("입출력 실패: {err}");
            ExitCode::FAILURE
        }
    }
}
