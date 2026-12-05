//! 원본 응답을 재생하기 위한 개발 예제. 제품의 명령·환경 설정으로 노출하지 않는다.
use chart_market_store::MarketStore;
use chart_offline_server::OfflineServer;
use chart_pattern_api::{Features, PatternApi};
use chrono::DateTime;
use std::{
    env,
    io::{self, Write},
    net::{Ipv4Addr, TcpListener},
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [path, features, utc, token] = args.as_slice() else {
        return Err("사용법: fixed_clock 합성DB절대경로 기능목록또는none 고정UTC 시험토큰".into());
    };
    let path = Path::new(path);
    if !path.is_absolute() || !path.is_file() {
        return Err("미리 만든 합성 DB만 사용한다".into());
    }
    let stamp = DateTime::parse_from_rfc3339(utc)?.to_utc();
    let flags = if features == "none" {
        Features::default()
    } else {
        Features::parse(features).ok_or("지원하지 않는 기능")?
    };
    let app = OfflineServer::new("0.6.3")
        .with_server_header("SimpleHTTP/0.6 Python/3.14.4")
        .with_service(Arc::new(PatternApi::with_runtime(
            MarketStore::open(path)?,
            flags,
            token.clone(),
            move || stamp,
        )));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    println!("http://{}", listener.local_addr()?);
    io::stdout().flush()?;
    Arc::new(app).serve(listener, Arc::new(AtomicBool::new(false)))?;
    Ok(())
}
