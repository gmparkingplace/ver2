//! WebAssembly 진입점: 페이지 셸 채우기, DOM 이벤트, 차트 연결.
//!
//! - JavaScript는 wasm-bindgen 생성 글루와 페이지의 초기 호출 한 줄뿐이다.
//! - 차트 캔버스 생성·그리기·확대/이동/크로스헤어는 `chart-renderer`(동결된 공개 API)가
//!   맡는다. 이 모듈은 `chart_renderer::web::render`를 호출하고 view 입력만 만든다.
//! - 진입·관찰 판정은 [`crate::panels`]가 이미 검증된 crate 출력으로 만든 슬롯 문자열을
//!   DOM에 넣기만 한다.
//!
//! **초기화 순서(측정 근거)**: wasm 모듈에는 렌더러의 `#[wasm_bindgen(start)]`와 이
//! crate의 start가 함께 들어간다. 이 환경에서 ui start가 렌더러 start보다 먼저
//! 실행되는 것을 헤드리스 Firefox로 측정했다(`__uiStartSawRenderer === false`).
//! 그래서 ui start는 DOM 준비 대신 0ms 지연 콜백을 예약하고, 모든 start가 끝난 뒤
//! `window.__chartRenderer`가 설치됐는지 확인한 다음 첫 렌더를 한다. 렌더러의
//! `create_shell`을 다시 호출하지 않으므로 캔버스·이벤트 리스너가 덮어써지지 않는다.

use std::cell::{Cell, RefCell};
use std::panic;

use chart_observation_core::intl_number;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};
use js_sys::{Array, Reflect};
use serde_json::{json, Value};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, Event, HtmlDialogElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent, MouseEvent, Window};

use crate::api::{self, ApiMode, DataError, FetchKind};
use crate::fmt;
use crate::realtime::{self, Message, Quote};
use crate::research;
use crate::screener_panel;
use crate::sector;
use crate::help_text::{BREAKOUT_HELP, CHART_TERMS, HELP_TERMS, RESEARCH_OFFLINE};
use crate::panels::{self, CardView, Fixture, PanelState};
use crate::stage2::{IndicatorView, Stage2};
use crate::stage3::{self, Stage3};
use crate::watchlist::{self, Loaded, WatchState};
use crate::FIXTURE;

/// 차트 캔버스 id. 렌더러가 start에서 같은 id로 셸을 만든다.
const CANVAS_ID: &str = "chart";
/// 주기 버튼 (id, tf).
const PERIOD_BUTTONS: [(&str, &str); 4] = [("tH", "H"), ("tD", "D"), ("tW", "W"), ("tM", "M")];
/// 렌더러 초기화를 기다리는 최대 시도 횟수(0ms 타이머 기준).
const MAX_BOOT_TRIES: u32 = 500;

thread_local! {
    static APP: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static ERRORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static BOOT_TRIES: Cell<u32> = const { Cell::new(0) };
}

fn window() -> Option<Window> {
    web_sys::window()
}

fn document() -> Option<Document> {
    window().and_then(|window| window.document())
}

fn js_text(value: &JsValue) -> String {
    value
        .as_string()
        .or_else(|| {
            Reflect::get(value, &JsValue::from_str("message"))
                .ok()
                .and_then(|message| message.as_string())
        })
        .unwrap_or_else(|| format!("{value:?}"))
}

fn publish_errors() {
    let Some(window) = window() else {
        return;
    };
    let array = Array::new();
    ERRORS.with(|errors| {
        for message in errors.borrow().iter() {
            array.push(&JsValue::from_str(message));
        }
    });
    let _ = Reflect::set(&window, &JsValue::from_str("__uiErrors"), &array);
    let _ = Reflect::set(
        &window,
        &JsValue::from_str("__uiErrorCount"),
        &JsValue::from(array.length()),
    );
}

/// Rust·wasm 오류를 페이지 진단 목록과 `window.__uiErrors`에 남긴다.
/// js-sys 0.3.107의 `Promise::then`이 `ScopedClosure`를 요구해, JS의 `then`을
/// 일반 함수 호출로 사용한다. 한 번만 호출되는 클로저는 `Closure::once_into_js`가
/// 스스로 메모리를 정리한다.
fn call_promise_then(promise: &JsValue, on_ok: &JsValue, on_err: &JsValue) {
    let Ok(then) = Reflect::get(promise, &JsValue::from_str("then")) else {
        return;
    };
    let Ok(function) = then.dyn_into::<js_sys::Function>() else {
        return;
    };
    if on_err.is_undefined() {
        let _ = function.call1(promise, on_ok);
    } else {
        let _ = function.call2(promise, on_ok, on_err);
    }
}

pub fn push_error(message: impl Into<String>) {
    let message = message.into();
    web_sys::console::error_1(&JsValue::from_str(&format!("chart-ui: {message}")));
    ERRORS.with(|errors| errors.borrow_mut().push(message));
    publish_errors();
}

fn schedule_once(delay: i32, callback: impl FnOnce() + 'static) {
    let Some(window) = window() else {
        return;
    };
    let function: js_sys::Function = Closure::once_into_js(callback).unchecked_into();
    if let Err(error) =
        window.set_timeout_with_callback_and_timeout_and_arguments_0(&function, delay)
    {
        push_error(format!("타이머 예약 실패: {}", js_text(&error)));
    }
}

/// 전역 오류를 Rust가 직접 수집한다. 페이지에 손으로 쓴 JS를 두지 않기 위해
/// `window.onerror`·`unhandledrejection` 등록도 Rust가 한다.
fn install_error_capture() {
    let Some(window) = window() else {
        return;
    };
    publish_errors();
    let onerror = Closure::<dyn FnMut(JsValue, JsValue, JsValue, JsValue, JsValue) -> bool>::new(
        |message: JsValue, _source: JsValue, _line: JsValue, _column: JsValue, _error: JsValue| {
            ERRORS.with(|errors| errors.borrow_mut().push(format!("onerror: {}", js_text(&message))));
            publish_errors();
            true
        },
    );
    let _ = Reflect::set(&window, &JsValue::from_str("onerror"), onerror.as_ref());
    onerror.into_js_value();
    if let Ok(target) = window.dyn_into::<web_sys::EventTarget>() {
        let rejection = Closure::<dyn FnMut(Event)>::new(|event: Event| {
            let reason = Reflect::get(&event, &JsValue::from_str("reason"))
                .map(|value| js_text(&value))
                .unwrap_or_else(|_| "unhandledrejection".to_owned());
            ERRORS.with(|errors| errors.borrow_mut().push(format!("unhandledrejection: {reason}")));
            publish_errors();
        });
        let _ = target.add_event_listener_with_callback("unhandledrejection", rejection.as_ref().unchecked_ref());
        rejection.into_js_value();
    }
}

/// 화면 상태.
struct Ui {
    document: Document,
    fixture: Fixture,
    symbol: String,
    tf: String,
    strategy: String,
    indicator_kind: String,
    show_marks: bool,
    show_lines: bool,
    selected_card: Option<String>,
    panels: Option<PanelState>,
    stage3: Option<Stage3>,
    last_frame_json: String,
    last_view_json: String,
    watchlist: WatchState,
    watchlist_corrupted: bool,
    watchlist_storage_ok: bool,
    stream: Option<web_sys::EventSource>,
    stream_message: Option<Closure<dyn FnMut(web_sys::MessageEvent)>>,
    stream_error: Option<Closure<dyn FnMut(Event)>>,
    stream_state: String,
    stream_quote: Option<Quote>,
    stream_symbol: Option<String>,
    stream_timer: Option<i32>,
    api_mode: ApiMode,
    api_sequence: u64,
    api_loading: bool,
    api_error: Option<DataError>,
    api_frame: Option<Value>,
    /// 서버 응답 원문(주기별 하위 프레임 포함). API 모드 패널 계산의 입력이다.
    api_payload: Option<Value>,
    api_frame_symbol: Option<String>,
    api_frame_tf: Option<String>,
    api_min_slots: Vec<(String, String)>,
    api_request_key: Option<String>,
    api_fallback: Option<String>,
    api_basis: Option<String>,
    sector_catalog: Option<Value>,
    sector_overview: Option<Value>,
    sector_detail: Option<Value>,
    sector_error: Option<String>,
    sector_loading: bool,
    /// 섹터 자동 갱신 마지막 시각(ms). 원본 15초 주기.
    last_auto_refresh: f64,
    /// 판단 전략군: legacy(추세추종) / low(저점 매수).
    family: String,
    screener_frames: Option<Value>,
    screener_error: Option<u16>,
    screener_loading: bool,
    screener_view: Option<String>,
    screener_sort: String,
    screener_direction: String,
    /// 연구 실패/미연결 안내 문구. 표시 전용이며 POST를 보내지 않는다.
    research_operation: Option<String>,
    research_payload: Option<Value>,
    research_http_ok: bool,
    research_loading: bool,
    research_symbol: Option<String>,
    screener_preparing: Option<String>,
    screener_notice: Option<String>,
    screener_review: Option<Value>,
    screener_review_view: Option<screener_panel::ReviewView>,
    #[allow(dead_code)]
    listeners: Option<Listeners>,
}

#[allow(dead_code)] // 리스너가 페이지 수명 동안 살아 있어야 한다.
struct Listeners {
    click: Closure<dyn FnMut(MouseEvent)>,
    change: Closure<dyn FnMut(Event)>,
    keydown: Closure<dyn FnMut(KeyboardEvent)>,
    /// 디자인 계층이 DOMContentLoaded 뒤에 노드를 옮기므로 그 뒤 한 번 더 연결한다.
    load: Closure<dyn FnMut(Event)>,
    /// 섹터 자동 갱신 타이머(원본 15초).
    auto: Closure<dyn FnMut()>,
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    APP.with(|cell| cell.borrow_mut().as_mut().map(f))
}

/// wasm-bindgen 초기화. DOM 준비는 0ms 뒤로 미룬다(모듈 설명 참고).
#[wasm_bindgen(start)]
pub fn ui_start() -> Result<(), JsValue> {
    // 측정 근거: 이 시점에 렌더러 API가 없으면 ui start가 렌더러 start보다 먼저
    // 실행된 것이다. 첫 렌더는 0ms 뒤로 미룬다.
    if let Some(window) = window() {
        let ready = Reflect::get(&window, &JsValue::from_str("__chartRenderer"))
            .map(|value| !value.is_undefined())
            .unwrap_or(false);
        let _ = Reflect::set(
            &window,
            &JsValue::from_str("__uiStartSawRenderer"),
            &JsValue::from(bool_to_js(ready)),
        );
    }
    install_error_capture();
    schedule_once(0, boot);
    Ok(())
}

fn bool_to_js(value: bool) -> JsValue {
    JsValue::from(value)
}

fn boot() {
    if APP.with(|cell| cell.borrow().is_some()) {
        return;
    }
    let renderer_ready = window()
        .and_then(|window| Reflect::get(&window, &JsValue::from_str("__chartRenderer")).ok())
        .is_some_and(|value| !value.is_undefined());
    if !renderer_ready {
        let tries = BOOT_TRIES.with(|tries| {
            tries.set(tries.get() + 1);
            tries.get()
        });
        if tries < MAX_BOOT_TRIES {
            schedule_once(0, boot);
        } else {
            push_error("chart-renderer 초기화를 기다리지 못했습니다. 첫 차트 렌더를 건너뜁니다.");
        }
        return;
    }
    let Some(document) = document() else {
        push_error("document를 찾지 못했습니다.");
        return;
    };
    let fixture = match Fixture::parse(FIXTURE) {
        Ok(fixture) => fixture,
        Err(error) => {
            push_error(error);
            return;
        }
    };
    let Some((symbol, tf)) = panels::first_selection(&fixture) else {
        push_error("고정 자료에 종목이 없습니다.");
        return;
    };
    panic::set_hook(Box::new(|info| {
        push_error(format!("panic: {info}"));
    }));
    let mut ui = Ui {
        document,
        fixture,
        symbol,
        tf,
        strategy: "F".to_owned(),
        indicator_kind: "rsi".to_owned(),
        show_marks: true,
        show_lines: true,
        selected_card: None,
        panels: None,
        stage3: None,
        last_frame_json: String::new(),
        last_view_json: String::new(),
        watchlist: WatchState::new_default(""),
        watchlist_corrupted: false,
        watchlist_storage_ok: true,
        stream: None,
        stream_message: None,
        stream_error: None,
        stream_state: "idle".to_owned(),
        stream_quote: None,
        stream_symbol: None,
        stream_timer: None,
        api_mode: ApiMode::File,
        api_sequence: 0,
        api_loading: false,
        api_error: None,
        api_frame: None,
        api_payload: None,
        api_frame_symbol: None,
        api_frame_tf: None,
        api_min_slots: Vec::new(),
        api_request_key: None,
        api_fallback: None,
        api_basis: None,
        sector_catalog: None,
        sector_overview: None,
        sector_detail: None,
        sector_error: None,
        sector_loading: false,
        last_auto_refresh: 0.0,
        family: "legacy".to_owned(),
        screener_frames: None,
        screener_error: None,
        screener_loading: false,
        screener_view: None,
        screener_sort: "volumeRatio".to_owned(),
        screener_direction: "desc".to_owned(),
        research_operation: None,
        research_payload: None,
        research_http_ok: false,
        research_loading: false,
        research_symbol: None,
        screener_preparing: None,
        screener_notice: None,
        screener_review: None,
        screener_review_view: None,
        listeners: None,
    };
    ui.init_watchlist();
    ui.install();
    ui.render_watchlist();
    ui.apply(true);
    ui.start_api_mode();
    APP.with(|cell| {
        *cell.borrow_mut() = Some(ui);
    });
}

impl Ui {
    fn generate_id(&self) -> String {
        use js_sys::Math;
        let hex = |n: u32| format!("{n:08x}");
        let random = |max: u32| (Math::random() * max as f64) as u32;
        format!(
            "{}-{}-4{}-8{}-{}{}{}",
            hex(random(u32::MAX)),
            format!("{:04x}", random(0x10000)),
            format!("{:03x}", random(0x1000)),
            format!("{:03x}", random(0x1000)),
            format!("{:04x}", random(0x10000)),
            format!("{:04x}", random(0x10000)),
            format!("{:04x}", random(0x10000))
        )
    }

    fn storage(&self) -> Option<web_sys::Storage> {
        window().and_then(|window| window.local_storage().ok().flatten())
    }

    fn read_storage(&self) -> Option<String> {
        self.storage().and_then(|storage| storage.get_item(watchlist::STORAGE_KEY).ok().flatten())
    }

    fn write_storage(&mut self) -> bool {
        let Some(storage) = self.storage() else {
            self.watchlist_storage_ok = false;
            return false;
        };
        match storage.set_item(watchlist::STORAGE_KEY, &self.watchlist.storage_json()) {
            Ok(()) => {
                self.watchlist_storage_ok = true;
                true
            }
            Err(_) => {
                self.watchlist_storage_ok = false;
                false
            }
        }
    }

    /// 원본 `watchlist.js::init()`과 같은 로드·초기화.
    fn init_watchlist(&mut self) {
        let id = self.generate_id();
        let raw = self.read_storage();
        match WatchState::load(raw.as_deref(), &id) {
            Loaded::Valid(state) => {
                self.watchlist = state;
                self.watchlist_corrupted = false;
            }
            Loaded::Corrupted => {
                self.watchlist = WatchState {
                    version: 1,
                    active_group_id: None,
                    groups: Vec::new(),
                };
                self.watchlist_corrupted = true;
            }
            Loaded::Missing => {
                self.watchlist = WatchState::new_default(&id);
                let _ = self.write_storage();
            }
        }
    }

