//! `PatternJobsApi`를 기존 오프라인 서버에 마운트한 실제 전송 경계.

mod common;

use chart_offline_server::{OfflineServer, Request, ServiceReply, ServiceRoutes};
use chart_pattern_async::{Family, PatternJobsApi};
use common::*;
use serde_json::json;
use std::sync::Arc;

fn fixture() -> (PatternJobsApi, String) {
    let ids = Ids::new(0);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = Arc::new(
        chart_pattern_async::AsyncPatterns::with_options(
            services,
            options(&ids, &clock, 64, 16, 300.0),
        )
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(ready_attach()),
    );
    let output = jobs.attach(&payload(json!({}))).expect("제출");
    let ident = output["patternJob"]["id"].as_str().expect("id").to_string();
    jobs.join();
    (PatternJobsApi::new(jobs), ident)
}

fn request(target: &str, site: Option<&str>) -> Request {
    let mut headers = vec![("Host".to_string(), "127.0.0.1:8740".to_string())];
    if let Some(site) = site {
        headers.push(("Sec-Fetch-Site".to_string(), site.to_string()));
    }
    Request {
        method: "GET".to_string(),
        target: target.to_string(),
        headers,
        body: Vec::new(),
        peer_ip: "127.0.0.1".parse().expect("peer"),
    }
}

#[test]
fn server_mounts_the_job_route_without_cors() {
    let (api, ident) = fixture();
    let server = OfflineServer::new("시험").with_service(Arc::new(api));
    let response = server.handle(
        request(&format!("/api/pattern-jobs?id={ident}"), None),
        8740,
    );
    assert_eq!(response.status, 200);
    assert_eq!(
        response.header("Content-Type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(response.header("Cache-Control"), Some("no-store"));
    assert!(response.header("Access-Control-Allow-Origin").is_none());
    let value: serde_json::Value = serde_json::from_slice(&response.body).expect("JSON 본문");
    assert_eq!(value["state"], "ready");
    assert_eq!(value["id"], ident.as_str());
}

#[test]
fn body_limit_is_zero_and_foreign_paths_are_untouched() {
    let (api, ident) = fixture();
    let service: &dyn ServiceRoutes = &api;
    assert_eq!(
        service.body_limit(
            &request(&format!("/api/pattern-jobs?id={ident}"), None),
            "/api/pattern-jobs",
            8740
        ),
        0
    );
    assert!(api
        .route(
            &request("/api/pattern-jobs/x", None),
            "/api/pattern-jobs/x",
            "",
            8740
        )
        .is_none());
    let reply = api
        .route(
            &request("/api/pattern-jobs", None),
            "/api/pattern-jobs",
            "",
            8740,
        )
        .expect("처리");
    assert_eq!(reply.status, 400);
    assert!(matches!(
        api.response(
            &request(&format!("/api/pattern-jobs?id={ident}"), None),
            "/api/pattern-jobs",
            &format!("id={ident}"),
            8740
        ),
        Some(ServiceReply::Analysis(200, _))
    ));
}

#[test]
fn api_local_guard_returns_json_403() {
    let (api, ident) = fixture();
    let reply = api
        .route(
            &request(&format!("/api/pattern-jobs?id={ident}"), Some("cross-site")),
            "/api/pattern-jobs",
            &format!("id={ident}"),
            8740,
        )
        .expect("처리");
    assert_eq!(reply.status, 403);
    assert_eq!(reply.payload, json!({"kind": "same-origin-required"}));
    assert!(reply.body().is_ok());
}
