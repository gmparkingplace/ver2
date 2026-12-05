use chart_offline_server::{Request, ServiceReply, ServiceRoutes};
use chart_research::{Clock, ResearchRoutes, ResearchStore, dumps, parse};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
struct Fixed;
impl Clock for Fixed {
    fn now(&self) -> String {
        "2026-11-20T12:34:56Z".into()
    }
    fn today(&self) -> String {
        "2026-11-20".into()
    }
}
fn request() -> Request {
    Request {
        method: "GET".into(),
        target: "/api/research".into(),
        headers: vec![],
        body: vec![],
        peer_ip: "127.0.0.1".parse().expect("루프백"),
    }
}
#[test]
fn 라우팅_조회와_쿼리_정규화() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("test-tmp/never-created.sqlite");
    assert!(!path.exists());
    let routes = ResearchRoutes::new(path.clone(), Arc::new(Fixed));
    let Some(ServiceReply::DashboardBytes(status, body)) = routes
        .response_checked(&request(), "/api/research", "code=&code=%20aBc%20")
        .expect("라우팅")
    else {
        panic!("대시보드 응답 필요")
    };
    assert_eq!(status, 200);
    let payload = parse(std::str::from_utf8(&body).expect("UTF-8")).expect("본문");
    assert_eq!(payload["ticker"], "ABC");
    assert_eq!(payload["reason"], "no-store");
    assert_eq!(payload["servedAt"], "2026-11-20T12:34:56Z");
    assert!(!path.exists());
    for q in ["code=%한글", "code=%F0%9F%98%80", "code=%", "code=%FF"] {
        assert!(
            routes
                .response_checked(&request(), "/api/research", q)
                .expect("손상된 인코딩도 패닉 없음")
                .is_some()
        );
    }
    assert!(
        routes
            .response_checked(&request(), "/api/unrelated", "")
            .expect("다른 경로")
            .is_none()
    );
    let mut post = request();
    post.method = "POST".into();
    assert!(routes.response(&post, "/api/research", "", 0).is_none());
}
#[test]
fn 비유한_직렬화와_큰_정수_보존() {
    for raw in [
        "NaN",
        "Infinity",
        "-Infinity",
        "10000000000000000000000000000000000000000000000000000000000",
        "-0.0",
    ] {
        let v = parse(raw).expect("원본 숫자");
        assert_eq!(dumps(&v).expect("Python 숫자"), raw);
    }
    let v = parse("{\"text\":\"NaN Infinity 😀\",\"n\":NaN}").expect("복합 JSON");
    assert_eq!(v["text"], "NaN Infinity 😀");
    assert_eq!(
        dumps(&v).expect("본문"),
        "{\"text\": \"NaN Infinity 😀\", \"n\": NaN}"
    );
}
#[test]
fn envelope_기존_시각_보존() {
    let v = chart_research::envelope(
        &json!({"available":false,"as_of":"시각","servedAt":null}),
        Some("ABC"),
    );
    assert_eq!(v["contract"], "momentum-v1");
    assert_eq!(v["ticker"], "ABC");
    assert_eq!(v["servedAt"], serde_json::Value::Null);
}
#[test]
fn 생성_없는_읽기_열기() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-tmp/no-new-store.sqlite");
    assert!(!path.exists());
    let Err(error) = ResearchStore::open(&path) else {
        panic!("없는 DB는 만들면 안 됨")
    };
    assert_eq!(error.class, "OperationalError");
    assert!(!path.exists());
}
