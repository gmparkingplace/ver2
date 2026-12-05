use chart_offline_server::OfflineServer;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, atomic::AtomicBool};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut port = 0;
    let mut version = "unknown".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = args.next().ok_or("--port 값이 필요합니다")?.parse()?,
            "--version" => version = args.next().ok_or("--version 값이 필요합니다")?,
            "--help" => {
                println!(
                    "오프라인 JSON 보조 서버 검산용 입구입니다. 전체 차트 앱이나 화면이 아닙니다.\n사용법: chart-offline-server [--port 0] [--version unknown]"
                );
                return Ok(());
            }
            _ => return Err(format!("지원하지 않는 인자: {arg}").into()),
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("http://{}/api/package", listener.local_addr()?);
    Arc::new(OfflineServer::new(version)).serve(listener, Arc::new(AtomicBool::new(false)))?;
    Ok(())
}