    fn api_mode_name(&self) -> &'static str {
        match self.api_mode {
            ApiMode::File => "file",
            ApiMode::Probing => "probing",
            ApiMode::Api => "api",
            ApiMode::Fallback => "fallback",
        }
    }

    fn render_api_banner(&self) {
        let text = match self.api_mode {
            ApiMode::File => "내장 자료 모드(file://) · 서버 없이 내장 자료 표시".to_owned(),
            ApiMode::Probing => "서버 확인 중…".to_owned(),
            ApiMode::Fallback => self
                .api_fallback
                .clone()
                .unwrap_or_else(|| "서버 미연결 · 내장 자료 표시 중".to_owned()),
            ApiMode::Api => {
                if let Some(error) = &self.api_error {
                    format!("API 모드 오류 · {}", error.display())
                } else if self.api_loading {
                    "API 모드 · 서버 조회 중…".to_owned()
                } else if let Some(basis) = &self.api_basis {
                    format!("API 모드 · 서버 데이터 · {basis} · 판단은 서버 봉으로 재계산")
                } else {
                    "API 모드 · 서버 데이터".to_owned()
                }
            }
        };
        self.set_text("dataModeLine", &text);
        self.set_attr("dataModeLine", "data-mode", self.api_mode_name());
        self.set_attr("dataModeLine", "data-loading", if self.api_loading { "true" } else { "false" });
        if let (Some(window), Some(error)) = (window(), &self.api_error) {
            let value = serde_json::json!({
                "mode": self.api_mode_name(),
                "loading": self.api_loading,
                "error": {
                    "status": error.status,
                    "error": error.error,
                    "kind": error.kind,
                    "upstreamStatus": error.upstream_status,
                    "retryAt": error.retry_at,
                    "lastSuccessAt": error.last_success_at,
                    "stale": error.stale,
                    "retryAfter": error.retry_after,
                    "display": error.display(),
                },
            });
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
            let _ = Reflect::set(&window, &JsValue::from_str("__chartApiState"), &JsValue::from_str(&text));
        } else if let Some(window) = window() {
            let value = serde_json::json!({
                "mode": self.api_mode_name(),
                "loading": self.api_loading,
                "error": Value::Null,
                "frame": self.api_frame.as_ref().map(|frame| serde_json::json!({
                    "symbol": self.api_frame_symbol,
                    "tf": self.api_frame_tf,
                    "candles": frame.get("candles").and_then(Value::as_array).map_or(0, Vec::len),
                })),
            });
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
            let _ = Reflect::set(&window, &JsValue::from_str("__chartApiState"), &JsValue::from_str(&text));
        }
    }

    /// `file://`이면 내장 자료 모드, http(s)면 `/api/universe`로 서버를 확인한다.
    fn start_api_mode(&mut self) {
        if !self.is_http() {
            self.api_mode = ApiMode::File;
            self.render_api_banner();
            self.publish_state();
            return;
        }
        self.api_mode = ApiMode::Probing;
        self.api_fallback = None;
        self.render_api_banner();
        self.fetch_json(FetchKind::Probe, "api/universe");
    }

    fn fetch_json(&mut self, kind: FetchKind, url: &str) {
        // 종목/주기 조회끼리만 늦은 응답을 버린다. 섹터 조회는 별도 채널이다.
        let sequence = match kind {
            FetchKind::Probe | FetchKind::Lookup | FetchKind::Intraday => {
                self.api_sequence += 1;
                self.api_sequence
            }
            FetchKind::SectorCatalog | FetchKind::SectorOverview | FetchKind::SectorNode | FetchKind::ScreenerFrames | FetchKind::Research | FetchKind::ScreenerPrepare => 0,
        };
        let kind_text = kind.as_str();
        let Some(window) = window() else {
            return;
        };
        let success = Closure::once_into_js(move |response: web_sys::Response| {
            let status = response.status();
            let retry_after = response.headers().get("Retry-After").ok().flatten();
            let body_promise = response.text();
            let inner = Closure::once_into_js(move |text: JsValue| {
                let body = text.as_string().unwrap_or_default();
                with_ui(|ui| ui.on_fetch(kind_text, sequence, status, retry_after.clone(), body));
            });
            if let Ok(promise) = body_promise {
                call_promise_then(promise.as_ref(), &inner, &JsValue::undefined());
            }
        });
        let failure = Closure::once_into_js(move |_error: JsValue| {
            with_ui(|ui| ui.on_fetch_failed(kind_text, sequence));
        });
        let promise = window.fetch_with_str(url);
        call_promise_then(promise.as_ref(), &success, &failure);
    }

    fn fetch_json_with(&mut self, kind: FetchKind, url: &str, method: &str, body: Option<&str>) {
        let kind_text = kind.as_str();
        let Some(window) = window() else {
            return;
        };
        let success = Closure::once_into_js(move |response: web_sys::Response| {
            let status = response.status();
            let retry_after = response.headers().get("Retry-After").ok().flatten();
            let body_promise = response.text();
            let inner = Closure::once_into_js(move |text: JsValue| {
                let body = text.as_string().unwrap_or_default();
                with_ui(|ui| ui.on_fetch(kind_text, 0, status, retry_after.clone(), body));
            });
            if let Ok(promise) = body_promise {
                call_promise_then(promise.as_ref(), &inner, &JsValue::undefined());
            }
        });
        let failure = Closure::once_into_js(move |_error: JsValue| {
            with_ui(|ui| ui.on_fetch_failed(kind_text, 0));
        });
        let init = web_sys::RequestInit::new();
        init.set_method(method);
        if let Some(body) = body {
            init.set_body(&JsValue::from_str(body));
            if let Ok(headers) = web_sys::Headers::new() {
                let _ = headers.set("Content-Type", "application/json");
                init.set_headers(&headers);
            }
        }
        if let Ok(request) = web_sys::Request::new_with_str_and_init(url, &init) {
            let promise = window.fetch_with_request(&request);
            call_promise_then(promise.as_ref(), &success, &failure);
        }
    }

    fn on_fetch(
        &mut self,
        kind_text: &str,
        sequence: u64,
        status: u16,
        retry_after: Option<String>,
        body: String,
    ) {
        if sequence != 0 && sequence != self.api_sequence {
            return;
        }
        let Some(kind) = FetchKind::from_str(kind_text) else {
            return;
        };
        match kind {
            FetchKind::Probe => match api::probe_result(status, retry_after.as_deref(), &body) {
                None => {
                    self.api_mode = ApiMode::Api;
                    self.api_fallback = None;
                    self.api_error = None;
                    self.api_loading = true;
                    self.api_frame = None;
                    self.api_payload = None;
                    self.api_frame_symbol = None;
                    self.api_frame_tf = None;
                    self.api_request_key = None;
                    self.render_api_banner();
                    self.apply(false);
                    self.fetch_sector_catalog();
                    self.fetch_screener_frames();
                    self.fetch_research();
                }
                Some(reason) => {
                    self.api_mode = ApiMode::Fallback;
                    self.api_fallback = Some(reason);
                    self.api_loading = false;
                    self.api_frame = None;
                    self.api_payload = None;
                    self.api_frame_symbol = None;
                    self.api_frame_tf = None;
                    self.api_error = None;
                    self.sector_catalog = None;
                    self.sector_overview = None;
                    self.sector_detail = None;
                    self.sector_error = None;
                    self.screener_frames = None;
                    self.screener_error = None;
                    self.research_payload = None;
                    self.research_http_ok = false;
                    self.research_loading = false;
                    self.research_symbol = None;
                    self.render_api_banner();
                    self.render_sector();
                    self.render_screener();
                    self.render_research();
                    self.apply(false);
                }
            },
            FetchKind::SectorCatalog => {
                self.sector_loading = false;
                if status == 200 {
                    match serde_json::from_str::<Value>(&body) {
                        Ok(value)
                            if value.get("schema").and_then(Value::as_str) == Some("sector-explorer-v2")
                                && value.get("mode").and_then(Value::as_str) == Some("catalog")
                                && value.get("nodes").and_then(Value::as_array).is_some_and(|nodes| !nodes.is_empty()) =>
                        {
                            self.sector_catalog = Some(value);
                            self.sector_overview = None;
                            self.sector_error = None;
                            self.render_sector();
                            self.fetch_json(FetchKind::SectorOverview, "api/sector-explorer/v2/overview");
                        }
                        _ => {
                            self.sector_catalog = None;
                            self.sector_overview = None;
                            self.sector_error = Some("목록 설정 또는 연결을 확인할 수 없어요.".to_owned());
                            self.render_sector();
                        }
                    }
                } else {
                    self.sector_catalog = None;
                    self.sector_overview = None;
                    self.sector_error = Some(sector::notice_for_error(&api::parse_error(status, retry_after.as_deref(), &body).display()));
                    self.render_sector();
                }
                self.publish_state();
                return;
            }
            FetchKind::SectorOverview => {
                self.sector_loading = false;
                if status == 200 {
                    if let Ok(value) = serde_json::from_str::<Value>(&body) {
                        if value.get("schema").and_then(Value::as_str) == Some("sector-explorer-v2")
                            && value.get("mode").and_then(Value::as_str) == Some("overview")
                        {
                            self.sector_overview = Some(value);
                            self.sector_error = None;
                        } else {
                            self.sector_error = Some("저장 자료를 확인하지 못했어요.".to_owned());
                        }
                    } else {
                        self.sector_error = Some("저장 자료를 확인하지 못했어요.".to_owned());
                    }
                } else {
                    self.sector_error = Some(api::parse_error(status, retry_after.as_deref(), &body).display());
                }
                self.render_sector();
                self.publish_state();
                return;
            }
            FetchKind::SectorNode => {
                self.sector_loading = false;
                if status == 200 {
                    match serde_json::from_str::<Value>(&body) {
                        Ok(value) if value.get("schema").and_then(Value::as_str) == Some("sector-explorer-v2") => {
                            self.sector_detail = Some(value);
                            self.sector_error = None;
                        }
                        _ => {
                            self.sector_error = Some("노드 상세를 확인하지 못했어요.".to_owned());
                            self.sector_detail = None;
                        }
                    }
                } else {
                    self.sector_error = Some(api::parse_error(status, retry_after.as_deref(), &body).display());
                    self.sector_detail = None;
                }
                self.render_sector();
                self.publish_state();
                return;
            }
            FetchKind::ScreenerFrames => {
                self.screener_loading = false;
                if status == 200 {
                    match serde_json::from_str::<Value>(&body) {
                        Ok(value)
                            if value.get("rows").and_then(Value::as_array).is_some()
                                && value.get("checkedAt").and_then(Value::as_str).is_some() =>
                        {
                            self.screener_frames = Some(value);
                            self.screener_error = None;
                        }
                        _ => {
                            self.screener_frames = None;
                            self.screener_error = Some(200);
                        }
                    }
                } else {
                    self.screener_frames = None;
                    self.screener_error = Some(status);
                }
                self.render_screener();
                self.publish_state();
                return;
            }
            FetchKind::ScreenerPrepare => {
                let symbol = self.screener_preparing.clone().unwrap_or_default();
                self.screener_preparing = None;
                if status == 200 {
                    let prepared = serde_json::from_str::<Value>(&body)
                        .ok()
                        .and_then(|payload| payload.get("rows").and_then(Value::as_array).and_then(|rows| rows.first().cloned()));
                    if let (Some(row), Some(frames)) = (prepared, self.screener_frames.clone()) {
                        if row.get("symbol").and_then(Value::as_str) == Some(symbol.as_str()) {
                            let mut list: Vec<Value> = frames
                                .get("rows")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            if let Some(slot) = list.iter_mut().find(|item| item.get("symbol").and_then(Value::as_str) == Some(symbol.as_str())) {
                                *slot = row.clone();
                            } else {
                                list.push(row.clone());
                            }
                            let mut updated = frames.clone();
                            updated["rows"] = Value::Array(list);
                            let settings = serde_json::json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
                            let filters = self.screener_filters();
                            let asset = screener_panel::ASSETS.iter().find(|asset| asset.0 == symbol).copied();
                            let refreshed = asset.map(|asset| {
                                screener_panel::derive_single(asset, Some(&row), &settings, 1_796_342_400_000.0, &filters)
                            });
                            let notice = match refreshed {
                                Some(record) if record.get("reviewFrame").is_some_and(|value| !value.is_null()) => {
                                    format!("{symbol} · 일봉 확인. 이 종목의 결과를 갱신했어요.")
                                }
                                Some(record) => format!("{symbol} · {}", record.get("reason").and_then(Value::as_str).unwrap_or("갱신된 판정이 없습니다.")),
                                None => format!("{symbol} 일봉 확인에 실패했어요. 기존 검색 결과를 유지합니다."),
                            };
                            self.screener_frames = Some(updated);
                            self.screener_notice = Some(notice);
                            self.screener_error = None;
                            self.render_screener();
                            self.publish_state();
                            return;
                        }
                    }
                    self.screener_notice = Some(format!("{symbol} 일봉 확인에 실패했어요. 기존 검색 결과를 유지합니다."));
                } else if status == 409 || status == 429 {
                    self.screener_notice = Some(format!("{symbol} · 이미 자료를 확인 중이에요. 잠시 후 다시 눌러 주세요."));
                } else {
                    self.screener_notice = Some(format!("{symbol} · 일봉 확인을 마치지 못했어요. 기존 결과를 유지합니다."));
                }
                self.render_screener();
                self.publish_state();
                return;
            }
            FetchKind::Research => {
                self.research_loading = false;
                self.research_http_ok = status == 200;
                self.research_payload = if status == 200 {
                    serde_json::from_str::<Value>(&body).ok()
                } else {
                    None
                };
                self.research_symbol = Some(self.symbol.clone());
                self.render_research();
                self.publish_state();
                return;
            }
            FetchKind::Lookup | FetchKind::Intraday => {
                let symbol = self.symbol.clone();
                let tf = self.tf.clone();
                if status == 200 {
                    if let Ok(payload) = serde_json::from_str::<Value>(&body) {
                        self.api_payload = Some(payload.clone());
                        if let Some(frame) = api::frame_for_timeframe(&payload, &tf) {
                            self.api_frame = Some(api::renderer_frame(frame));
                            self.api_frame_symbol = Some(symbol);
                            self.api_frame_tf = Some(tf.clone());
                            self.api_basis = Some(api::basis_line(frame, &tf));
                            self.api_min_slots = api::minimal_verdict(&payload)
                                .map(|slots| {
                                    slots
                                        .into_iter()
                                        .map(|(key, value)| (key.to_owned(), value))
                                        .collect()
                                })
                                .unwrap_or_default();
                            self.api_error = None;
                            self.api_loading = false;
                            self.apply(false);
                            self.render_api_banner();
                            return;
                        }
                    }
                    self.api_error = Some(DataError {
                        status: 200,
                        error: "응답에 유효한 봉이 없습니다".to_owned(),
                        kind: "invalid-response".to_owned(),
                        upstream_status: None,
                        retry_at: None,
                        last_success_at: None,
                        stale: None,
                        retry_after: None,
                    });
                } else {
                    self.api_error =
                        Some(api::parse_error(status, retry_after.as_deref(), &body));
                }
                self.api_loading = false;
                self.api_frame = None;
                self.api_payload = None;
                self.api_payload = None;
                self.api_frame_symbol = None;
                self.api_frame_tf = None;
                self.api_basis = None;
                self.apply(false);
                self.render_api_banner();
            }
        }
        self.publish_state();
    }

    fn on_fetch_failed(&mut self, kind_text: &str, sequence: u64) {
        if sequence != 0 && sequence != self.api_sequence {
            return;
        }
        match FetchKind::from_str(kind_text) {
            Some(FetchKind::Probe) => {
                self.api_mode = ApiMode::Fallback;
                self.api_fallback = Some("서버 미연결 · 내장 자료 표시 중".to_owned());
                self.api_loading = false;
                self.render_api_banner();
                self.apply(false);
            }
            Some(FetchKind::ScreenerPrepare) => {
                let symbol = self.screener_preparing.take().unwrap_or_default();
                self.screener_notice = Some(format!("{symbol} · 일봉 확인을 마치지 못했어요. 기존 결과를 유지합니다."));
                self.render_screener();
            }
            Some(FetchKind::Research) => {
                self.research_loading = false;
                self.research_http_ok = false;
                self.research_payload = None;
                self.research_symbol = Some(self.symbol.clone());
                self.render_research();
            }
            Some(FetchKind::ScreenerFrames) => {
                self.screener_loading = false;
                self.screener_error = Some(0);
                self.render_screener();
            }
            Some(FetchKind::SectorCatalog) | Some(FetchKind::SectorOverview) | Some(FetchKind::SectorNode) => {
                self.sector_loading = false;
                self.sector_error = Some("목록 설정 또는 연결을 확인할 수 없어요.".to_owned());
                self.render_sector();
            }
            Some(FetchKind::Lookup) | Some(FetchKind::Intraday) => {
                self.api_error = Some(DataError {
                    status: 0,
                    error: "네트워크 오류".to_owned(),
                    kind: "network".to_owned(),
                    upstream_status: None,
                    retry_at: None,
                    last_success_at: None,
                    stale: None,
                    retry_after: None,
                });
                self.api_loading = false;
                self.api_frame = None;
                self.api_payload = None;
                self.api_frame_symbol = None;
                self.api_frame_tf = None;
                self.api_basis = None;
                self.apply(false);
                self.render_api_banner();
            }
            None => {}
        }
        self.publish_state();
    }

    /// 8g: 스크리너 행의 복기 프레임으로 차트를 전환한다(서버 호출 없음).
    fn open_screener_review(&mut self, symbol: &str) {
        let Some(frames) = self.screener_frames.clone() else {
            self.screener_notice = Some(format!("{symbol} · 검색 결과가 없어 복기를 열 수 없어요."));
            self.render_screener();
            return;
        };
        let settings = serde_json::json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
        let filters = self.screener_filters();
        let Some(asset) = screener_panel::ASSETS.iter().find(|asset| asset.0 == symbol).copied() else {
            self.screener_notice = Some(format!("{symbol} · 대상 목록에 없는 종목이에요."));
            self.render_screener();
            return;
        };
        let rows = frames.get("rows").and_then(Value::as_array).cloned().unwrap_or_default();
        let raw = rows.iter().find(|row| row.get("symbol").and_then(Value::as_str) == Some(symbol));
        let record = screener_panel::derive_single(asset, raw, &settings, 1_796_342_400_000.0, &filters);
        let identity_ok = record.get("reviewFrame").is_some_and(|value| !value.is_null());
        if !identity_ok {
            self.screener_notice = Some("검색 당시의 확정봉과 설정을 확인할 수 없어요. 다시 검색해 주세요.".to_owned());
            self.render_screener();
            return;
        }
        let frame = record["reviewFrame"].clone();
        let Some(view) = screener_panel::review_view(asset.1, &frame) else {
            self.screener_notice = Some("검색 기준일의 봉을 정확히 열지 못했어요. 다시 검색해 주세요.".to_owned());
            self.render_screener();
            return;
        };
        self.screener_review = Some(frame.clone());
        self.screener_review_view = Some(view.clone());
        self.screener_notice = None;
        self.render_screener();
        // 원본 복기 화면은 종목 이름만 제목으로 쓴다(기록: "Aehr Test Systems").
        self.set_text("symTitle", asset.1);
        self.set_text("basisLine", &view.basis_line);
        self.set_text("pastText", &view.past_text);
        self.set_hidden("pastBanner", false);
        self.set_text("statusLine", &view.status_line);
        self.set_text("reasonLine", &view.reason_line);
        self.set_text("nextLine", &view.next_line);
        self.set_text("openScreener", &view.open_label);
        self.set_hidden("btnRecent", false);
        self.set_hidden("btnRecentTop", false);
        if let Some(body) = window().and_then(|window| window.document()).and_then(|document| document.body()) {
            let _ = body.set_attribute("data-screener-review", "true");
        }
        self.set_text("reviewReturnNotice", "");
        let mut view_json = json!({
            "markStrategy": self.strategy,
            "showMarks": self.show_marks,
            "showLines": self.show_lines,
            "selectedTime": view.basis,
            "scrollBars": 60.0,
            "crosshair": Value::Null,
        });
        if let Some(object) = view_json.as_object_mut() {
            object.insert("selectedTime".to_owned(), json!(view.basis));
        }
        let frame_text = serde_json::to_string(&frame).unwrap_or_else(|_| "{\"candles\":[]}".to_owned());
        let view_text = view_json.to_string();
        self.last_frame_json = frame_text.clone();
        self.last_view_json = view_text.clone();
        if let Err(error) = chart_renderer::web::render(CANVAS_ID, &frame_text, &view_text) {
            push_error(format!("복기 차트 렌더 실패: {}", js_text(&error)));
        }
        self.render_overlay();
        self.render_review_diagnostics();
        self.publish_state();
    }

    fn close_screener_review(&mut self) {
        if self.screener_review.take().is_none() {
            return;
        }
        self.screener_review_view = None;
        if let Some(body) = window().and_then(|window| window.document()).and_then(|document| document.body()) {
            let _ = body.remove_attribute("data-screener-review");
        }
        self.set_text("openScreener", "종목 스크리너");
        self.set_hidden("btnRecent", true);
        self.set_hidden("btnRecentTop", true);
        self.set_hidden("pastBanner", true);
        self.set_text("pastText", "");
        self.set_text("reviewReturnNotice", "");
        // 원본은 복귀 때 같은 종목·주기의 lookup을 다시 조회한다(기록: api/lookup 1→2).
        self.api_request_key = None;
        self.api_sync();
        self.apply(true);
        // 원본 복귀 화면의 제목은 종목 코드다(기록: "AEHR").
        self.set_text("symTitle", &self.symbol);
        self.render_screener();
        self.publish_state();
    }

    fn render_review_diagnostics(&self) {
        let Some(window) = window() else {
            return;
        };
        let Some(view) = self.screener_review_view.as_ref() else {
            let _ = Reflect::set(&window, &JsValue::from_str("__chartScreenerReview"), &JsValue::NULL);
            return;
        };
        let basis_price = self
            .screener_review
            .as_ref()
            .and_then(|frame| frame.get("candles"))
            .and_then(Value::as_array)
            .and_then(|candles| candles.get(view.basis_index))
            .and_then(|candle| candle.get("close"))
            .cloned()
            .unwrap_or(Value::Null);
        let value = json!({
            "active": true,
            "symbol": view.symbol,
            "basis": view.basis,
            "basisIndex": view.basis_index,
            "basisClose": view.basis_close,
            "basisPrice": basis_price,
            "candleCount": view.candle_count,
            "lines": view.lines,
            "marks": view.marks,
            "selectedTime": view.basis,
            "frameJson": self.last_frame_json,
            "viewJson": self.last_view_json,
        });
        let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
        let _ = Reflect::set(&window, &JsValue::from_str("__chartScreenerReview"), &JsValue::from_str(&text));
    }

    fn fetch_research(&mut self) {
        self.research_operation = None;
        self.research_loading = true;
        self.research_symbol = None;
        self.render_research();
        let encoded = js_sys::encode_uri_component(&self.symbol)
            .as_string()
            .unwrap_or_else(|| self.symbol.clone());
        self.fetch_json(FetchKind::Research, &format!("api/research?code={encoded}"));
    }

    fn research_sync(&mut self) {
        if self.api_mode != ApiMode::Api || self.research_loading {
            return;
        }
        if self.research_symbol.as_deref() != Some(self.symbol.as_str()) {
            self.fetch_research();
        }
    }

    /// 연구 패널 표시(8d 범위). 실제 연구 서비스·DB는 호출하지 않는다.
    fn render_research(&mut self) {
        let view = if self.api_mode != ApiMode::Api {
            research::build(None, false, "builtin")
        } else if self.research_loading {
            research::loading(&self.symbol)
        } else {
            research::build(
                self.research_payload.as_ref(),
                self.research_http_ok,
                "builtin",
            )
        };
        if let Some(operation) = &self.research_operation {
            self.set_text("researchStatus", operation);
        } else {
            self.set_text("researchStatus", &view.status);
        }
        self.set_text("researchRunHint", research::RUN_HINT);
        self.set_text("researchPathHint", research::PATH_OFFLINE);
        let job = research::job_view(None, &self.symbol).unwrap_or_else(|| {
            research::job_view(None, "").expect("빈 작업 표시")
        });
        self.set_hidden("researchJob", job.hidden);
        self.set_text("researchJobStatus", &job.status);
        self.clear_children("researchJobSteps");
        self.set_disabled("researchRun", job.run_disabled);
        self.set_disabled("researchImportPath", false);
        self.set_disabled("researchLoad", false);
        self.set_text("researchAsOf", &view.as_of);
        self.set_hidden("researchBody", view.body_hidden);
        self.set_hidden("researchAnalysis", view.analysis_hidden);
        self.set_hidden("researchLimitsBox", view.limits_hidden);
        self.set_text("researchHeadline", &view.headline);
        self.set_text("researchSummary", &view.summary);
        self.set_text("researchHint", &view.hint);
        self.set_text("researchSources", &view.sources);
        self.set_hidden("researchMarket", view.market_hidden);
        self.clear_children("researchMarket");
        if let Some(container) = self.element("researchMarket") {
            for chip in &view.market {
                if let Some(node) = self.create("div") {
                    let _ = node.set_class_name("researchMarketItem");
                    if let Some(label) = self.create("span") {
                        label.set_text_content(Some(&chip.label));
                        let _ = node.append_child(&label);
                    }
                    if let Some(strong) = self.create("strong") {
                        strong.set_text_content(Some(&chip.strong));
                        let _ = node.append_child(&strong);
                    }
                    if !chip.note.is_empty() {
                        if let Some(note) = self.create("span") {
                            let _ = note.set_class_name("researchMarketNote");
                            note.set_text_content(Some(&chip.note));
                            let _ = node.append_child(&note);
                        }
                    }
                    let _ = container.append_child(&node);
                }
            }
        }
        self.set_hidden("researchZone", view.zone_hidden);
        self.clear_children("researchZoneBody");
        if let Some(container) = self.element("researchZoneBody") {
            for line in &view.zone_lines {
                if let Some(node) = self.create("p") {
                    let _ = node.set_class_name("researchZoneLine");
                    node.set_text_content(Some(line));
                    let _ = container.append_child(&node);
                }
            }
            for hint in &view.zone_hints {
                if let Some(node) = self.create("p") {
                    let _ = node.set_class_name("hint");
                    node.set_text_content(Some(hint));
                    let _ = container.append_child(&node);
                }
            }
        }
        self.set_hidden("researchScenarios", view.scenarios_hidden);
        self.set_text("researchScenariosNote", &view.scenarios_note);
        self.clear_children("researchScenariosBody");
        if let Some(container) = self.element("researchScenariosBody") {
            for card in &view.scenarios {
                if let Some(node) = self.create("article") {
                    let _ = node.set_class_name("researchScenario");
                    if let Some(title) = self.create("h4") {
                        title.set_text_content(Some(&card.title));
                        let _ = node.append_child(&title);
                    }
                    if let Some(price) = self.create("strong") {
                        let _ = price.set_class_name("researchScenarioPrice");
                        price.set_text_content(Some(&card.price));
                        let _ = node.append_child(&price);
                    }
                    let mut details_node: Option<web_sys::Element> = None;
                    for paragraph in &card.paragraphs {
                        if *paragraph == card.multiple {
                            if let Some(p) = self.create("p") {
                                let _ = p.set_class_name("researchScenarioMultiple");
                                p.set_text_content(Some(paragraph));
                                let _ = node.append_child(&p);
                            }
                        } else if paragraph == &card.paragraphs[0] && card.details.is_empty() {
                            if let Some(p) = self.create("p") {
                                p.set_text_content(Some(paragraph));
                                let _ = node.append_child(&p);
                            }
                        } else {
                            if let Some(p) = self.create("p") {
                                let _ = p.set_class_name("hint");
                                p.set_text_content(Some(paragraph));
                                let _ = node.append_child(&p);
                            }
                        }
                    }
                    if !card.details.is_empty() {
                        if let Some(details) = self.create("details") {
                            if let Some(summary) = self.create("summary") {
                                summary.set_text_content(Some("입력 가정과 근거"));
                                let _ = details.append_child(&summary);
                            }
                            for text in &card.details {
                                if let Some(p) = self.create("p") {
                                    p.set_text_content(Some(text));
                                    let _ = details.append_child(&p);
                                }
                            }
                            details_node = Some(details);
                        }
                    }
                    if let Some(details) = details_node {
                        let _ = node.append_child(&details);
                    }
                    let _ = container.append_child(&node);
                }
            }
        }
        self.set_hidden("researchHistory", view.history_hidden);
        self.clear_children("researchHistoryBody");
        if let Some(container) = self.element("researchHistoryBody") {
            for line in &view.history_lines {
                if let Some(node) = self.create("p") {
                    let _ = node.set_class_name("researchHistoryLine");
                    node.set_text_content(Some(line));
                    let _ = container.append_child(&node);
                }
            }
        }
        self.clear_children("researchMetrics");
        if let Some(container) = self.element("researchMetrics") {
            for cell in &view.metrics {
                if let Some(node) = self.create("div") {
                    let _ = node.set_class_name("researchMetric");
                    if let Some(label) = self.create("span") {
                        let _ = label.set_class_name("researchMetricLabel");
                        label.set_text_content(Some(&cell.label));
                        let _ = node.append_child(&label);
                    }
                    if let Some(value) = self.create("strong") {
                        value.set_text_content(Some(&cell.value));
                        let _ = node.append_child(&value);
                    }
                    let _ = container.append_child(&node);
                }
            }
        }
        self.clear_children("researchPaths");
        if let Some(container) = self.element("researchPaths") {
            for card in &view.paths {
                if let Some(node) = self.create("article") {
                    let _ = node.set_class_name("researchPath");
                    if let Some(title) = self.create("h4") {
                        title.set_text_content(Some(&card.title));
                        let _ = node.append_child(&title);
                    }
                    if let Some(list) = self.create("ul") {
                        for step in &card.steps {
                            if let Some(li) = self.create("li") {
                                li.set_text_content(Some(step));
                                let _ = list.append_child(&li);
                            }
                        }
                        let _ = node.append_child(&list);
                    }
                    for hint in &card.hints {
                        if let Some(paragraph) = self.create("p") {
                            let _ = paragraph.set_class_name("hint");
                            paragraph.set_text_content(Some(hint));
                            let _ = node.append_child(&paragraph);
                        }
                    }
                    let _ = container.append_child(&node);
                }
            }
        }
        self.clear_children("researchLimits");
        if let Some(list) = self.element("researchLimits") {
            for limit in &view.limits {
                if let Some(li) = self.create("li") {
                    li.set_text_content(Some(limit));
                    let _ = list.append_child(&li);
                }
            }
        }
        if let Some(window) = window() {
            let value = serde_json::json!({
                "mode": view.mode,
                "loading": self.research_loading,
                "httpOk": self.research_http_ok,
                "status": view.status,
                "asOf": view.as_of,
                "headline": view.headline,
                "summary": view.summary,
                "metrics": view.metrics.iter().map(|cell| serde_json::json!({"label": cell.label, "value": cell.value})).collect::<Vec<_>>(),
                "paths": view.paths.iter().map(|card| serde_json::json!({"title": card.title, "steps": card.steps, "hints": card.hints})).collect::<Vec<_>>(),
                "limits": view.limits,
                "hint": view.hint,
                "sources": view.sources,
                "bodyHidden": view.body_hidden,
                "analysisHidden": view.analysis_hidden,
                "limitsHidden": view.limits_hidden,
                "marketHidden": view.market_hidden,
                "chips": view.market.iter().map(|chip| serde_json::json!({"label": chip.label, "strong": chip.strong, "note": chip.note})).collect::<Vec<_>>(),
                "zoneHidden": view.zone_hidden,
                "zoneLines": view.zone_lines,
                "zoneHints": view.zone_hints,
                "scenariosHidden": view.scenarios_hidden,
                "scenariosNote": view.scenarios_note,
                "scenarios": view.scenarios.iter().map(|card| serde_json::json!({
                    "title": card.title, "price": card.price, "paragraphs": card.paragraphs,
                    "multiple": card.multiple, "details": card.details,
                })).collect::<Vec<_>>(),
                "historyHidden": view.history_hidden,
                "historyLines": view.history_lines,
            });
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
            let _ = Reflect::set(&window, &JsValue::from_str("__chartResearch"), &JsValue::from_str(&text));
        }
    }

    fn screener_filters(&self) -> Value {
        let checked = |id: &str| {
            self.element(id)
                .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
                .map(|input| input.checked())
                .unwrap_or(false)
        };
        let trend = checked("scTrend");
        let volume = checked("scVolume");
        let volume_min = if volume {
            self.element("scVolumeMin")
                .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
                .and_then(|input| input.value().parse::<f64>().ok())
        } else {
            None
        };
        let strategy = self
            .element("scStrategy")
            .and_then(|element| element.dyn_into::<web_sys::HtmlSelectElement>().ok())
            .map(|select| select.value())
            .filter(|value| ["any", "candidate", "wait", "avoid", "chase"].contains(&value.as_str()))
            .unwrap_or_else(|| "any".to_owned());
        serde_json::json!({"trend": trend, "volumeMin": volume_min, "strategy": strategy})
    }

    fn fetch_screener_frames(&mut self) {
        self.screener_loading = true;
        self.screener_notice = None;
        self.render_screener();
        let codes = screener_panel::ASSETS
            .iter()
            .map(|asset| asset.0)
            .collect::<Vec<_>>()
            .join(",");
        self.fetch_json(
            FetchKind::ScreenerFrames,
            &format!("api/screener/frames?codes={codes}"),
        );
    }

    /// 스크리너 패널(행·헤더 요약·뷰 카운트·정렬·빈/오류/미연결). 표시만 한다.
    fn render_screener(&mut self) {
        let settings = serde_json::json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
        let filters = self.screener_filters();
        let offline = self.api_mode != ApiMode::Api;
        let view = screener_panel::build(
            &settings,
            self.screener_frames.as_ref().filter(|_| self.screener_error.is_none()),
            offline,
            self.screener_error.map(|status| (status, None)),
            1_796_342_400_000.0,
            &filters,
            self.screener_view.as_deref(),
            &self.screener_sort,
            &self.screener_direction,
        );
        // 검색 직후 자동 선택된 뷰를 고정한다. prepare로 상태가 바뀌어도 원본처럼
        // 현재 뷰(예: 판단 보류)를 유지한다.
        if self.screener_view.is_none() {
            if let Some(button) = view.views.iter().find(|button| button.pressed) {
                self.screener_view = Some(button.view.clone());
            }
        }
        self.set_text("scTitle", &view.title);
        self.set_text("scStatus", &view.status);
        self.set_text("scOptions", &view.options);
        self.set_hidden("scTableWrap", view.table_hidden);
        self.set_hidden("scEmpty", view.empty_hidden);
        self.set_text("scEmpty", &view.empty);
        let preparing = self.screener_preparing.is_some();
        if let Some(notice) = self.screener_notice.clone() {
            self.set_hidden("scNotice", false);
            self.set_text("scNotice", &notice);
        } else {
            self.set_hidden("scNotice", view.notice_hidden);
            self.set_text("scNotice", &view.notice);
        }
        self.set_attr("scTableWrap", "aria-busy", if preparing { "true" } else { "false" });
        self.set_hidden("scViews", view.views.is_empty());
        self.clear_children("scViews");
        if let Some(container) = self.element("scViews") {
            for button in &view.views {
                if let Some(node) = self.create("button") {
                    let _ = node.set_attribute("type", "button");
                    let _ = node.set_attribute("data-ui-action", "sc-view");
                    let _ = node.set_attribute("data-view", &button.view);
                    let _ = node.set_attribute("aria-pressed", if button.pressed { "true" } else { "false" });
                    node.set_text_content(Some(&button.text));
                    let _ = container.append_child(&node);
                }
            }
        }
        self.clear_children("scRows");
        if let Some(rows) = self.element("scRows") {
            for row in &view.rows {
                if let Some(tr) = self.create("tr") {
                    let _ = tr.set_attribute("data-symbol", &row.symbol);
                    let _ = tr.set_attribute("data-status", &row.status);
                    let _ = tr.set_attribute("data-strategy", &row.strategy);
                    if let Some(head) = self.create("th") {
                        let _ = head.set_attribute("scope", "row");
                        head.set_text_content(Some(&row.head_symbol));
                        if let Some(small) = self.create("small") {
                            small.set_text_content(Some(&row.head_small));
                            let _ = head.append_child(&small);
                        }
                        let _ = tr.append_child(&head);
                    }
                    let cells = [
                        (row.price.clone(), Vec::new(), "scNumber"),
                        (row.ratio.clone(), Vec::new(), "scNumber"),
                        (row.basis.clone(), row.basis_small.clone(), "scDate"),
                        (row.verdict.clone(), row.verdict_small.clone(), ""),
                    ];
                    for (text, smalls, class) in cells {
                        if let Some(td) = self.create("td") {
                            if !class.is_empty() {
                                let _ = td.set_class_name(class);
                            }
                            td.set_text_content(Some(&text));
                            for small_text in smalls {
                                if let Some(small) = self.create("small") {
                                    small.set_text_content(Some(&small_text));
                                    let _ = td.append_child(&small);
                                }
                            }
                            let _ = tr.append_child(&td);
                        }
                    }
                    if let Some(td) = self.create("td") {
                        let _ = td.set_class_name("scAction");
                        if row.action == "일봉 받기" || row.action == "차트 보기" {
                            if let Some(button) = self.create("button") {
                                let _ = button.set_attribute("type", "button");
                                let mode = if row.action == "차트 보기" { "chart" } else { "prepare" };
                                let _ = button.set_attribute("data-sc-action", mode);
                                let _ = button.set_attribute("data-ui-action", if mode == "chart" { "sc-chart" } else { "sc-prepare" });
                                let _ = button.set_attribute("data-symbol", &row.symbol);
                                let _ = button.set_attribute("aria-label", &format!("{} {}", row.symbol, row.action));
                                if preparing {
                                    let _ = button.set_attribute("disabled", "");
                                }
                                button.set_text_content(Some(&row.action));
                                let _ = td.append_child(&button);
                            }
                        } else {
                            td.set_text_content(Some("—"));
                        }
                        let _ = tr.append_child(&td);
                    }
                    let _ = rows.append_child(&tr);
                }
            }
        }
        if let Some(window) = window() {
            let value = serde_json::json!({
                "mode": self.api_mode_name(),
                "loading": self.screener_loading,
                "error": self.screener_error,
                "view": view.views.iter().find(|button| button.pressed).map(|button| button.view.clone()),
                "views": view.views.iter().map(|button| serde_json::json!({
                    "text": button.text, "pressed": if button.pressed { "true" } else { "false" },
                })).collect::<Vec<_>>(),
                "status": view.status,
                "options": view.options,
                "notice": view.notice,
                "empty": view.empty,
                "tableHidden": view.table_hidden,
                "preparing": self.screener_preparing,
                "noticeOverride": self.screener_notice,
                "rows": view.rows.iter().map(|row| serde_json::json!({
                    "symbol": row.symbol, "status": row.status, "strategy": row.strategy,
                    "head": [row.head_symbol, row.head_small],
                    "cells": [
                        {"text": row.price, "small": [], "cls": "scNumber"},
                        {"text": row.ratio, "small": [], "cls": "scNumber"},
                        {"text": row.basis, "small": row.basis_small, "cls": "scDate"},
                        {"text": row.verdict, "small": row.verdict_small, "cls": ""},
                        {"text": row.action, "small": [], "cls": "scAction"},
                    ],
                })).collect::<Vec<_>>(),
            });
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
            let _ = Reflect::set(&window, &JsValue::from_str("__chartScreener"), &JsValue::from_str(&text));
        }
    }

    fn fetch_sector_catalog(&mut self) {
        if self.api_mode != ApiMode::Api {
            self.render_sector();
            return;
        }
        self.sector_loading = true;
        self.render_sector();
        self.fetch_json(FetchKind::SectorCatalog, "api/sector-explorer/v2/catalog");
    }

    fn sector_node_fetch(&mut self, node_id: &str) {
        if self.api_mode != ApiMode::Api || node_id.is_empty() {
            return;
        }
        self.sector_loading = true;
        self.render_sector();
        let encoded = js_sys::encode_uri_component(node_id)
            .as_string()
            .unwrap_or_else(|| node_id.to_owned());
        self.fetch_json(FetchKind::SectorNode, &format!("api/sector-explorer/v2/node?id={encoded}&page=0"));
    }

    /// 섹터 탐색기 패널(목록·개요 요약·노드 상세 표시). 원본 id/클래스를 유지한다.
    fn render_sector(&mut self) {
        self.clear_children("seNodes");
        self.clear_children("seBreadcrumb");
        self.clear_children("scSectorGroups");
        if self.api_mode != ApiMode::Api {
            self.set_text("seCatalogNotice", sector::unavailable_text());
            self.set_text("seBasis", "");
            self.set_text("sectorQuick", "");
            self.set_hidden("sectorDetail", true);
            self.publish_sector();
            return;
        }
        let notice = self.sector_error.clone().unwrap_or_default();
        let list = sector::build_list(
            self.sector_catalog.as_ref(),
            self.sector_overview.as_ref(),
            if self.sector_loading { "등록 목록 확인 중…" } else { notice.as_str() },
        );
        self.set_text("seBasis", &list.basis);
        self.set_text("seCatalogNotice", &list.notice);
        self.set_text("sectorQuick", &list.quick);
        if let Some(container) = self.element("seNodes") {
            if list.rows.is_empty() && !list.basis.is_empty() {
                if let Some(paragraph) = self.create("p") {
                    paragraph.set_text_content(Some(&list.empty));
                    let _ = container.append_child(&paragraph);
                }
            }
            for row in &list.rows {
                if let Some(line) = self.create("div") {
                    let _ = line.set_class_name(&row.class);
                    if let Some(button) = self.create("button") {
                        let _ = button.set_attribute("type", "button");
                        let _ = button.set_attribute("data-ui-action", "sector-node");
                        let _ = button.set_attribute("data-node-id", &row.node_id);
                        let _ = button.set_attribute("aria-label", &row.aria);
                        button.set_text_content(Some(&row.button));
                        let _ = line.append_child(&button);
                    }
                    if let Some(status) = self.create("span") {
                        let _ = status.set_class_name("seObservation");
                        status.set_text_content(Some(&row.status));
                        let _ = line.append_child(&status);
                    }
                    if let Some(extra) = &row.extra {
                        if let Some(span) = self.create("span") {
                            span.set_text_content(Some(extra));
                            let _ = line.append_child(&span);
                        }
                    }
                    let _ = container.append_child(&line);
                }
            }
        }
        let Some(detail) = self.sector_detail.as_ref().and_then(sector::build_detail) else {
            self.set_hidden("sectorDetail", true);
            self.publish_sector();
            return;
        };
        self.set_hidden("sectorDetail", false);
        self.set_text("scSectorTitle", &detail.title);
        self.set_text("scSectorBasis", &detail.basis);
        self.set_text("scSectorMetrics", &detail.metrics);
        if let Some(breadcrumb) = self.element("seBreadcrumb") {
            for (index, part) in detail.breadcrumb.iter().enumerate() {
                if index % 2 == 0 {
                    if let Some(button) = self.create("button") {
                        let _ = button.set_attribute("type", "button");
                        button.set_text_content(Some(part));
                        let _ = breadcrumb.append_child(&button);
                    }
                } else if let Some(span) = self.create("span") {
                    span.set_text_content(Some(part));
                    let _ = breadcrumb.append_child(&span);
                }
            }
        }
        if let Some(groups) = self.element("scSectorGroups") {
            for group in &detail.groups {
                if let Some(button) = self.create("button") {
                    let _ = button.set_attribute("type", "button");
                    button.set_text_content(Some(group));
                    let _ = groups.append_child(&button);
                }
            }
        }
        self.set_hidden("seEtf", detail.etf_hidden);
        self.set_text("seEtfTitle", &detail.etf_title);
        self.set_text("seEtfStatus", &detail.etf_status);
        self.set_text("seEtfMetrics", &detail.etf_metrics);
        self.publish_sector();
    }

    fn publish_sector(&self) {
        let Some(window) = window() else {
            return;
        };
        let list = sector::build_list(
            self.sector_catalog.as_ref(),
            self.sector_overview.as_ref(),
            self.sector_error.clone().unwrap_or_default().as_str(),
        );
        let detail = self.sector_detail.as_ref().and_then(sector::build_detail);
        let value = serde_json::json!({
            "mode": self.api_mode_name(),
            "loading": self.sector_loading,
            "error": self.sector_error,
            "catalog": self.sector_catalog.as_ref().and_then(|catalog| catalog.get("catalogRevision")),
            "basis": list.basis,
            "quick": list.quick,
            "notice": list.notice,
            "rows": list.rows.iter().map(|row| serde_json::json!({"nodeId": row.node_id, "class": row.class, "button": row.button, "aria": row.aria, "status": row.status, "extra": row.extra})).collect::<Vec<_>>(),
            "detail": detail.as_ref().map(|detail| serde_json::json!({
                "breadcrumb": detail.breadcrumb, "title": detail.title, "basis": detail.basis,
                "metrics": detail.metrics, "groups": detail.groups, "etfHidden": detail.etf_hidden,
                "etfTitle": detail.etf_title, "etfStatus": detail.etf_status, "etfMetrics": detail.etf_metrics,
            })),
        });
        let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
        let _ = Reflect::set(&window, &JsValue::from_str("__chartSector"), &JsValue::from_str(&text));
    }

    /// API 모드에서 선택(종목·주기)이 바뀌면 필요한 요청만 보낸다.
    fn api_sync(&mut self) {
        if self.api_mode != ApiMode::Api {
            return;
        }
        let key = format!("{}#{}", self.symbol, self.tf);
        if self.api_request_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.api_request_key = Some(key);
        self.api_loading = true;
        self.api_error = None;
        self.api_frame = None;
        self.api_payload = None;
        self.api_frame_symbol = None;
        self.api_frame_tf = None;
        self.api_basis = None;
        self.render_api_banner();
        let encoded = js_sys::encode_uri_component(&self.symbol)
            .as_string()
            .unwrap_or_else(|| self.symbol.clone());
        if self.tf == "H4" {
            self.fetch_json(FetchKind::Intraday, &format!("api/intraday?code={encoded}&tf=H4"));
        } else {
            self.fetch_json(FetchKind::Lookup, &format!("api/lookup?code={encoded}"));
        }
    }

    /// API 모드에서는 서버 값만, 폴백/file 모드에서는 기존 내장 자료 슬롯을 그대로 쓴다.
    fn apply_api_slots(&self, slots: &mut Vec<(String, String)>) {
        self.render_api_banner();
        if self.api_mode != ApiMode::Api {
            return;
        }
        let set = |slots: &mut Vec<(String, String)>, id: &str, text: &str| {
            match slots.iter_mut().find(|(slot, _)| slot == id) {
                Some((_, slot_text)) => *slot_text = text.to_owned(),
                None => slots.push((id.to_owned(), text.to_owned())),
            }
        };
        for id in [
            "entryTitle",
            "entryReason",
            "entrySetup",
            "entryBasis",
            "entryRisk",
            "entryDataStatus",
            "verdictLabel",
            "verdictReason",
            "verdictEvidence",
            "obsMeta",
        ] {
            // 서버 응답에 명시 판단(decision/entry/observation)이 있으면 그것을 쓰고,
            // 없으면 같은 입력으로 계산한 패널 슬롯을 그대로 둔다(덮어쓰지 않는다).
            if let Some((_, text)) = self.api_min_slots.iter().find(|(slot, _)| slot == id) {
                set(slots, id, text);
            }
        }
        if let Some(basis) = &self.api_basis {
            set(slots, "basisLine", basis);
        }
    }

    fn is_http(&self) -> bool {
        window()
            .and_then(|window| window.location().protocol().ok())
            .is_some_and(|protocol| protocol == "http:" || protocol == "https:")
    }

    fn close_stream(&mut self) {
        if let Some(timer) = self.stream_timer.take() {
            if let Some(window) = window() {
                window.clear_timeout_with_handle(timer);
            }
        }
        if let Some(source) = self.stream.take() {
            source.set_onmessage(None);
            source.set_onerror(None);
            source.close();
        }
        self.stream_message = None;
        self.stream_error = None;
        self.stream_symbol = None;
        self.stream_quote = None;
        self.stream_state = "idle".to_owned();
    }

    /// 종목이 바뀌면 이전 EventSource를 닫고 새로 구독한다(원본 `sync`).
    fn realtime_sync(&mut self) {
        let wanted = if self.is_http() { Some(self.symbol.clone()) } else { None };
        if wanted == self.stream_symbol && self.stream.is_some() {
            self.render_live();
            return;
        }
        self.close_stream();
        let Some(symbol) = wanted else {
            self.stream_state = if self.is_http() { "idle".to_owned() } else { "unavailable".to_owned() };
            self.render_live();
            return;
        };
        let url = format!(
            "api/toss/stream?code={}",
            js_sys::encode_uri_component(&symbol).as_string().unwrap_or(symbol.clone())
        );
        let Ok(source) = web_sys::EventSource::new(&url) else {
            self.stream_state = "unavailable".to_owned();
            self.render_live();
            return;
        };
        let message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|event: web_sys::MessageEvent| {
            let data = event.data().as_string().unwrap_or_default();
            with_ui(|ui| ui.on_stream_message(&data));
        });
        let error = Closure::<dyn FnMut(Event)>::new(|_event: Event| {
            with_ui(|ui| {
                ui.stream_quote = None;
                ui.stream_state = if ui.stream_state == "subscribed" || ui.stream_state == "reconnecting" {
                    "reconnecting".to_owned()
                } else {
                    "unavailable".to_owned()
                };
                ui.render_live();
            });
        });
        source.set_onmessage(Some(message.as_ref().unchecked_ref()));
        source.set_onerror(Some(error.as_ref().unchecked_ref()));
        self.stream = Some(source);
        self.stream_message = Some(message);
        self.stream_error = Some(error);
        self.stream_symbol = Some(symbol);
        self.stream_state = "connecting".to_owned();
        self.stream_quote = None;
        self.render_live();
    }

    fn on_stream_message(&mut self, data: &str) {
        match realtime::parse_message(data) {
            Message::Status(state) => {
                self.stream_state = state;
            }
            Message::Quote(quote) => {
                let demotion = self
                    .stream_quote
                    .as_ref()
                    .is_some_and(|previous| previous.kind == "trade" && quote.kind == "quote" && quote.timestamp_ms <= previous.timestamp_ms);
                let newer = self
                    .stream_quote
                    .as_ref()
                    .is_none_or(|previous| quote.timestamp_ms >= previous.timestamp_ms);
                if !demotion && newer {
                    if quote.kind == "trade" {
                        self.stream_state = "subscribed".to_owned();
                    }
                    self.stream_quote = Some(quote.clone());
                    self.schedule_stream_expiry();
                }
            }
            Message::Ignored => {}
        }
        self.render_live();
    }

    fn schedule_stream_expiry(&mut self) {
        if let Some(timer) = self.stream_timer.take() {
            if let Some(window) = window() {
                window.clear_timeout_with_handle(timer);
            }
        }
        let Some(quote) = &self.stream_quote else {
            return;
        };
        let now = js_sys::Date::now() as i64;
        let delay = quote.timestamp_ms + realtime::FRESH_MS - now;
        if !(0..=realtime::FRESH_MS).contains(&delay) {
            return;
        }
        let handle = window().and_then(|window| {
            let callback: js_sys::Function = Closure::once_into_js(move || {
                with_ui(|ui| ui.render_live());
            })
            .unchecked_into();
            window.set_timeout_with_callback_and_timeout_and_arguments_0(&callback, (delay + 8) as i32).ok()
        });
        self.stream_timer = handle;
    }

    fn render_live(&self) {
        let now = js_sys::Date::now() as i64;
        let hidden = self
            .document
            .dyn_ref::<web_sys::Document>()
            .map(|_| false)
            .unwrap_or(false);
        let _ = hidden;
        let quote = self.stream_quote.as_ref();
        let fresh = quote
            .map(|quote| realtime::is_fresh(quote, &self.stream_state, now, true))
            .unwrap_or(false);
        let price_text = realtime::live_price_text(&self.symbol, quote, fresh);
        let state_label = realtime::connection_label(&self.stream_state);
        let line = if fresh {
            format!("토스증권 · {state_label} · {}", price_text)
        } else if let Some(quote) = quote {
            format!(
                "토스증권 · {state_label} · 마지막 시세 시각 · {} (새 체결 대기)",
                fmt::clock(&quote.timestamp)
            )
        } else {
            format!("토스증권 · {state_label} · 새 체결 대기")
        };
        self.set_text("livePrice", &price_text);
        self.set_text("realtimeLine", &line);
        self.set_attr("livePrice", "data-state", if fresh { "fresh" } else { "stale" });
        if let Some(window) = window() {
            let value = serde_json::json!({
                "state": self.stream_state,
                "symbol": self.stream_symbol,
                "quote": quote.map(|quote| serde_json::json!({
                    "kind": quote.kind, "price": quote.price, "timestamp": quote.timestamp, "cached": quote.cached
                })),
                "fresh": fresh,
                "now": now,
                "line": line,
            });
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
            let _ = Reflect::set(&window, &JsValue::from_str("__chartRealtime"), &JsValue::from_str(&text));
        }
    }

    /// 관심목록 패널. 원본 DOM 구성(그룹 버튼·행 이름/코드/상태)을 따르되 상태 열은
    /// 서버 조회가 없어 "조회 미연결"로 정직하게 표시한다.
    fn render_watchlist(&mut self) {
        self.clear_children("wlGroupStrip");
        if let Some(strip) = self.element("wlGroupStrip") {
            for group in &self.watchlist.groups {
                if let Some(button) = self.create("button") {
                    let _ = button.set_attribute("type", "button");
                    let _ = button.set_attribute("data-ui-action", "wl-select");
                    let _ = button.set_attribute("data-group-id", &group.id);
                    let _ = button.set_attribute("aria-pressed", if self.watchlist.active_group_id.as_deref() == Some(group.id.as_str()) { "true" } else { "false" });
                    button.set_text_content(Some(&group.name));
                    let _ = strip.append_child(&button);
                }
            }
        }
        self.clear_children("wlRows");
        let active = self.watchlist.active().cloned();
        let symbols = active.as_ref().map(|group| group.symbols.clone()).unwrap_or_default();
        if let Some(rows) = self.element("wlRows") {
            for symbol in &symbols {
                if let Some(row) = self.create("div") {
                    let _ = row.set_class_name("wl-row");
                    let _ = row.set_attribute("data-symbol", &symbol.symbol);
                    // 저장된 종목도 내장 일봉에서 관찰 상태를 계산해 표시한다.
                    let slots = self
                        .fixture
                        .frame(&symbol.symbol, "D")
                        .and_then(|frame| panels::observation_slots(frame, &symbol.symbol, "D"));
                    let label = slots
                        .as_ref()
                        .map(|(label, _, _)| label.clone())
                        .unwrap_or_else(|| "판단 자료 없음".to_owned());
                    let tone_name = if label.contains("상승") || label.contains("반등") {
                        "entry"
                    } else if label.contains("이탈") || label.contains("아래") || label.contains("무효") {
                        "exit"
                    } else {
                        "neutral"
                    };
                    if let Some(tone) = self.create("span") {
                        let _ = tone.set_class_name("wl-tone");
                        let _ = tone.set_attribute("data-tone", tone_name);
                        let _ = row.append_child(&tone);
                    }
                    if let Some(name) = self.create("span") {
                        let _ = name.set_class_name("wl-row-name");
                        name.set_text_content(Some(&symbol.name));
                        let _ = row.append_child(&name);
                    }
                    if let Some(code) = self.create("span") {
                        let _ = code.set_class_name("wl-row-code");
                        code.set_text_content(Some(&symbol.symbol));
                        let _ = row.append_child(&code);
                    }
                    if let Some(status) = self.create("span") {
                        let _ = status.set_class_name("wl-row-state");
                        status.set_text_content(Some(&label));
                        let _ = row.append_child(&status);
                    }
                    if let Some(remove) = self.create("button") {
                        let _ = remove.set_attribute("type", "button");
                        let _ = remove.set_attribute("data-ui-action", "wl-remove");
                        let _ = remove.set_attribute("data-symbol", &symbol.symbol);
                        remove.set_text_content(Some("삭제"));
                        let _ = row.append_child(&remove);
                    }
                    let _ = rows.append_child(&row);
                }
            }
        }
        self.set_hidden("wlEmpty", !self.watchlist_corrupted && !symbols.is_empty());
        if self.watchlist_corrupted {
            self.set_text("wlEmpty", watchlist::CORRUPTED_MESSAGE);
            self.set_hidden("wlEmpty", false);
            self.set_text("wlInfo", "");
        } else {
            self.set_text("wlEmpty", "등록된 종목이 없어요");
            self.set_hidden("wlStorageErr", self.watchlist_storage_ok);
            self.set_text(
                "wlInfo",
                &format!(
                    "그룹 {}개 · 활성 그룹 종목 {}개 · 원본 저장 형식(cf_watchlists_v1)",
                    self.watchlist.groups.len(),
                    symbols.len()
                ),
            );
        }
        self.publish_watchlist();
    }

    fn publish_watchlist(&self) {
        let Some(window) = window() else {
            return;
        };
        let raw = self.read_storage().unwrap_or_default();
        let value = serde_json::json!({
            "corrupted": self.watchlist_corrupted,
            "storageOk": self.watchlist_storage_ok,
            "version": self.watchlist.version,
            "activeGroupId": self.watchlist.active_group_id,
            "groups": self.watchlist.groups.iter().map(|group| serde_json::json!({
                "id": group.id,
                "name": group.name,
                "symbols": group.symbols.iter().map(|symbol| serde_json::json!({"symbol": symbol.symbol, "name": symbol.name})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "raw": raw,
            "normalized": self.watchlist.normalized_storage_json(),
        });
        let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
        let _ = Reflect::set(&window, &JsValue::from_str("__chartWatchlist"), &JsValue::from_str(&text));
    }

    fn watchlist_action(&mut self, action: &str, value: &str) {
        match action {
            "wl-select" => {
                self.watchlist.active_group_id = Some(value.to_owned());
                let _ = self.write_storage();
                self.render_watchlist();
            }
            "wl-group-add" => {
                let name = self
                    .element("wlGroupName")
                    .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
                    .map(|input| input.value())
                    .unwrap_or_default();
                let id = self.generate_id();
                if self.watchlist.add_group(&name, &id).is_ok() {
                    if let Some(input) = self.element("wlGroupName").and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                        input.set_value("");
                    }
                    let _ = self.write_storage();
                }
                self.render_watchlist();
            }
            "wl-add-symbol" => {
                let symbol = self.symbol.clone();
                let name = self.fixture.symbol_name(&symbol);
                let _ = self.watchlist.add_symbol(&symbol, &name);
                let _ = self.write_storage();
                self.render_watchlist();
            }
            "wl-remove" => {
                let _ = self.watchlist.remove_symbol(value);
                let _ = self.write_storage();
                self.render_watchlist();
            }
            _ => {}
        }
    }

    /// 도움말·용어 문구를 원본 그대로 Rust 상수에서 DOM으로 옮긴다.
    fn install_help(&self) {
        self.clear_children("helpList");
        if let Some(list) = self.element("helpList") {
            for (term, description) in HELP_TERMS {
                if let Some(dt) = self.create("dt") {
                    dt.set_text_content(Some(term));
                    let _ = list.append_child(&dt);
                }
                if let Some(dd) = self.create("dd") {
                    dd.set_text_content(Some(description));
                    let _ = list.append_child(&dd);
                }
            }
        }
        self.clear_children("chartTerms");
        if let Some(container) = self.element("chartTerms") {
            let mut current_details: Option<Element> = None;
            let mut current_list: Option<Element> = None;
            for (kind, text) in CHART_TERMS {
                match *kind {
                    "h2" => {
                        if let Some(node) = self.create("h2") {
                            node.set_text_content(Some(text));
                            let _ = container.append_child(&node);
                        }
                    }
                    "summary" => {
                        if let Some(details) = self.create("details") {
                            if let Some(summary) = self.create("summary") {
                                summary.set_text_content(Some(text));
                                let _ = details.append_child(&summary);
                            }
                            if let Some(dl) = self.create("dl") {
                                let _ = dl.set_class_name("termList");
                                let _ = details.append_child(&dl);
                                current_list = Some(dl);
                            }
                            let _ = container.append_child(&details);
                            current_details = Some(details);
                        }
                    }
                    "dt" | "dd" | "strong" => {
                        let parent = current_list.clone().or_else(|| current_details.clone().or_else(|| Some(container.clone())));
                        if let Some(parent) = parent {
                            if let Some(node) = self.create(*kind) {
                                node.set_text_content(Some(text));
                                let _ = parent.append_child(&node);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // 연구 DB가 연결되지 않은 이 화면은 원본과 같은 불가 문구만 표시한다.
        self.set_text("researchStatus", RESEARCH_OFFLINE);
        self.clear_children("breakoutHelp");
        if let Some(container) = self.element("breakoutHelp") {
            if let Some(paragraph) = self.create("p") {
                paragraph.set_text_content(Some(BREAKOUT_HELP));
                let _ = container.append_child(&paragraph);
            }
        }
    }

    /// 종목 선택지·이벤트 리스너를 설치한다. 내용 슬롯은 [`Ui::apply`]가 채운다.
    fn install(&mut self) {
        self.install_help();
        if let Some(select) = self.element("sym") {
            if let Some(select) = select.dyn_ref::<HtmlSelectElement>() {
                let list = self.fixture.symbol_list();
                let _ = select.set_inner_html("");
                for (symbol, name, _) in list {
                    if let Ok(option) = self.document.create_element("option") {
                        let _ = option.set_attribute("value", &symbol);
                        option.set_text_content(Some(&format!("{name} ({symbol})")));
                        let _ = select.append_child(&option);
                    }
                }
                select.set_value(&self.symbol);
            }
        }
        if let Some(select) = self.element("signalStrategy").and_then(|element| element.dyn_into::<HtmlSelectElement>().ok()) {
            select.set_value(&self.strategy);
        }
        if let Some(select) = self.element("indicatorChoice").and_then(|element| element.dyn_into::<HtmlSelectElement>().ok()) {
            select.set_value(&self.indicator_kind);
        }
        let click = Closure::<dyn FnMut(MouseEvent)>::new(|event: MouseEvent| {
            let Some(target) = event.target().and_then(|target| target.dyn_into::<Element>().ok()) else {
                return;
            };
            let action = target
                .closest("[data-ui-action]")
                .ok()
                .flatten()
                .and_then(|element| {
                    let action = element.get_attribute("data-ui-action")?;
                    let value = element
                        .get_attribute("data-value")
                        .or_else(|| element.get_attribute("data-tf"))
                        .or_else(|| element.get_attribute("data-group-id"))
                        .or_else(|| element.get_attribute("data-symbol"))
                        .or_else(|| element.get_attribute("data-node-id"))
                        .or_else(|| element.get_attribute("data-view"))
                        .or_else(|| element.get_attribute("data-key"))
                        .unwrap_or_default();
                    let card = element.get_attribute("data-card").unwrap_or_default();
                    let tab = element.get_attribute("data-tab").unwrap_or_default();
                    Some((action, value, card, tab))
                });
            let Some((action, value, card, tab)) = action else {
                return;
            };
            event.prevent_default();
            with_ui(|ui| ui.on_action(&action, &value, &card, &tab));
        });
        let change = Closure::<dyn FnMut(Event)>::new(|event: Event| {
            let Some(target) = event.target().and_then(|target| target.dyn_into::<Element>().ok()) else {
                return;
            };
            let id = target.id();
            let value = target
                .dyn_ref::<HtmlSelectElement>()
                .map(HtmlSelectElement::value)
                .or_else(|| {
                    target
                        .dyn_ref::<HtmlInputElement>()
                        .map(|input| if input.checked() { "true" } else { "false" }.to_owned())
                })
                .unwrap_or_default();
            with_ui(|ui| ui.on_change(&id, &value));
        });
        let keydown = Closure::<dyn FnMut(KeyboardEvent)>::new(|event: KeyboardEvent| {
            if event.key() == "Escape" {
                with_ui(|ui| {
                    ui.close_dialog("helpDlg");
                    ui.close_dialog("settingsDlg");
                });
            }
        });
        let load = Closure::<dyn FnMut(Event)>::new(|_event: Event| {
            with_ui(|ui| ui.wire_design_markup());
        });
        let auto = Closure::<dyn FnMut()>::new(|| {
            with_ui(|ui| ui.auto_refresh_sector());
        });
        if let Some(win) = window() {
            let _ = win.set_interval_with_callback_and_timeout_and_arguments_0(
                auto.as_ref().unchecked_ref(),
                15_000,
            );
        }
        if let Some(win) = window() {
            let _ = win.add_event_listener_with_callback("load", load.as_ref().unchecked_ref());
        }
        if let Some(document) = window().and_then(|window| window.document()) {
            if let Ok(target) = document.dyn_into::<web_sys::EventTarget>() {
                let _ = target.add_event_listener_with_callback("click", click.as_ref().unchecked_ref());
                let _ = target.add_event_listener_with_callback("change", change.as_ref().unchecked_ref());
                let _ = target.add_event_listener_with_callback("keydown", keydown.as_ref().unchecked_ref());
            }
        }
        self.listeners = Some(Listeners { click, change, keydown, load, auto });
        self.enhance_header_dom();
        self.wire_design_markup();
    }

    /// 원본의 15초 섹터 자동 갱신. 서버 모드이고 카탈로그를 받은 뒤에만 동작한다.
    fn auto_refresh_sector(&mut self) {
        if self.api_mode != ApiMode::Api || self.sector_catalog.is_none() || self.sector_loading {
            return;
        }
        let now = js_sys::Date::now();
        if self.last_auto_refresh > 0.0 && now - self.last_auto_refresh < 14_000.0 {
            return;
        }
        self.last_auto_refresh = now;
        self.fetch_json(FetchKind::SectorOverview, "api/sector-explorer/v2/overview");
    }

    /// 원본 디자인 마크업에는 data-ui-action 이 없다. 디자인 파일을 고치지 않고
    /// 여기서 같은 동작을 붙인다(코어만 Rust).
    /// 원본 코어 JS가 만들던 머리말 구조(이름/코드·가격·자료 상태)를 정적으로 구성한다.
    fn enhance_header_dom(&self) {
        let Some(document) = window().and_then(|window| window.document()) else {
            return;
        };
        let Some(titleline) = self
            .element("symTitle")
            .and_then(|element| element.parent_element())
        else {
            return;
        };
        let make = |tag: &str, class: &str, id: Option<&str>| -> Option<web_sys::Element> {
            let element = document.create_element(tag).ok()?;
            let _ = element.set_class_name(class);
            if let Some(id) = id {
                let _ = element.set_attribute("id", id);
            }
            Some(element)
        };
        // 이름 + 종목 코드
        if let Some(heading) = make("div", "symbolHeading", None) {
            if let Some(sym) = self.element("symTitle") {
                let _ = heading.append_child(&sym);
            }
            if let Some(code) = make("span", "symbolCode", Some("symbolCode")) {
                let _ = heading.append_child(&code);
            }
            let _ = titleline.insert_before(&heading, titleline.first_child().as_ref());
        }
        // 가격(등락 색 포함)
        if let Some(quote) = make("div", "quoteHeading", None) {
            if let Some(price) = make("span", "priceChange", Some("priceChange")) {
                let _ = quote.append_child(&price);
            }
            let _ = titleline.append_child(&quote);
        }
        // 자료 상태 줄
        if let Some(basis) = self.element("basisLine") {
            let _ = basis.set_class_name("basis dataHealth");
        }
    }

    fn wire_design_markup(&self) {
        let wire = |id: &str, action: &str| {
            if let Some(element) = self.element(id) {
                let _ = element.set_attribute("data-ui-action", action);
            }
        };
        wire("btnLookup", "lookup");
        wire("btnRefresh", "lookup");
        wire("btnHelp", "help-open");
        wire("tglSig", "toggle-marks");
        wire("tglObs", "toggle-lines");
        wire("wlAddSymbol", "wl-add-symbol");
        wire("wlAddGroup", "wl-group-add");
        wire("wlRefresh", "wl-reload");
        wire("scSearch", "sc-refresh");
        wire("scClose", "sc-close");
        wire("researchRun", "research-run");
        wire("researchLoad", "research-load");
        wire("researchImportPath", "research-import-path");
        wire("openScreener", "screener-tab");
        wire("openSector", "sector-open");
        // 원본 코어 JS가 하던 노출을 Rust가 대신한다(마크업은 hidden 상태로 둔다).
        self.set_hidden("openScreener", false);
        self.set_hidden("openSector", false);
        // 보조지표·저점 구조·판단 근거·패턴 패널은 기본으로 펼쳐 보이게 한다.
        if let Ok(groups) = self.document.query_selector_all("details.detailGroup") {
            for index in 0..groups.length() {
                if let Some(group) = groups.item(index).and_then(|node| node.dyn_into::<web_sys::HtmlDetailsElement>().ok()) {
                    group.set_open(true);
                }
            }
        }
        wire("btnRecent", "sc-review-return");
        wire("btnRecentTop", "sc-review-return");
        wire("helpClose", "help-close");
        wire("settingsClose", "settings-close");
        for (id, tf) in [("tH", "H"), ("tD", "D"), ("tW", "W"), ("tM", "M")] {
            wire(id, "period");
            if let Some(element) = self.element(id) {
                let _ = element.set_attribute("data-tf", tf);
            }
        }
        if let Some(element) = self.element("gridToggle") {
            let _ = element.set_attribute("data-ui-action", "toggle-grid");
        }
    }

    fn element(&self, id: &str) -> Option<Element> {
        self.document.get_element_by_id(id)
    }

    fn set_text(&self, id: &str, text: &str) {
        if let Some(element) = self.element(id) {
            element.set_text_content(Some(text));
        } else {
            push_error(format!("DOM 슬롯 #{id}가 없습니다."));
        }
    }

    fn set_attr(&self, id: &str, key: &str, value: &str) {
        if let Some(element) = self.element(id) {
            let _ = element.set_attribute(key, value);
        }
    }

    fn set_disabled(&self, id: &str, disabled: bool) {
        if let Some(element) = self.element(id) {
            if disabled {
                let _ = element.set_attribute("disabled", "");
            } else {
                let _ = element.remove_attribute("disabled");
            }
        }
    }

    fn set_hidden(&self, id: &str, hidden: bool) {
        if let Some(element) = self.element(id) {
            if hidden {
                let _ = element.set_attribute("hidden", "");
            } else {
                let _ = element.remove_attribute("hidden");
            }
        }
    }

    fn on_action(&mut self, action: &str, _value: &str, card: &str, tab: &str) {
        match action {
            "period" => {
                if card.is_empty() && tab.is_empty() {
                    self.try_period(_value);
                }
            }
            "lookup" => self.apply(true),
            "lookup-code" => self.lookup_code(),
            "sector-node" => self.sector_node_fetch(_value),
            "sc-view" => {
                self.screener_view = Some(_value.to_owned());
                self.render_screener();
            }
            "sc-sort" => {
                if self.screener_sort == _value {
                    self.screener_direction = if self.screener_direction == "asc" { "desc".to_owned() } else { "asc".to_owned() };
                } else {
                    self.screener_direction = if _value == "symbol" { "asc".to_owned() } else { "desc".to_owned() };
                }
                self.screener_sort = _value.to_owned();
                self.render_screener();
            }
            "sc-prepare" => {
                if self.screener_preparing.is_none() {
                    let symbol = _value.to_owned();
                    if !symbol.is_empty() {
                        self.screener_preparing = Some(symbol.clone());
                        self.screener_notice = Some(format!("{symbol} 한 종목의 일봉을 확인하고 있어요."));
                        self.render_screener();
                        let body = serde_json::json!({"symbol": symbol}).to_string();
                        self.fetch_json_with(FetchKind::ScreenerPrepare, "api/screener/prepare", "POST", Some(&body));
                    }
                }
            }
            "screener-tab" => {
                // 새 디자인의 스크리너는 <dialog> 다. 열면서 자료가 없으면 조회한다.
                if self.screener_frames.is_none() && !self.screener_loading {
                    if self.api_mode == ApiMode::Api {
                        self.screener_error = None;
                        self.fetch_screener_frames();
                    }
                }
                self.render_screener();
                self.open_dialog("screenerDialog");
                if let Some(details) = self.element("groupScreener").and_then(|element| element.dyn_into::<web_sys::HtmlDetailsElement>().ok()) {
                    details.set_open(true);
                }
            }
            "sc-close" => self.close_dialog("screenerDialog"),
            "sc-chart" => self.open_screener_review(&_value),
            "sc-review-return" => self.close_screener_review(),
            "sc-refresh" => {
                self.screener_view = None;
                if self.api_mode == ApiMode::Api {
                    self.screener_error = None;
                    self.fetch_screener_frames();
                } else {
                    self.render_screener();
                }
            }
            "toggle-marks" => {
                self.show_marks = !self.show_marks;
                self.sync_toggle_controls();
                self.apply(false);
            }
            "toggle-lines" => {
                self.show_lines = !self.show_lines;
                self.sync_toggle_controls();
                self.apply(false);
            }
            "set-marks" | "set-lines" => {}
            "research-run" => {
                self.research_operation =
                    Some(research::operation_status(research::OperationState::Offline));
                self.render_research();
            }
            "research-load" => {
                if self.api_mode == ApiMode::Api {
                    self.fetch_research();
                } else {
                    self.render_research();
                }
            }
            "research-import-path" => {
                self.research_operation = Some(research::operation_status(
                    research::OperationState::PathError("service offline"),
                ));
                self.render_research();
            }
            "help-open" => self.open_dialog("helpDlg"),
            "help-close" => self.close_dialog("helpDlg"),
            "settings-open" => self.open_dialog("settingsDlg"),
            "settings-close" => self.close_dialog("settingsDlg"),
            "tab" => self.toggle_tab(tab),
            "wl-select" | "wl-group-add" | "wl-add-symbol" | "wl-remove" => {
                self.watchlist_action(action, if action == "wl-select" { card } else { _value });
            }
            "card" => {
                if self.selected_card.as_deref() == Some(card) {
                    self.selected_card = None;
                } else {
                    self.selected_card = Some(card.to_owned());
                }
                self.render_cards();
            }
            other => push_error(format!("알 수 없는 동작: {other}")),
        }
    }

    /// 전략군 전환 UI(버튼 눌림·상세 필드·표기). 디자인 마크업은 그대로 둔다.
    fn sync_family_controls(&self) {
        let low = self.family == "low";
        if let Some(switch) = self.element("strategyFamilySwitch") {
            if let Ok(buttons) = switch.query_selector_all("button[data-entry-family]") {
                for index in 0..buttons.length() {
                    if let Some(element) = buttons.item(index).and_then(|node| node.dyn_into::<web_sys::Element>().ok()) {
                        let pressed = element
                            .get_attribute("data-entry-family")
                            .map(|value| (value == "low") == low)
                            .unwrap_or(false);
                        let _ = element.set_attribute("aria-pressed", if pressed { "true" } else { "false" });
                    }
                }
            }
            if let Some(select) = self.element("entryFamily").and_then(|element| element.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                select.set_value(if low { "low" } else { "legacy" });
            }
        }
        self.set_hidden("legacyStrategies", low);
        self.set_hidden("lowStrategies", !low);
        self.set_text("verdictTag", if low { "저점 매수 · 차트 신호" } else { "추세추종 · 차트 신호" });
    }

    fn on_change(&mut self, id: &str, value: &str) {
        if id == "entryFamily" {
            self.family = if value == "low" { "low".to_owned() } else { "legacy".to_owned() };
            self.sync_family_controls();
            self.apply(true);
            return;
        }
        match id {
            "sym" => {
                if !value.is_empty() && value != self.symbol {
                    self.symbol = value.to_owned();
                    self.selected_card = None;
                    self.apply(true);
                }
            }
            "signalStrategy" => {
                if !value.is_empty() && value != self.strategy {
                    self.strategy = value.to_owned();
                    self.selected_card = None;
                    self.apply(false);
                }
            }
            "indicatorChoice" => {
                if !value.is_empty() && value != self.indicator_kind {
                    self.indicator_kind = value.to_owned();
                    self.apply(false);
                }
            }
            "setMarks" => {
                self.show_marks = value == "true";
                self.sync_toggle_controls();
                self.apply(false);
            }
            "setLines" => {
                self.show_lines = value == "true";
                self.sync_toggle_controls();
                self.apply(false);
            }
            _ => {}
        }
    }

    /// 코드 직접 조회 — API 모드에서만 서버에 묻는다(파일 모드는 내장 자료 유지).
    fn lookup_code(&mut self) {
        let Some(input) = self.element("symCode").and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok()) else {
            return;
        };
        let code = input.value().trim().to_uppercase();
        if code.is_empty() {
            return;
        }
        if self.api_mode != ApiMode::Api {
            self.set_text("netState", "API 모드에서만 서버 종목 코드 조회를 지원합니다 · 현재 내장 자료 모드");
            return;
        }
        input.set_value("");
        self.symbol = code;
        self.tf = "D".to_owned();
        self.selected_card = None;
        self.api_request_key = None;
        self.api_frame = None;
        self.api_payload = None;
        self.api_frame_symbol = None;
        self.api_frame_tf = None;
        self.api_error = None;
        self.apply(true);
    }

    /// 주기 전환. 고정 자료에 없는 주기는 다른 주기로 대체하지 않고 알린다.
    /// API 모드에서는 서버가 D/W/M(weekly·monthly 포함)·H4(intraday)를 주므로 그대로 요청한다.
    fn try_period(&mut self, tf: &str) {
        if self.api_mode == ApiMode::Api && tf == "H" {
            self.tf = "H4".to_owned();
            self.selected_card = None;
            self.apply(true);
            return;
        }
        if self.api_mode == ApiMode::Api && matches!(tf, "D" | "W" | "M") {
            self.tf = tf.to_owned();
            self.selected_card = None;
            self.apply(true);
            return;
        }
        if !panels::AVAILABLE_PERIODS.contains(&tf) || self.fixture.frame(&self.symbol, tf).is_none() {
            let note = panels::period_note(tf);
            self.set_text("netState", &note);
            return;
        }
        if tf == self.tf {
            return;
        }
        self.tf = tf.to_owned();
        self.selected_card = None;
        self.apply(true);
    }

    fn open_dialog(&self, id: &str) {
        if let Some(dialog) = self.element(id).and_then(|element| element.dyn_into::<HtmlDialogElement>().ok()) {
            if !dialog.open() {
                dialog.show_modal().ok();
            }
        }
    }

    fn close_dialog(&self, id: &str) {
        if let Some(dialog) = self.element(id).and_then(|element| element.dyn_into::<HtmlDialogElement>().ok()) {
            if dialog.open() {
                dialog.close();
            }
        }
    }

    /// details 그룹 탭: 선택한 그룹을 열고 나머지를 닫는다. 같은 탭을 다시 누르면 닫는다.
    fn toggle_tab(&mut self, target: &str) {
        if target.is_empty() {
            return;
        }
        let groups = ["groupEntry", "groupEvidence", "groupPatterns", "groupResearch"];
        let was_open = self
            .element(target)
            .and_then(|element| element.dyn_into::<web_sys::HtmlDetailsElement>().ok())
            .map(|details| details.open())
            .unwrap_or(false);
        for group in groups {
            if let Some(details) = self
                .element(group)
                .and_then(|element| element.dyn_into::<web_sys::HtmlDetailsElement>().ok())
            {
                details.set_open(group == target && !was_open);
            }
        }
        self.sync_tab_attrs();
    }

    fn sync_tab_attrs(&self) {
        for (tab_id, group) in [
            ("tabEntry", "groupEntry"),
            ("tabEvidence", "groupEvidence"),
            ("tabPatterns", "groupPatterns"),
            ("tabResearch", "groupResearch"),
        ] {
            let open = self
                .element(group)
                .and_then(|element| element.dyn_into::<web_sys::HtmlDetailsElement>().ok())
                .map(|details| details.open())
                .unwrap_or(false);
            self.set_attr(tab_id, "aria-selected", if open { "true" } else { "false" });
        }
    }

    fn sync_toggle_controls(&self) {
        self.set_attr("tglSig", "aria-pressed", if self.show_marks { "true" } else { "false" });
        self.set_attr("tglObs", "aria-pressed", if self.show_lines { "true" } else { "false" });
        if let Some(input) = self.element("setMarks").and_then(|element| element.dyn_into::<HtmlInputElement>().ok()) {
            input.set_checked(self.show_marks);
        }
        if let Some(input) = self.element("setLines").and_then(|element| element.dyn_into::<HtmlInputElement>().ok()) {
            input.set_checked(self.show_lines);
        }
    }

    /// 슬롯·카드·차트를 현재 상태로 다시 그린다.
    fn apply(&mut self, reset_view: bool) {
        let symbol = self.symbol.clone();
        let mut name = self.fixture.symbol_name(&symbol);
        let tf = self.tf.clone();
        let strategy = self.strategy.clone();
        // API 모드에서는 서버 원문 프레임으로, 그 외에는 내장 고정 자료로 패널을 만든다.
        let api_frame = if self.api_mode == ApiMode::Api
            && self.api_frame_symbol.as_deref() == Some(symbol.as_str())
            && self.api_frame_tf.as_deref() == Some(tf.as_str())
        {
            self.api_payload
                .as_ref()
                .and_then(|payload| api::frame_for_timeframe(payload, &tf))
                .cloned()
        } else {
            None
        };
        if let Some(payload) = &self.api_payload {
            if let Some(label) = payload.get("name").and_then(Value::as_str) {
                if !label.is_empty() {
                    name = label.to_owned();
                }
            }
        }
        let api_mode = self.api_mode == ApiMode::Api;
        let frame_exists = if api_mode {
            api_frame.is_some()
        } else {
            self.fixture.frame(&symbol, &tf).is_some()
        };
        let stage3_fixtures = stage3::parse_fixtures();
        let stage3_state = stage3::build_stage3(&stage3_fixtures, &symbol, &tf);
        let mut cards: Option<Vec<CardView>> = None;
        let mut panels_state: Option<PanelState> = None;
        let slots: Vec<(String, String)> = if api_mode {
            match api_frame {
                Some(frame) => {
                    let now = js_sys::Date::now() as i64;
                    match panels::build_panel_frame(
                        &frame,
                        &name,
                        &symbol,
                        &tf,
                        &strategy,
                        &self.indicator_kind,
                        now,
                        None,
                    ) {
                        Ok(Some(state)) => {
                            let slot_list = state.slots();
                            cards = Some(state.cards.clone());
                            panels_state = Some(state);
                            slot_list
                        }
                        Ok(None) => panels::unavailable_slots(&symbol, &name, &tf, &strategy),
                        Err(error) => {
                            push_error(format!("패널 계산: {error}"));
                            panels::unavailable_slots(&symbol, &name, &tf, &strategy)
                        }
                    }
                }
                // API 모드에서 서버 오류·자료 없음이면 내장 고정 자료로 대신하지 않는다.
                None => panels::unavailable_slots(&symbol, &name, &tf, &strategy),
            }
        } else if !frame_exists {
            panels::unavailable_slots(&symbol, &name, &tf, &strategy)
        } else if !panels::supports_entry_panels(&tf) {
            panels::unsupported_slots(&symbol, &name, &tf)
        } else {
            match panels::build_panel(&self.fixture, &symbol, &tf, &strategy, &self.indicator_kind) {
                Ok(Some(state)) => {
                    let slot_list = state.slots();
                    cards = Some(state.cards.clone());
                    panels_state = Some(state);
                    slot_list
                }
                Ok(None) => panels::unavailable_slots(&symbol, &name, &tf, &strategy),
                Err(error) => {
                    push_error(format!("패널 계산: {error}"));
                    panels::unavailable_slots(&symbol, &name, &tf, &strategy)
                }
            }
        };
        let mut slots = slots;
        for (id, text) in &stage3_state.slots {
            match slots.iter_mut().find(|(slot_id, _)| slot_id == id) {
                Some((_, slot_text)) => *slot_text = text.clone(),
                None => slots.push((id.clone(), text.clone())),
            }
        }
        self.apply_api_slots(&mut slots);
        if self.family == "low" {
            let slot = |id: &str| slots.iter().find(|(slot, _)| slot == id).map(|(_, text)| text.clone());
            if let (Some(status), Some(note)) = (slot("lowStructureStatus"), slot("lowStructureNote")) {
                for (id, text) in [("entryTitle", status), ("entryReason", note), ("verdictLabel", "저점 매수".to_owned())] {
                    if let Some(entry) = slots.iter_mut().find(|(slot, _)| *slot == id) {
                        entry.1 = text;
                    } else {
                        slots.push((id.to_owned(), text));
                    }
                }
            }
        }
        for (id, text) in &slots {
            self.set_text(id, text);
        }
        // 주기·자료에 관계없이 헤더의 종목·가격·기준일은 그 주기 프레임에서만 만든다.
        self.update_header();
        self.panels = panels_state;
        self.stage3 = Some(stage3_state.clone());
        self.sync_controls(&symbol, &tf, &strategy);
        self.sync_toggle_controls();
        self.sync_tab_attrs();
        self.render_cards_with(cards.as_deref());
        self.render_stage2();
        self.render_stage3(&stage3_state);
        self.render_side_texts(frame_exists);
        if self.api_mode == ApiMode::Api {
            if let Some(basis) = &self.api_basis {
                self.set_text("basisLine", basis);
            }
        }
        self.render_overlay();
        self.render_chart(reset_view);
        self.realtime_sync();
        self.api_sync();
        self.research_sync();
        self.publish_state();
    }

    /// 헤더(종목·가격·자료 기준일)를 현재 주기 프레임에서 채운다.
    fn update_header(&self) {
        if self.screener_review.is_some() {
            return;
        }
        // API 모드에서는 서버 프레임, 그 외에는 내장 고정 자료로 헤더를 만든다.
        let server_frame = (self.api_mode == ApiMode::Api)
            .then(|| {
                self.api_payload
                    .as_ref()
                    .and_then(|payload| api::frame_for_timeframe(payload, &self.tf))
                    .cloned()
            })
            .flatten();
        let frame = match &server_frame {
            Some(frame) => frame,
            None => match self.fixture.frame(&self.symbol, &self.tf) {
                Some(frame) => frame,
                None => return,
            },
        };
        let Some(last) = frame.get("candles").and_then(Value::as_array).and_then(|list| list.last()) else {
            return;
        };
        let name = self
            .api_payload
            .as_ref()
            .and_then(|payload| payload.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.fixture.symbol_name(&self.symbol));
        self.set_text("symTitle", &name);
        self.set_text("symbolCode", &self.symbol);
        self.set_text("priceChange", &fmt::price(&self.symbol, last.get("close")));
        // 전일 종가와 비교해 등락 색을 정한다(원본 새 디자인의 .priceChange 톤).
        let candles = frame.get("candles").and_then(Value::as_array);
        let previous = candles
            .and_then(|list| list.len().checked_sub(2))
            .and_then(|index| candles.and_then(|list| list.get(index)))
            .and_then(|candle| candle.get("close"))
            .and_then(Value::as_f64);
        let close = last.get("close").and_then(Value::as_f64);
        let tone = match (close, previous) {
            (Some(close), Some(previous)) if close < previous => "down",
            (Some(close), Some(previous)) if close > previous => "up",
            _ => "flat",
        };
        self.set_attr("priceChange", "data-tone", tone);
        self.set_text(
            "basisLine",
            &format!(
                "시장 자료 {} · {} · {}",
                fmt::time(last.get("time")),
                panels::timeframe_word(&self.tf),
                panels::SOURCE_LABEL
            ),
        );
    }

    fn sync_controls(&self, symbol: &str, tf: &str, strategy: &str) {
        if let Some(select) = self.element("sym").and_then(|element| element.dyn_into::<HtmlSelectElement>().ok()) {
            select.set_value(symbol);
        }
        if let Some(select) = self.element("signalStrategy").and_then(|element| element.dyn_into::<HtmlSelectElement>().ok()) {
            select.set_value(strategy);
        }
        if let Some(select) = self.element("indicatorChoice").and_then(|element| element.dyn_into::<HtmlSelectElement>().ok()) {
            select.set_value(&self.indicator_kind);
        }
        for (id, period) in PERIOD_BUTTONS {
            self.set_attr(id, "aria-pressed", if period == tf { "true" } else { "false" });
        }
        self.set_text(
            "netState",
            &format!(
                "고정 자료(내장) · 서버 미연결 · {} · 전략 {strategy}",
                panels::timeframe_word(tf)
            ),
        );
    }

    fn clear_children(&self, id: &str) {
        if let Some(element) = self.element(id) {
            while let Some(child) = element.first_child() {
                let _ = element.remove_child(&child);
            }
        }
    }

    fn create(&self, tag: &str) -> Option<Element> {
        self.document.create_element(tag).ok()
    }

    /// 2단계 패널(지표·매물대·저점 구조·종합판단)을 DOM에 반영한다.
    fn render_stage2(&self) {
        let Some(stage2) = self.panels.as_ref().and_then(|panel| panel.stage2.as_ref()) else {
            self.render_stage2_absent();
            return;
        };
        self.set_hidden("indicatorBody", stage2.indicator.body_hidden);
        self.set_hidden("indicatorComponents", stage2.indicator.components_hidden);
        self.set_hidden("verdictEvidence", stage2.verdict.evidence_text.is_empty());
        self.set_attr("verdictPanel", "data-verdict", &stage2.verdict.code);
        self.set_attr("verdictPanel", "data-tone", &stage2.verdict.tone);
        self.render_volume_rows(&stage2.volume);
        self.render_low_structure(&stage2.low);
        self.draw_indicator_chart(&stage2.indicator);
    }

    /// 일봉 자료가 없거나 주봉인 경우: 다른 주기 계산으로 대신하지 않고 미연결을 알린다.
    fn render_stage2_absent(&self) {
        self.clear_indicator_canvas();
        self.clear_children("volumeProfileRows");
        self.clear_children("lowStructureFacts");
        self.clear_children("lowStructureEvidence");
        self.clear_children("indicatorChart");
        self.set_hidden("verdictEvidence", true);
        self.set_attr("verdictPanel", "data-verdict", "wait");
        self.set_attr("verdictPanel", "data-tone", "neutral");
        self.set_text("indicatorValue", "미이식");
        self.set_text("indicatorStatus", "이 주기 미연결");
        self.set_text(
            "indicatorHelp",
            "이 단계는 일봉에서 지표·매물대·저점 구조·종합판단을 표시합니다. 다른 주기의 계산을 이 주기로 바꾸지 않습니다.",
        );
        self.set_hidden("indicatorBody", false);
        self.set_hidden("indicatorComponents", true);
        self.set_text("volumeProfileSummary", "일봉에서만 표시합니다. 다른 주기의 매물대로 대신하지 않습니다.");
        self.set_text("volumeProfileBasis", "");
        self.set_text("lowStructureStatus", "일봉에서만 표시합니다.");
        self.set_text("lowStructureNote", "다른 주기의 저점 구조를 이 주기 구조로 바꾸지 않습니다.");
        self.set_text("lowStructureSource", "");
        self.set_text("lowStructureNote", "다른 주기의 저점 구조를 이 주기 구조로 바꾸지 않습니다.");
    }

    fn clear_indicator_canvas(&self) {
        let Some(canvas) = self
            .element("indicatorChart")
            .and_then(|element| element.dyn_into::<HtmlCanvasElement>().ok())
        else {
            return;
        };
        let Ok(Some(context)) = canvas.get_context("2d") else {
            return;
        };
        let Ok(context) = context.dyn_into::<CanvasRenderingContext2d>() else {
            return;
        };
        let background = self.theme_color("--card", "#191d25");
        let _ = context.set_fill_style_str(&background);
        context.fill_rect(0.0, 0.0, canvas.width() as f64, canvas.height() as f64);
    }

    fn render_volume_rows(&self, volume: &crate::stage2::VolumeView) {
        let Some(tbody) = self.element("volumeProfileRows") else {
            return;
        };
        self.clear_children("volumeProfileRows");
        for row in &volume.rows {
            let Some(tr) = self.create("tr") else {
                return;
            };
            if row.peak {
                let _ = tr.set_class_name("vpPeak");
            }
            if let Some(price) = self.create("td") {
                price.set_text_content(Some(&row.price));
                let _ = tr.append_child(&price);
            }
            if let Some(share) = self.create("td") {
                if let Some(bar) = self.create("span") {
                    let _ = bar.set_class_name("vpBar");
                    let percent: f64 = row
                        .share
                        .trim_end_matches('%')
                        .parse()
                        .unwrap_or(0.0);
                    let _ = bar.set_attribute("style", &format!("width:{percent}%"));
                    let _ = bar.set_attribute("aria-hidden", "true");
                    let _ = share.append_child(&bar);
                }
                if let Some(text) = self.create("span") {
                    text.set_text_content(Some(&row.share));
                    let _ = share.append_child(&text);
                }
                let _ = tr.append_child(&share);
            }
            if let Some(count) = self.create("td") {
                count.set_text_content(Some(&row.volume));
                let _ = tr.append_child(&count);
            }
            let _ = tbody.append_child(&tr);
        }
    }

    fn render_low_structure(&self, low: &crate::stage2::LowView) {
        self.clear_children("lowStructureFacts");
        if let Some(container) = self.element("lowStructureFacts") {
            for (label, value) in &low.facts {
                let Some(card) = self.create("div") else {
                    return;
                };
                let _ = card.set_class_name("lowFact");
                if let Some(title) = self.create("span") {
                    title.set_text_content(Some(label));
                    let _ = card.append_child(&title);
                }
                if let Some(strong) = self.create("strong") {
                    strong.set_text_content(Some(value));
                    let _ = card.append_child(&strong);
                }
                let _ = container.append_child(&card);
            }
        }
        self.clear_children("lowStructureEvidence");
        if let Some(container) = self.element("lowStructureEvidence") {
            for line in &low.evidence {
                if let Some(paragraph) = self.create("p") {
                    paragraph.set_text_content(Some(line));
                    let _ = container.append_child(&paragraph);
                }
            }
        }
    }

    /// 지표 미니 차트. 원본은 lightweight-charts를 쓰지만 이 단계는 Rust 캔버스로
    /// 같은 시계열만 그린다(원본과 픽셀 동일 주장 없음). 시계열은 검증된 state/봉 출력이다.
    /// 디자인 CSS 변수를 읽어 캔버스 색을 화면 테마와 맞춘다.
    fn theme_color(&self, name: &str, fallback: &str) -> String {
        let Some(window) = window() else {
            return fallback.to_owned();
        };
        let Some(body) = window.document().and_then(|document| document.body()) else {
            return fallback.to_owned();
        };
        window
            .get_computed_style(&body)
            .ok()
            .flatten()
            .and_then(|style| style.get_property_value(name).ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| fallback.to_owned())
    }

    fn draw_indicator_chart(&self, indicator: &IndicatorView) {
        let Some(element) = self.element("indicatorChart") else {
            return;
        };
        let canvas = match element.clone().dyn_into::<HtmlCanvasElement>() {
            Ok(canvas) => canvas,
            Err(_) => {
                let existing = element
                    .query_selector("canvas")
                    .ok()
                    .flatten()
                    .and_then(|node| node.dyn_into::<HtmlCanvasElement>().ok());
                match existing {
                    Some(canvas) => canvas,
                    None => {
                        let Some(document) = window().and_then(|window| window.document()) else {
                            return;
                        };
                        let Ok(node) = document.create_element("canvas") else {
                            return;
                        };
                        let Ok(canvas) = node.dyn_into::<HtmlCanvasElement>() else {
                            return;
                        };
                        let _ = canvas.set_attribute("style", "width:100%;height:100%;display:block");
                        if element.append_child(&canvas).is_err() {
                            return;
                        }
                        canvas
                    }
                }
            }
        };
        let width = canvas.client_width() as f64;
        let height = canvas.client_height() as f64;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let dpr = window()
            .map(|window| window.device_pixel_ratio())
            .filter(|ratio| ratio.is_finite() && *ratio >= 1.0)
            .unwrap_or(1.0)
            .min(4.0);
        canvas.set_width((width * dpr).round() as u32);
        canvas.set_height((height * dpr).round() as u32);
        let Ok(Some(context)) = canvas.get_context("2d") else {
            return;
        };
        let Ok(context) = context.dyn_into::<CanvasRenderingContext2d>() else {
            return;
        };
        let _ = context.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        let background = self.theme_color("--card", "#191d25");
        let line_color = self.theme_color("--line", "#323b49");
        let ink = self.theme_color("--sub", "#a4afc0");
        let accent = self.theme_color("--accent", "#73a9ff");
        let _ = context.set_fill_style_str(&background);
        context.fill_rect(0.0, 0.0, width, height);
        let right = 52.0_f64;
        let plot_width = (width - right).max(1.0);
        let series = &indicator.series;
        if series.len() < 2 || indicator.unsupported {
            return;
        }
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for (_, value) in series {
            min = min.min(*value);
            max = max.max(*value);
        }
        if !min.is_finite() || !max.is_finite() {
            return;
        }
        // RSI는 0~100 고정 축이 읽기 쉽다.
        let fixed = matches!(indicator.kind.as_str(), "rsi" | "volume");
        let (lo, hi) = if fixed { (0.0_f64, 100.0_f64) } else { (min, max) };
        let span = (hi - lo).max(1e-9);
        let y_for = |value: f64| 8.0 + (hi - value) / span * (height - 16.0);
        // 그리드·축 라벨.
        let _ = context.set_font("10px system-ui, sans-serif");
        let _ = context.set_text_baseline("middle");
        for step in 0..=4 {
            let value = lo + span * step as f64 / 4.0;
            let y = y_for(value);
            let _ = context.set_stroke_style_str(&line_color);
            let _ = context.set_line_width(1.0);
            context.begin_path();
            context.move_to(0.0, y);
            context.line_to(plot_width, y);
            context.stroke();
            let _ = context.set_fill_style_str(&ink);
            let _ = context.fill_text(&format!("{value:.2}"), plot_width + 6.0, y);
        }
        // RSI 30/70 기준선.
        if indicator.kind == "rsi" {
            for level in [30.0_f64, 70.0] {
                let y = y_for(level);
                let _ = context.set_stroke_style_str(&accent);
                let _ = context.set_line_width(1.0);
                context.set_line_dash(&js_sys::Array::of2(&2.into(), &4.into())).ok();
                context.begin_path();
                context.move_to(0.0, y);
                context.line_to(plot_width, y);
                context.stroke();
                let _ = context.set_line_dash(&js_sys::Array::new()).ok();
            }
        }
        let color = match indicator.kind.as_str() {
            "atr" => self.theme_color("--warning", "#f2bb68"),
            "volume" => self.theme_color("--up", "#ff777f"),
            _ => accent.clone(),
        };
        // 영역 채움(위는 옅게, 아래는 투명).
        let gradient = context.create_linear_gradient(0.0, 0.0, 0.0, height);
        let _ = gradient.add_color_stop(0.0, &color);
        let _ = gradient.add_color_stop(1.0, "rgba(0,0,0,0)");
        context.set_fill_style_canvas_gradient(&gradient);
        context.set_global_alpha(0.22);
        context.begin_path();
        for (position, (_, value)) in series.iter().enumerate() {
            let x = plot_width * position as f64 / (series.len() - 1).max(1) as f64;
            let y = y_for(*value);
            if position == 0 {
                context.move_to(x, y);
            } else {
                context.line_to(x, y);
            }
        }
        context.line_to(plot_width, height);
        context.line_to(0.0, height);
        context.close_path();
        context.fill();
        context.set_global_alpha(1.0);
        let _ = context.set_stroke_style_str(&color);
        let _ = context.set_line_width(1.8);
        context.begin_path();
        for (position, (_, value)) in series.iter().enumerate() {
            let x = plot_width * position as f64 / (series.len() - 1).max(1) as f64;
            let y = y_for(*value);
            if position == 0 {
                context.move_to(x, y);
            } else {
                context.line_to(x, y);
            }
        }
        context.stroke();
    }

    /// 3단계 패널(패턴·구조 근거·모니터 상태) DOM. 사회/제어 호출 없음.
    fn render_stage3(&self, stage3: &Stage3) {
        let build_list = |id: &str, items: &[String], empty: &str, class: &str| {
            self.clear_children(id);
            if let Some(container) = self.element(id) {
                for text in items {
                    let Some(node) = self.create(if class == "button" { "button" } else { "p" }) else {
                        return;
                    };
                    if class == "button" {
                        let _ = node.set_attribute("type", "button");
                    }
                    node.set_text_content(Some(text));
                    let _ = container.append_child(&node);
                }
                if items.is_empty() {
                    if let Some(node) = self.create("p") {
                        node.set_text_content(Some(empty));
                        let _ = container.append_child(&node);
                    }
                }
            }
        };
        if stage3.pattern.visible {
            self.set_hidden("patternPanel", false);
            self.clear_children("patternLevels");
            if let Some(grid) = self.element("patternLevels") {
                for card in &stage3.pattern.levels {
                    let Some(node) = self.create("div") else {
                        return;
                    };
                    let _ = node.set_class_name("patternCard");
                    let _ = node.set_attribute("data-state", &card.state);
                    for (index, line) in card.lines.iter().enumerate() {
                        let tag = if index == 0 { "strong" } else { "div" };
                        if let Some(child) = self.create(tag) {
                            child.set_text_content(Some(line));
                            let _ = node.append_child(&child);
                        }
                    }
                    let _ = grid.append_child(&node);
                }
            }
            build_list("patternEvents", &stage3.pattern.events, &stage3.pattern.empty_events, "button");
        } else {
            self.set_hidden("patternPanel", false);
        }
        self.clear_children("structureEvidenceChoice");
        if let Some(select) = self
            .element("structureEvidenceChoice")
            .and_then(|element| element.dyn_into::<HtmlSelectElement>().ok())
        {
            for (value, text) in &stage3.structure.choices {
                if let Ok(option) = self.document.create_element("option") {
                    let _ = option.set_attribute("value", value);
                    option.set_text_content(Some(text));
                    let _ = select.append_child(&option);
                }
            }
            select.set_value(&stage3.structure.selected);
        }
        self.clear_children("structureEvidenceCards");
        if let Some(container) = self.element("structureEvidenceCards") {
            if let Some(card) = self.create("div") {
                let _ = card.set_class_name("patternCard");
                for (index, line) in stage3.structure.card_lines.iter().enumerate() {
                    let tag = if index == 0 { "strong" } else { "div" };
                    if let Some(child) = self.create(tag) {
                        child.set_text_content(Some(line));
                        let _ = card.append_child(&child);
                    }
                }
                let _ = container.append_child(&card);
            }
        }
        build_list("structureEvidenceEvents", &stage3.structure.events, &stage3.structure.empty_events, "button");
        self.clear_children("monitorRows");
        if let Some(container) = self.element("monitorRows") {
            for row in &stage3.monitor.rows {
                let Some(node) = self.create("div") else {
                    return;
                };
                let _ = node.set_class_name("monitorRow");
                if let Some(name) = self.create("strong") {
                    name.set_text_content(Some(&row.name));
                    let _ = node.append_child(&name);
                }
                if let Some(status) = self.create("span") {
                    let _ = status.set_class_name("monitorStatus");
                    status.set_text_content(Some(&row.label));
                    let _ = status.set_attribute("title", &row.title);
                    let _ = node.append_child(&status);
                }
                let _ = container.append_child(&node);
            }
            if stage3.monitor.rows.is_empty() {
                if let Some(node) = self.create("p") {
                    node.set_text_content(Some("감시 목록 합성 응답이 없습니다."));
                    let _ = container.append_child(&node);
                }
            }
        }
        build_list("monitorEvents", &stage3.monitor.events, &stage3.monitor.empty_events, "p");
    }

    fn render_side_texts(&self, frame_exists: bool) {
        if !frame_exists {
            return;
        }
        let Some(frame) = self.fixture.frame(&self.symbol, &self.tf) else {
            return;
        };
        let Some(candles) = frame.get("candles").and_then(Value::as_array) else {
            return;
        };
        let Some(last) = candles.last() else {
            return;
        };
        let time = fmt::time(last.get("time"));
        for (id, key) in [
            ("readOpen", "open"),
            ("readHigh", "high"),
            ("readLow", "low"),
            ("readClose", "close"),
        ] {
            self.set_text(id, &fmt::price(&self.symbol, last.get(key)));
        }
        self.set_text("readDate", &time);
        self.set_text("readVolume", &intl_number(fmt::to_number(&last.get("volume").cloned().unwrap_or(Value::Null)), 0));
        let observation = self
            .panels
            .as_ref()
            .map(|panel| panel.obs.label.clone())
            .unwrap_or_else(|| "판단 보류".to_owned());
        self.set_text("readObservation", &observation);
        self.set_text("readObsKey", "관찰 · 기준일 고정");
        self.set_text("readSignalKey", &format!("{} 신호 · 기준일 고정", self.strategy));
        self.set_text("readSignal", &self.signal_text(frame, last));
        let count = candles.len();
        self.set_text(
            "chartStatusLine",
            &format!(
                "관찰 {} · 선택 전략 {} · 봉 {}개 · 주기 {}",
                observation,
                self.strategy,
                count,
                panels::timeframe_word(&self.tf)
            ),
        );
        self.set_text(
            "chartSr",
            &format!(
                "{} · {}개 봉 · 관찰 {} · 휠 확대 축소, 좌우 드래그, ←/→ 선택, Esc 초기화",
                self.panels.as_ref().map(|panel| panel.sym_title.clone()).unwrap_or_default(),
                count,
                observation
            ),
        );
        self.set_text(
            "entryStrategySummary",
            &format!("선택 전략 {} · 조합 all · maxAtr 0.5 · 주기 {}", self.strategy, panels::timeframe_word(&self.tf)),
        );
        self.set_text("verdictMeta", &format!("고정 자료 · 공급처 미호출 · {}", panels::timeframe_word(&self.tf)));
    }

    /// 선택 기준봉의 전략 신호 표시. 표식은 검증된 produce 출력(`frame.marks`)을 그대로 쓴다.
    fn signal_text(&self, frame: &Value, candle: &Value) -> String {
        let marks = frame.get("marks").and_then(|marks| marks.get(&self.strategy));
        let time = candle.get("time").cloned().unwrap_or(Value::Null);
        let sides: Vec<&str> = marks
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter(|mark| mark.get("time") == Some(&time))
                    .filter_map(|mark| mark.get("side").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default();
        if sides.is_empty() {
            return "조건 없음".to_owned();
        }
        let provisional = frame.get("confirmed").and_then(Value::as_bool) == Some(false);
        let text = sides
            .iter()
            .map(|side| if *side == "entry" { "진입 조건" } else { "이탈 조건" })
            .collect::<Vec<_>>()
            .join(" · ");
        if provisional {
            format!("잠정 · {text}")
        } else {
            text
        }
    }

    fn render_overlay(&self) {
        let has_frame = self.fixture.frame(&self.symbol, &self.tf).is_some();
        if has_frame {
            self.set_hidden("chartOverlay", true);
            self.set_hidden("obsOverlay", self.panels.is_none());
            self.set_attr("chart", "aria-busy", "false");
        } else {
            self.set_hidden("chartOverlay", false);
            self.set_text("chartOverlay", &format!("{} 자료 없음", panels::timeframe_word(&self.tf)));
            self.set_hidden("obsOverlay", true);
        }
    }

    fn render_cards(&mut self) {
        let cards = self.panels.as_ref().map(|panel| panel.cards.clone());
        self.render_cards_with(cards.as_deref());
    }

    /// 근거 카드 DOM. 내용은 검증된 관찰 모델의 evidence에서 온 문자열뿐이다.
    fn render_cards_with(&mut self, cards: Option<&[CardView]>) {
        let Some(container) = self.element("cards") else {
            return;
        };
        while let Some(child) = container.first_child() {
            let _ = container.remove_child(&child);
        }
        let Some(cards) = cards else {
            self.set_hidden("evDetail", true);
            return;
        };
        for card in cards {
            let Ok(node) = self.document.create_element("div") else {
                push_error("카드 요소를 만들지 못했습니다.");
                return;
            };
            let _ = node.set_class_name("card");
            if let Ok(heading) = self.document.create_element("h3") {
                heading.set_text_content(Some(&format!("{} ", card.title)));
                if let Ok(badge) = self.document.create_element("span") {
                    let _ = badge.set_class_name(&format!("status {}", card.badge_class));
                    badge.set_text_content(Some(&format!("[{}]", card.badge)));
                    let _ = heading.append_child(&badge);
                }
                let _ = node.append_child(&heading);
            }
            if let Ok(one) = self.document.create_element("p") {
                let _ = one.set_class_name("one");
                one.set_text_content(Some(&card.one));
                let _ = node.append_child(&one);
            }
            if let Ok(button) = self.document.create_element("button") {
                let _ = button.set_class_name("godetail");
                let _ = button.set_attribute("type", "button");
                let _ = button.set_attribute("data-ui-action", "card");
                let _ = button.set_attribute("data-card", &card.id);
                let selected = self.selected_card.as_deref() == Some(card.id.as_str());
                let _ = button.set_attribute("aria-expanded", if selected { "true" } else { "false" });
                button.set_text_content(Some(if selected { "상세 닫기" } else { "조건 자세히" }));
                let _ = node.append_child(&button);
            }
            let _ = container.append_child(&node);
        }
        self.render_card_detail(cards);
    }

    fn render_card_detail(&self, cards: &[CardView]) {
        let Some(detail) = self.element("evDetail") else {
            return;
        };
        while let Some(child) = detail.first_child() {
            let _ = detail.remove_child(&child);
        }
        let Some(selected) = self
            .selected_card
            .as_deref()
            .and_then(|id| cards.iter().find(|card| card.id == id))
        else {
            self.set_hidden("evDetail", true);
            return;
        };
        if let Ok(heading) = self.document.create_element("h3") {
            heading.set_text_content(Some(&format!("{} — 관측값과 기준값", selected.title)));
            let _ = detail.append_child(&heading);
        }
        if let Ok(list) = self.document.create_element("dl") {
            for (key, value) in &selected.rows {
                if let Ok(term) = self.document.create_element("dt") {
                    term.set_text_content(Some(key));
                    let _ = list.append_child(&term);
                }
                if let Ok(description) = self.document.create_element("dd") {
                    description.set_text_content(Some(value));
                    let _ = list.append_child(&description);
                }
            }
            let _ = detail.append_child(&list);
        }
        self.set_hidden("evDetail", false);
    }

    fn state_value(&self) -> Value {
        json!({
            "protocol": crate::UI_PROTOCOL,
            "symbol": self.symbol,
            "tf": self.tf,
            "strategy": self.strategy,
            "indicatorKind": self.indicator_kind,
            "showMarks": self.show_marks,
            "showLines": self.show_lines,
            "hasFrame": self.fixture.frame(&self.symbol, &self.tf).is_some(),
            "panel": self.panels.is_some(),
            "stage2": self.panels.as_ref().and_then(|panel| panel.stage2.as_ref()).is_some(),
            "api": {
                "mode": self.api_mode_name(),
                "loading": self.api_loading,
                "error": self.api_error.as_ref().map(DataError::display),
                "frameSymbol": self.api_frame_symbol,
                "frameTf": self.api_frame_tf,
                "candleCount": self.api_frame.as_ref().and_then(|frame| frame.get("candles")).and_then(Value::as_array).map_or(0, Vec::len),
            },
            "research": {
                "mode": self.research_payload.as_ref().and_then(|value| value.get("available")).and_then(Value::as_bool),
                "loading": self.research_loading,
                "hasPayload": self.research_payload.is_some(),
                "httpOk": self.research_http_ok,
            },
            "screener": {
                "mode": self.api_mode_name(),
                "loading": self.screener_loading,
                "error": self.screener_error,
                "hasFrames": self.screener_frames.is_some(),
            },
            "sector": {
                "mode": self.api_mode_name(),
                "catalog": self.sector_catalog.is_some(),
                "overview": self.sector_overview.is_some(),
                "detail": self.sector_detail.is_some(),
                "error": self.sector_error,
            },
            "stage3": self.stage3.as_ref().map(|stage3| serde_json::json!({
                "patternVisible": stage3.pattern.visible,
                "structureVisible": stage3.structure.visible,
                "monitorVisible": stage3.monitor.visible,
                "overlayCount": stage3.overlays.len(),
            })),
            "cardCount": self.panels.as_ref().map(|panel| panel.cards.len()).unwrap_or(0),
            "errorCount": ERRORS.with(|errors| errors.borrow().len()),
        })
    }

    fn publish_state(&self) {
        let Some(window) = window() else {
            return;
        };
        let text = serde_json::to_string(&self.state_value()).unwrap_or_else(|_| "{}".to_owned());
        let _ = Reflect::set(&window, &JsValue::from_str("__chartUiState"), &JsValue::from_str(&text));
        let panels = self
            .panels
            .as_ref()
            .map(|panel| panel.to_json().to_string())
            .unwrap_or_else(|| "null".to_owned());
        let _ = Reflect::set(&window, &JsValue::from_str("__chartUiPanels"), &JsValue::from_str(&panels));
        let _ = Reflect::set(&window, &JsValue::from_str("__chartUiFrameJson"), &JsValue::from_str(&self.last_frame_json));
        let _ = Reflect::set(&window, &JsValue::from_str("__chartUiViewJson"), &JsValue::from_str(&self.last_view_json));
        let errors = ERRORS.with(|errors| serde_json::to_string(&*errors.borrow()).unwrap_or_else(|_| "[]".to_owned()));
        let _ = Reflect::set(&window, &JsValue::from_str("__chartUiErrors"), &JsValue::from_str(&errors));
    }

    /// 차트 캔버스 다시 그리기. 렌더러 공개 API만 호출한다.
    fn render_chart(&mut self, reset_view: bool) {
        let overlays = self
            .stage3
            .as_ref()
            .map(|stage3| stage3.overlays.clone())
            .unwrap_or_default();
        let api_frame = if self.api_mode == ApiMode::Api
            && self.api_frame_symbol.as_deref() == Some(self.symbol.as_str())
            && self.api_frame_tf.as_deref() == Some(self.tf.as_str())
        {
            self.api_frame.clone()
        } else {
            None
        };
        let frame_text = match &api_frame {
            Some(frame) => serde_json::to_string(frame).unwrap_or_else(|_| "{\"candles\":[]}".to_owned()),
            None if self.api_mode == ApiMode::Api => "{\"candles\":[]}".to_owned(),
            None => match self.fixture.frame(&self.symbol, &self.tf) {
            Some(frame) => {
                // 렌더러 공개 스키마: frame_json.overlays (픽셀 계산은 렌더러가 한다).
                // 렌더러가 아직 이 배열을 읽지 않아도 알 수 없는 키는 무시된다.
                let mut frame = frame.clone();
                if !overlays.is_empty() {
                    if let Some(object) = frame.as_object_mut() {
                        object.insert("overlays".to_owned(), Value::Array(overlays.clone()));
                    }
                }
                serde_json::to_string(&frame).unwrap_or_else(|_| "{}".to_owned())
            }
                None => "{\"candles\":[]}".to_owned(),
            },
        };
        let view_text = if reset_view {
            json!({
                "markStrategy": self.strategy,
                "showMarks": self.show_marks,
                "showLines": self.show_lines,
            })
            .to_string()
        } else {
            let mut view = current_view().unwrap_or_else(|| json!({}));
            if let Some(object) = view.as_object_mut() {
                object.insert("markStrategy".to_owned(), json!(self.strategy));
                object.insert("showMarks".to_owned(), json!(self.show_marks));
                object.insert("showLines".to_owned(), json!(self.show_lines));
                object.insert("crosshair".to_owned(), Value::Null);
            }
            view.to_string()
        };
        self.last_frame_json = frame_text.clone();
        self.last_view_json = view_text.clone();
        if let Err(error) = chart_renderer::web::render(CANVAS_ID, &frame_text, &view_text) {
            push_error(format!("차트 렌더 실패: {}", js_text(&error)));
        }
    }
}

/// 렌더러 진단 API에서 현재 view 입력을 읽는다(확대·이동 상태 보존).
fn current_view() -> Option<Value> {
    let window = window()?;
    let api = Reflect::get(&window, &JsValue::from_str("__chartRenderer")).ok()?;
    if api.is_undefined() {
        return None;
    }
    let function = Reflect::get(&api, &JsValue::from_str("view_json")).ok()?;
    let function: js_sys::Function = function.dyn_into().ok()?;
    let value = function.call0(&JsValue::NULL).ok()?;
    let text = value.as_string()?;
    serde_json::from_str(&text).ok()
}

/// 진단용 export: 페이지에 들어간 현재 화면 상태.
#[wasm_bindgen]
pub fn ui_state_json() -> String {
    with_ui(|ui| serde_json::to_string(&ui.state_value()).unwrap_or_else(|_| "{}".to_owned()))
        .unwrap_or_else(|| "{}".to_owned())
}

/// 진단용 export: Rust가 만든 현재 패널 슬롯·카드(JSON). 없으면 `null`.
#[wasm_bindgen]
pub fn ui_panels_json() -> String {
    with_ui(|ui| {
        ui.panels
            .as_ref()
            .map(|panel| panel.to_json().to_string())
            .unwrap_or_else(|| "null".to_owned())
    })
    .unwrap_or_else(|| "null".to_owned())
}

/// 진단용 export: 수집된 오류 목록.
#[wasm_bindgen]
pub fn ui_errors_json() -> String {
    ERRORS.with(|errors| serde_json::to_string(&*errors.borrow()).unwrap_or_else(|_| "[]".to_owned()))
}
