use chart_assistant::shared::{CandleClients, LiveYahoo, Options as SharedOptions, SharedApi};
use chart_offline_server::{OfflineServer, ServiceRoutes};
use chart_pattern_api::{Features, PatternApi};
use chart_saved_api::{Provider, SavedApi};
use std::{
    ffi::OsString,
    io::{self, Write},
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};

pub const USAGE:&str="사용법: chart-assistant serve --offline [--static 절대경로 | --ui | --wasm-preview] [--port 0..65535]\n        chart-assistant serve --pattern-db 절대경로 [--features horizontal,flag,triangle,structure] [--static 절대경로 | --ui | --wasm-preview] [--port N]\n        chart-assistant serve --saved-db 절대경로 [--catalog 절대경로] [--provider yfinance|toss] [--static 절대경로 | --ui | --wasm-preview] [--port N]\n        chart-assistant serve --shared-db 절대경로 [--catalog 절대경로] [--provider yfinance|toss] [--features 목록] [--research-db 절대경로] [--monitor] [--evidence] [--yahoo-live [--yahoo-budget N]] [--static 절대경로 | --ui | --wasm-preview] [--port N]\n네 모드는 독립입니다. --saved-db는 DB를 만들거나 이관하지 않습니다. --shared-db는 지정한 DB의 생성·이관·쓰기에 동의합니다. 패턴 기능은 기본 꺼짐입니다. --evidence는 공유 모드 전용이며 --features와 독립적으로 주식 일봉 구조 근거 v2 평가만 켭니다. 외부 수집은 기본 꺼짐이며 --yahoo-live를 명시할 때만 Yahoo HTTPS 수집을 켭니다. 요청 상한은 기본 3회이며 --yahoo-budget(1..=500)으로 올릴 수 있습니다. 공유 모드의 /api/lookup·/api/intraday는 collector 조회와 비동기 패턴 첨부를 사용하며 관련 기능이 꺼져 있으면 첨부하지 않습니다. --yahoo-live가 없으면 수집기 없음 오류를 반환합니다. --research-db는 명시한 절대경로만 열며 없으면 라우트를 연결하지 않습니다. --monitor는 감시 상태 계약만 켜고 실제 감시 작업자를 시작하지 않습니다. --static은 명시한 폴더의 정적 파일만 제공합니다. --ui는 기존 TradingView 차트 화면을 내장 제공하며, --wasm-preview는 비교용입니다. --static·--ui·--wasm-preview는 서로 배타적입니다. 공유 모드의 실시간 표시 라우트는 연결되어 있으며 --provider toss + 자격 증명 파일이 있으면 토스 Open API 일봉 수집과 /api/toss/stream 실시간 SSE를 사용합니다. 분봉·지수·코인과 스크리너 준비는 --yahoo-live에서 Yahoo를 사용합니다.";
#[derive(Debug, PartialEq)]
enum Mode {
    Offline,
    Patterns(PathBuf, Features),
    Saved(PathBuf, Option<PathBuf>, Provider),
    Shared(PathBuf, Option<PathBuf>, Provider, Features),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ui {
    TradingView,
    WasmPreview,
}
#[derive(Debug, PartialEq)]
struct Config {
    port: u16,
    mode: Mode,
    static_root: Option<PathBuf>,
    ui: Option<Ui>,
    research_db: Option<PathBuf>,
    monitor: bool,
    yahoo_live: bool,
    yahoo_budget: u32,
    evidence: bool,
}
/// `.local.json`의 시장 제공자 기본값(원본 앱과 같은 키).
fn local_market_provider() -> Option<Provider> {
    let text = std::fs::read_to_string(".local.json").ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    match value
        .get("marketProvider")
        .and_then(serde_json::Value::as_str)?
    {
        "toss" => Some(Provider::Toss),
        "yfinance" => Some(Provider::Yahoo),
        _ => None,
    }
}
fn absolute(value: Option<&OsString>) -> Result<PathBuf, &'static str> {
    let p = PathBuf::from(value.ok_or(USAGE)?);
    p.is_absolute().then_some(p).ok_or(USAGE)
}
fn parse(args: &[OsString]) -> Result<Config, &'static str> {
    let mut args = args.iter();
    let (mut port, mut features, mut catalog, mut provider) = (None, None, None, None);
    let (mut mode, mut static_root, mut research_db, mut monitor) = (None, None, None, false);
    let mut yahoo_live = false;
    let mut yahoo_budget: Option<u32> = None;
    let mut evidence = false;
    let mut ui = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--offline") if mode.is_none() => mode = Some(Mode::Offline),
            Some("--pattern-db") if mode.is_none() => {
                mode = Some(Mode::Patterns(absolute(args.next())?, Features::default()))
            }
            Some("--saved-db") if mode.is_none() => {
                mode = Some(Mode::Saved(absolute(args.next())?, None, Provider::Yahoo))
            }
            Some("--shared-db") if mode.is_none() => {
                mode = Some(Mode::Shared(
                    absolute(args.next())?,
                    None,
                    Provider::Yahoo,
                    Features::default(),
                ))
            }
            Some("--features") if features.is_none() => {
                features = Some(
                    Features::parse(args.next().and_then(|s| s.to_str()).ok_or(USAGE)?)
                        .ok_or(USAGE)?,
                )
            }
            Some("--catalog") if catalog.is_none() => catalog = Some(absolute(args.next())?),
            Some("--provider") if provider.is_none() => {
                provider = Some(
                    Provider::parse(args.next().and_then(|s| s.to_str()).ok_or(USAGE)?)
                        .ok_or(USAGE)?,
                )
            }
            // 정적 폴더는 모드와 무관하게 명시한 절대경로 하나만 받는다.
            Some("--static") if static_root.is_none() => static_root = Some(absolute(args.next())?),
            Some("--ui") if ui.is_none() => ui = Some(Ui::TradingView),
            Some("--wasm-preview") if ui.is_none() => ui = Some(Ui::WasmPreview),
            Some("--research-db") if research_db.is_none() => {
                research_db = Some(absolute(args.next())?)
            }
            Some("--monitor") if !monitor => monitor = true,
            Some("--yahoo-live") if !yahoo_live => yahoo_live = true,
            Some("--yahoo-budget") if yahoo_budget.is_none() => {
                let raw = args.next().and_then(|v| v.to_str()).ok_or(USAGE)?;
                if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(USAGE);
                }
                let value = raw.parse::<u32>().map_err(|_| USAGE)?;
                if !(1..=500).contains(&value) {
                    return Err(USAGE);
                }
                yahoo_budget = Some(value);
            }
            Some("--evidence") if !evidence => evidence = true,
            Some("--port") if port.is_none() => {
                let raw = args.next().and_then(|v| v.to_str()).ok_or(USAGE)?;
                if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(USAGE);
                }
                port = Some(raw.parse::<u16>().map_err(|_| USAGE)?);
            }
            _ => return Err(USAGE),
        }
    }
    if ui.is_some() && static_root.is_some() {
        return Err(USAGE);
    }
    let mode = match mode.ok_or(USAGE)? {
        Mode::Offline if features.is_none() && catalog.is_none() && provider.is_none() => {
            Mode::Offline
        }
        Mode::Patterns(p, _) if catalog.is_none() && provider.is_none() => {
            Mode::Patterns(p, features.unwrap_or_default())
        }
        Mode::Saved(p, _, _) if features.is_none() => Mode::Saved(
            p,
            catalog,
            provider
                .or_else(local_market_provider)
                .unwrap_or(Provider::Yahoo),
        ),
        Mode::Shared(p, _, _, _) => Mode::Shared(
            p,
            catalog,
            provider
                .or_else(local_market_provider)
                .unwrap_or(Provider::Yahoo),
            features.unwrap_or_default(),
        ),
        _ => return Err(USAGE),
    };
    // 연구 저장소·감시는 공유 저장 모드에서만 의미가 있다. 다른 모드와 섞지 않는다.
    if !matches!(mode, Mode::Shared(..))
        && (research_db.is_some() || monitor || yahoo_live || evidence)
    {
        return Err(USAGE);
    }
    if yahoo_budget.is_some() && !yahoo_live {
        return Err(USAGE);
    }
    Ok(Config {
        port: port.unwrap_or(0),
        mode,
        static_root,
        ui,
        research_db,
        monitor,
        yahoo_live,
        yahoo_budget: yahoo_budget.unwrap_or(3),
        evidence,
    })
}
pub fn run(args: &[OsString]) -> Result<(), (u8, String)> {
    if args == [OsString::from("--help")] || args == [OsString::from("-h")] {
        println!("{USAGE}");
        return Ok(());
    }
    let config = parse(args).map_err(|s| (2, s.to_owned()))?;
    serve(config).map_err(|e| (1, format!("저장 자료 서버를 열지 못했습니다: {e}")))
}
fn serve(config: Config) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))?;
    let mut base = OfflineServer::new(env!("CARGO_PKG_VERSION"))
        .with_server_header("SimpleHTTP/0.6 Python/3.14.4");
    if let Some(root) = config.static_root {
        base = base.with_static_root(root);
    }
    let service: Option<Arc<dyn ServiceRoutes>> = match config.mode {
        Mode::Offline => None,
        Mode::Patterns(path, features) => Some(Arc::new(
            PatternApi::open(&path, features).map_err(io::Error::other)?,
        )),
        Mode::Saved(path, catalog, provider) => {
            Some(Arc::new(SavedApi::new(path, catalog, provider)?))
        }
        Mode::Shared(path, catalog, provider, features) => {
            let toss = (config.yahoo_live || provider == Provider::Toss)
                .then(|| {
                    chart_assistant::toss_live::TossLive::from_config()
                        .ok()
                        .map(Arc::new)
                })
                .flatten();
            let yahoo = if config.yahoo_live {
                Some(Arc::new(LiveYahoo::new(config.yahoo_budget)?)
                    as Arc<dyn chart_collector::YahooClient>)
            } else {
                None
            };
            let api = SharedApi::with_sources(
                path,
                catalog,
                provider,
                features,
                SharedOptions {
                    research_db: config.research_db,
                    monitor: config.monitor,
                    yahoo_budget: config.yahoo_budget,
                },
                CandleClients {
                    yahoo,
                    toss: toss
                        .clone()
                        .map(|c| c as Arc<dyn chart_collector::YahooClient>),
                },
            )?
            .with_toss_realtime(toss);
            Some(Arc::new(if config.evidence {
                api.with_evidence()?
            } else {
                api
            }))
        }
    };
    let server = if let Some(ui) = config.ui {
        base.with_service(Arc::new(chart_ui_assets::EmbeddedUi::new(
            service,
            ui == Ui::WasmPreview,
        )))
    } else if let Some(service) = service {
        base.with_service(service)
    } else {
        base
    };
    {
        let addr = listener.local_addr()?;
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "http://{addr}")?;
        stdout.flush()?;
    }
    Arc::new(server).serve(listener, Arc::new(AtomicBool::new(false)))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config(a: &[&str]) -> Result<Config, &'static str> {
        parse(&a.iter().map(OsString::from).collect::<Vec<_>>())
    }
    fn args(a: &[&str]) -> Result<(u16, Mode), &'static str> {
        config(a).map(|c| {
            assert_eq!(c.static_root, None);
            (c.port, c.mode)
        })
    }
    #[test]
    fn explicit_separate_modes_and_local_port() {
        for invalid in [
            &[][..],
            &["--live"],
            &["--offline", "--host", "0.0.0.0"],
            &["--offline", "--offline"],
            &["--port", "9"],
            &["--port", "", "--offline"],
            &["--offline", "--port", "-1"],
            &["--offline", "--port", "65536"],
            &["--offline", "--port", "1", "--port", "2"],
            &["--pattern-db", "relative"],
            &["--pattern-db", "/fixture", "--offline"],
            &["--offline", "--features", "flag"],
            &["--pattern-db", "/fixture", "--features", "all"],
            &["--pattern-db", "/fixture", "--features", "flag,flag"],
            &["--saved-db", "relative"],
            &["--saved-db", "/db", "--features", "flag"],
            &["--saved-db", "/db", "--pattern-db", "/db"],
            &["--saved-db", "/db", "--catalog", "relative"],
            &["--saved-db", "/db", "--provider", "other"],
            &["--shared-db", "relative"],
            &["--shared-db", "/db", "--offline"],
            &["--saved-db", "/db", "--shared-db", "/same"],
            &["--shared-db", "/db", "--pattern-db", "/same"],
            &["--shared-db", "/db", "--features", ""],
            &["--shared-db", "/db", "--features", "horizontal,horizontal"],
            &["--shared-db", "/db", "--catalog", "relative"],
            &["--shared-db", "/db", "--provider", "Yahoo"],
            &["--offline", "--catalog", "/file"],
            &["--pattern-db", "/db", "--provider", "yfinance"],
            // 정적 폴더는 절대경로 하나만, 중복·누락 금지.
            &["--offline", "--static"],
            &["--offline", "--static", "relative"],
            &["--offline", "--static", "/page", "--static", "/page"],
            // 연구 저장소·감시는 공유 저장 모드에서만 허용한다.
            &["--offline", "--research-db", "/db"],
            &["--saved-db", "/db", "--research-db", "/research"],
            &["--pattern-db", "/db", "--research-db", "/research"],
            &["--offline", "--monitor"],
            &["--saved-db", "/db", "--monitor"],
            &["--pattern-db", "/db", "--monitor"],
            &["--shared-db", "/db", "--research-db"],
            &["--shared-db", "/db", "--monitor", "--monitor"],
        ] {
            assert!(config(invalid).is_err(), "{invalid:?}");
        }
        for (a, port) in [
            (&["--offline"][..], 0),
            (&["--port", "0", "--offline"], 0),
            (&["--offline", "--port", "65535"], 65535),
        ] {
            assert_eq!(args(a), Ok((port, Mode::Offline)));
        }
        if cfg!(unix) {
            assert_eq!(
                args(&["--pattern-db", "/fixture"]),
                Ok((0, Mode::Patterns("/fixture".into(), Features::default())))
            );
            assert_eq!(
                args(&[
                    "--provider",
                    "toss",
                    "--saved-db",
                    "/db",
                    "--catalog",
                    "/file"
                ]),
                Ok((
                    0,
                    Mode::Saved("/db".into(), Some("/file".into()), Provider::Toss)
                ))
            );
            assert_eq!(
                args(&["--shared-db", "/fixture"]),
                Ok((
                    0,
                    Mode::Shared(
                        "/fixture".into(),
                        None,
                        Provider::Yahoo,
                        Features::default()
                    )
                ))
            );
            assert_eq!(
                args(&[
                    "--port",
                    "42",
                    "--features",
                    "horizontal,structure",
                    "--catalog",
                    "/file",
                    "--shared-db",
                    "/fixture",
                    "--provider",
                    "toss",
                ]),
                Ok((
                    42,
                    Mode::Shared(
                        "/fixture".into(),
                        Some("/file".into()),
                        Provider::Toss,
                        Features::parse("horizontal,structure").unwrap(),
                    ),
                ))
            );
        }
    }
    #[test]
    fn optional_static_research_monitor_flags() {
        if !cfg!(unix) {
            return;
        }
        assert_eq!(
            config(&["--offline", "--static", "/page"]),
            Ok(Config {
                port: 0,
                mode: Mode::Offline,
                static_root: Some("/page".into()),
                ui: None,
                research_db: None,
                monitor: false,
                yahoo_live: false,
                yahoo_budget: 3,
                evidence: false,
            })
        );
        assert_eq!(
            config(&[
                "--shared-db",
                "/db",
                "--research-db",
                "/research/evidence.sqlite",
                "--monitor",
                "--static",
                "/page",
                "--port",
                "7",
            ]),
            Ok(Config {
                port: 7,
                mode: Mode::Shared("/db".into(), None, Provider::Yahoo, Features::default()),
                static_root: Some("/page".into()),
                ui: None,
                research_db: Some("/research/evidence.sqlite".into()),
                monitor: true,
                yahoo_live: false,
                yahoo_budget: 3,
                evidence: false,
            })
        );
        assert_eq!(
            config(&["--saved-db", "/db", "--static", "/page"]),
            Ok(Config {
                port: 0,
                mode: Mode::Saved("/db".into(), None, Provider::Yahoo),
                static_root: Some("/page".into()),
                ui: None,
                research_db: None,
                monitor: false,
                yahoo_live: false,
                yahoo_budget: 3,
                evidence: false,
            })
        );
        // 공유 모드에서 옵션 없이도 기존 계약이 그대로다.
        let plain = config(&["--shared-db", "/db"]).expect("기본");
        assert!(!plain.yahoo_live);
        assert!(
            config(&["--shared-db", "/db", "--yahoo-live"])
                .unwrap()
                .yahoo_live
        );
        for invalid in [
            &["--offline", "--yahoo-live"][..],
            &["--saved-db", "/db", "--yahoo-live"],
            &["--pattern-db", "/db", "--yahoo-live"],
            &["--shared-db", "/db", "--yahoo-live", "--yahoo-live"],
        ] {
            assert!(config(invalid).is_err(), "{invalid:?}");
        }
        assert!(plain.static_root.is_none() && plain.research_db.is_none() && !plain.monitor);
    }
    #[test]
    fn embedded_ui_is_explicit_exclusive_and_available_in_all_modes() {
        for mode in [
            vec!["--offline"],
            vec!["--pattern-db", "/db"],
            vec!["--saved-db", "/db"],
            vec!["--shared-db", "/db"],
        ] {
            let mut enabled = mode.clone();
            enabled.push("--ui");
            assert_eq!(config(&enabled).unwrap().ui, Some(Ui::TradingView));
            assert_eq!(config(&mode).unwrap().ui, None);
            enabled.pop();
            enabled.push("--wasm-preview");
            assert_eq!(config(&enabled).unwrap().ui, Some(Ui::WasmPreview));
        }
        for invalid in [
            &["--offline", "--ui", "--ui"][..],
            &["--offline", "--ui", "--static", "/page"],
            &["--offline", "--static", "/page", "--ui"],
            &["--offline", "--ui", "--wasm-preview"],
            &["--offline", "--wasm-preview", "--static", "/page"],
        ] {
            assert!(config(invalid).is_err(), "{invalid:?}");
        }
    }
    #[test]
    fn 구조근거는_공유모드_전용이며_기존패턴과_독립이다() {
        let plain = config(&["--shared-db", "/db"]).unwrap();
        assert!(!plain.evidence);
        let enabled = config(&["--shared-db", "/db", "--evidence"]).unwrap();
        assert!(enabled.evidence);
        assert_eq!(enabled.mode, plain.mode);
        assert!(
            config(&["--shared-db", "/db", "--evidence", "--features", "flag"])
                .unwrap()
                .evidence
        );
        for invalid in [
            &["--offline", "--evidence"][..],
            &["--saved-db", "/db", "--evidence"],
            &["--pattern-db", "/db", "--evidence"],
            &["--shared-db", "/db", "--evidence", "--evidence"],
        ] {
            assert!(config(invalid).is_err(), "{invalid:?}");
        }
    }
    #[test]
    fn help_is_not_a_mode() {
        assert!(config(&["--help"]).is_err());
    }
}
