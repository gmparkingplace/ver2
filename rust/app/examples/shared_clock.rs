//! 개발 검산용 시계. 제품 설정이나 환경 변수로 노출되지 않는다.
use chart_assistant::shared::SharedApi;
use chart_offline_server::OfflineServer;
use chart_pattern_api::Features;
use chart_saved_api::Provider;
use chrono::DateTime;
use std::{
    env,
    io::{self, Write},
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [db, catalog, provider, features, now] = args.as_slice() else {
        return Err("사용법: shared_clock 합성DB절대경로 카탈로그절대경로또는- 공급처 기능목록또는none 고정UTC".into());
    };
    let now = DateTime::parse_from_rfc3339(now)?.to_utc();
    let api = SharedApi::with_clock(
        PathBuf::from(db),
        (catalog != "-").then(|| PathBuf::from(catalog)),
        Provider::parse(provider).ok_or("지원하지 않는 공급처")?,
        if features == "none" {
            Features::default()
        } else {
            Features::parse(features).ok_or("지원하지 않는 기능")?
        },
        move || now,
    )?;
    let app = OfflineServer::new(env!("CARGO_PKG_VERSION"))
        .with_server_header("SimpleHTTP/0.6 Python/3.14.4")
        .with_service(Arc::new(api));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    println!("http://{}", listener.local_addr()?);
    io::stdout().flush()?;
    Arc::new(app).serve(listener, Arc::new(AtomicBool::new(false)))?;
    Ok(())
}
