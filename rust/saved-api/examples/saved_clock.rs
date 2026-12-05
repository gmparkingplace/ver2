//! 합성 저장 자료의 현재 시각만 고정한다. 제품 실행 인자·환경에서는 시계를 바꿀 수 없다.
use chart_offline_server::OfflineServer;
use chart_saved_api::{Provider, SavedApi};
use chrono::DateTime;
use std::{
    io::{self, Write},
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [path, catalog, provider, utc] = args.as_slice() else {
        return Err(
            "사용법: saved_clock 합성DB절대경로 카탈로그절대경로또는- 공급처 고정UTC".into(),
        );
    };
    let stamp = DateTime::parse_from_rfc3339(utc)?.to_utc();
    let api = SavedApi::with_clock(
        path.into(),
        (catalog != "-").then(|| PathBuf::from(catalog)),
        Provider::parse(provider).ok_or("지원하지 않는 공급처")?,
        move || stamp,
    )?;
    let server = OfflineServer::new("0.6.3")
        .with_server_header("SimpleHTTP/0.6 Python/3.14.4")
        .with_service(Arc::new(api));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    println!("http://{}", listener.local_addr()?);
    io::stdout().flush()?;
    Arc::new(server).serve(listener, Arc::new(AtomicBool::new(false)))?;
    Ok(())
}
