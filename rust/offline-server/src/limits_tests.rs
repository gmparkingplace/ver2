use super::*;

#[test]
fn tabs_and_commands_enforce_original_capacities() {
    let runtime = FakeRuntime::new();
    let mut store = ControlStore::default();
    for i in 0..32 {
        assert!(
            store
                .register(&json!({"tab":format!("tab-{i:04}")}), runtime.as_ref())
                .is_ok()
        );
    }
    assert!(
        store
            .register(&json!({"tab":"overflow"}), runtime.as_ref())
            .is_err()
    );
    assert!(
        store
            .register(&json!({"tab":"tab-0000"}), runtime.as_ref())
            .is_ok()
    );
    for _ in 0..512 {
        let command = store
            .submit(
                &json!({"action":"inspect","tab":"tab-0000"}),
                runtime.as_ref(),
            )
            .unwrap_or(Value::Null);
        assert_ne!(command, Value::Null);
        assert!(
            store
                .register(&json!({"tab":"tab-0000"}), runtime.as_ref())
                .is_ok()
        );
        assert!(
            store
                .result(
                    &json!({"id":command["id"],"tab":"tab-0000"}),
                    runtime.as_ref()
                )
                .is_ok()
        );
    }
    assert!(
        store
            .submit(
                &json!({"action":"inspect","tab":"tab-0000"}),
                runtime.as_ref()
            )
            .is_err()
    );
}

#[test]
fn body_limit_is_inclusive_and_snapshot_limit_is_separate() {
    let (server, _) = fixture();
    for (path, limit, payload) in [
        (
            "/api/control/command",
            MAX_COMMAND_BYTES,
            json!({"action":"inspect","tab":"abcdefgh"}),
        ),
        (
            "/api/control/poll",
            MAX_SNAPSHOT_BYTES,
            json!({"tab":"abcdefgh"}),
        ),
    ] {
        post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}));
        let mut request = req("POST", path, Some(payload));
        request.body.resize(limit, b' ');
        request.headers.retain(|(k, _)| k != "Content-Length");
        request
            .headers
            .push(("Content-Length".into(), limit.to_string()));
        assert_eq!(server.handle(request.clone(), 8734).status, 200);
        request.body.push(b' ');
        request.headers.retain(|(k, _)| k != "Content-Length");
        request
            .headers
            .push(("Content-Length".into(), (limit + 1).to_string()));
        assert_eq!(server.handle(request, 8734).status, 400);
    }
}

#[test]
fn utf_bom_and_number_serialization_are_explicit() {
    let text = r#"{"tab":"abcdefgh","snapshot":{"소수":1e-5,"음수":-0,"정수":123456789012345678901234567890}}"#;
    let value = parse_json(text.as_bytes()).unwrap_or(Value::Null);
    assert_eq!(json_bytes(&value).ok(),Some("{\"tab\": \"abcdefgh\", \"snapshot\": {\"소수\": 1e-05, \"음수\": 0, \"정수\": 123456789012345678901234567890}}".as_bytes().to_vec()));
    let mut utf16 = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        utf16.extend(unit.to_le_bytes());
    }
    assert_eq!(parse_json(&utf16), Some(value.clone()));
    let mut utf32 = vec![0, 0, 0xfe, 0xff];
    for character in text.chars() {
        utf32.extend((character as u32).to_be_bytes());
    }
    assert_eq!(parse_json(&utf32), Some(value));
    utf32.push(0);
    assert!(parse_json(&utf32).is_none());
}

#[test]
fn query_order_and_semicolon_follow_urlparse() {
    let (server, _) = fixture();
    post(
        &server,
        "/api/control/poll;params",
        json!({"tab":"abcdefgh"}),
    );
    let command = post(&server, "/api/control/command", json!({"action":"inspect"}));
    let id = command["id"].as_str().unwrap_or("");
    let found = server.handle(
        req(
            "GET",
            &format!("/api/control/result;params?id=&id={id}&id=wrong"),
            None,
        ),
        8734,
    );
    assert_eq!(found.status, 200);
    let missing = server.handle(
        req(
            "GET",
            &format!("/api/control/result?id=wrong&id={id}"),
            None,
        ),
        8734,
    );
    assert_eq!(missing.status, 404);
    assert_eq!(
        server
            .handle(req("GET", "/api/control/tabs/", None), 8734)
            .status,
        404
    );
    let mut request = req("GET", "/api/package", None);
    request.headers.push((
        "Referer".into(),
        "HTTP://localhost:8734/chart-first.html".into(),
    ));
    assert_eq!(server.handle(request, 8734).status, 200);
}
