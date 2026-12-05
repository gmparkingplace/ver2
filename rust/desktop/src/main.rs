//! 차트 보조기 Rust 데스크톱 셸.
//!
//! 범위: wry+tao 창, 서버 자식 프로세스 기동(또는 `--offline`으로 생략), 표준 출력
//! 주소 파싱, 페이지 로드, 창 닫기 요청 때 자식 회수, 서버 비정상 종료 시 1회 재기동,
//! `--state-dir` 단일 인스턴스·창 상태 저장/복원, `--export-dir` PNG/CSV 내보내기,
//! 최소 GTK 메뉴(파일·보기·도움말).
//! 범위 밖: 트레이(환경 제약으로 미구현, TRAY-RESEARCH.md), 설치 전환.

mod cli;
mod export;
mod log;
mod menu;
mod page;
mod server;
mod single_instance;
mod window_state;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{PageLoadEvent, WebContext, WebView, WebViewBuilder};

use cli::{Args, Parsed};
use export::ExportKind;
use menu::MenuAction;

const EXIT_OK: i32 = 0;
const EXIT_ENV: u8 = 2;
const EXIT_SERVER: i32 = 3;
const EXIT_PAGE: i32 = 4;
const EXIT_INSTANCE: u8 = 5;

/// 페이지의 JS 오류를 모아 두는 진단 스크립트. 업무 로직이 아니라 검증용 계측이다.
const ERROR_HOOK: &str = r#"(function () {
  var errors = [];
  try {
    Object.defineProperty(window, '__desktopErrors', {
      value: errors, writable: false, configurable: false
    });
  } catch (err) {
    window.__desktopErrors = errors;
  }
  window.addEventListener('error', function (event) {
    var detail = (event && event.message) ? event.message : 'error';
    if (event && event.target && (event.target.src || event.target.href)) {
      detail += ' src=' + (event.target.src || event.target.href);
    }
    errors.push(String(detail));
  }, true);
  window.addEventListener('unhandledrejection', function (event) {
    errors.push('unhandledrejection: ' + String(event.reason));
  });
  var originalError = console.error;
  console.error = function () {
    errors.push('console.error: ' + Array.prototype.map.call(arguments, String).join(' '));
    return originalError.apply(console, arguments);
  };
})();
"#;

const PROBE_SCRIPT: &str = r#"(function () {
  var canvas = (function () { var el = document.getElementById('chart'); if (el && el.getContext) return el; return el ? el.querySelector('canvas') : null; })();
  var renderer = window.__chartRenderer;
  var view = null;
  try {
    view = (renderer && renderer.view_json) ? JSON.parse(renderer.view_json()) : null;
  } catch (err) {
    view = 'error';
  }
  var ui = null, uiErrors = [], pixels = null;
  try { ui = JSON.parse(window.__chartUiState || 'null'); uiErrors = JSON.parse(window.__chartUiErrors || '[]'); } catch (_) {}
  if (canvas && canvas.width && canvas.height) {
    try {
      var ctx = canvas.getContext('2d'), colors = {}, opaque = 0, samples = 0;
      for (var y = 4; y < canvas.height; y += 7) {
        for (var x = 4; x < canvas.width; x += 7) {
          var p = ctx.getImageData(x, y, 1, 1).data;
          colors[Array.prototype.join.call(p, ',')] = true;
          if (p[3]) opaque++;
          samples++;
        }
      }
      pixels = {samples: samples, opaque: opaque, colors: Object.keys(colors).length};
    } catch (err) { pixels = {error: String(err)}; }
  }
  function text(id) { var e = document.getElementById(id); return e ? e.textContent : null; }
  var tv = null;
  if (window.LightweightCharts && document.querySelector('#chart .tv-lightweight-charts')) {
    var frame = window.__CF?.frameNow();
    var aux = window.IndicatorPanel?.current();
    tv = {version: window.LightweightCharts.version(), symbol: window.__CF?.S.symbol,
      source: frame?.source || null, candleCount: frame?.candles?.length || 0,
      selection: document.getElementById('indicatorChoice')?.value || null,
      indicator: aux?.status || null, indicatorChart: Boolean(document.querySelector('#indicatorChart .tv-lightweight-charts')),
      priceLines: window.PriceIndicators?.series().filter(function(s) { return s.options().visible; }).length || 0,
      strategyMarkers: typeof markersPlugin === 'undefined' ? 0 : (markersPlugin?.markers() || []).filter(function(m) {
        return m.shape === 'arrowUp' || m.shape === 'arrowDown';
      }).length,
      screenerVisible: document.getElementById('openScreener')?.hidden === false,
      screenerOpen: Boolean(document.getElementById('screenerDialog')?.open)};
  }
  return JSON.stringify({
    ui: ui, uiErrors: uiErrors, pixels: pixels, tradingView: tv,
    apiRequests: performance.getEntriesByType('resource').filter(function (r) { return r.name.indexOf('/api/') >= 0; }).map(function (r) { return r.name; }),
    dataMode: text('dataModeLine'), symbolTitle: text('symTitle'),
    symbolCount: document.getElementById('sym') ? document.getElementById('sym').options.length : null,
    ready: document.readyState,
    title: document.title,
    href: location.href,
    search: location.search,
    renderer: typeof window.__chartRenderer,
    canvas: canvas ? [canvas.width, canvas.height] : null,
    view: view,
    errors: window.__desktopErrors || []
  });
})()"#;

#[derive(Debug, Clone)]
enum AppEvent {
    Server(server::ServerEvent),
    PageLoad {
        finished: bool,
        url: String,
    },
    /// 제한 시간 확인용 깨우기. tao 0.38 의 GTK 루프는 WaitUntil 을 스스로
    /// 지키지 않으므로(다른 GTK 이벤트가 와야 ResumeTimeReached 가 온다)
    /// 별도 타이머 스레드가 이 이벤트를 보내 마감을 검사하게 한다.
    Wake,
    /// 두 번째 실행이 유닉스 소켓으로 보낸 포커스 요청.
    FocusRequested,
    /// GTK 메뉴 항목 활성화(가속기 포함).
    Menu(MenuAction),
    /// 페이지 로드 뒤 상태를 한 번 더 확인한다.
    Probe,
    /// 화면이 그려진 뒤 자동 내보내기를 실행한다.
    ExportNow,
}

#[derive(Debug, Clone)]
enum Phase {
    Starting,
    WaitingForServer { deadline: Instant },
    LoadingPage { url: String, deadline: Instant },
    Loaded { url: String },
}

struct AppState {
    args: Args,
    generation: u64,
    restarts_used: u32,
    phase: Phase,
    server: Option<server::ServerProcess>,
    server_url: Option<String>,
    page_url: Option<String>,
    closing: bool,
    emit: server::Emit,
    wake: EventLoopProxy<AppEvent>,
    instance: Option<single_instance::Guard>,
    export_dir: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    exported: bool,
    zoom_level: f64,
    // 창이 먼저 사라지면 웹뷰도 사라지므로 둘 다 이 상태가 소유한다.
    _window: Window,
    webview: WebView,
    _web_context: Option<WebContext>,
}

impl AppState {
    fn new(
        args: Args,
        window: Window,
        webview: WebView,
        web_context: Option<WebContext>,
        proxy: EventLoopProxy<AppEvent>,
        instance: Option<single_instance::Guard>,
        export_dir: Option<PathBuf>,
    ) -> Self {
        let wake = proxy.clone();
        let state_dir = args.state_dir.clone();
        let emit: server::Emit = Arc::new(move |event| {
            // 이벤트 루프가 이미 끝났으면 Err 다. 종료 경로이므로 조용히 무시한다.
            let _ = proxy.send_event(AppEvent::Server(event));
        });
        Self {
            args,
            generation: 0,
            restarts_used: 0,
            phase: Phase::Starting,
            server: None,
            server_url: None,
            page_url: None,
            closing: false,
            emit,
            wake,
            instance,
            export_dir,
            state_dir,
            exported: false,
            zoom_level: 1.0,
            _window: window,
            webview,
            _web_context: web_context,
        }
    }

    fn start_server(&mut self) -> Result<(), String> {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let argv = self.args.child_args();
        let program = self
            .args
            .server
            .clone()
            .ok_or_else(|| "온라인 모드인데 --server 가 없습니다".to_owned())?;
        let config = server::ServerConfig {
            program: program.clone(),
            args: argv,
        };
        match server::spawn(&config, generation, self.emit.clone()) {
            Ok(process) => {
                log::info(format!(
                    "서버 기동 pid={} generation={generation} program={} args={:?}",
                    process.pid(),
                    program.display(),
                    config.args
                ));
                self.server = Some(process);
                self.phase = Phase::WaitingForServer {
                    deadline: Instant::now() + self.args.server_timeout,
                };
                self.schedule_wake(self.args.server_timeout);
                Ok(())
            }
            Err(err) => Err(format!("서버 실행 파일을 시작하지 못했습니다: {err}")),
        }
    }

    /// `--offline`: 서버 자식 없이 페이지를 바로 로드한다.
    fn start_offline_page(&mut self) -> Result<(), String> {
        log::info("오프라인 모드: 서버 자식 없이 페이지 로드");
        self.server_url = None;
        let message = self.load_page(None)?;
        log::info(message);
        self.phase = Phase::LoadingPage {
            url: self.page_url.clone().unwrap_or_default(),
            deadline: Instant::now() + self.args.page_timeout,
        };
        self.schedule_wake(self.args.page_timeout);
        Ok(())
    }

    /// 마감 시각에 이벤트 루프를 깨우는 타이머 스레드를 띄운다.
    fn schedule_wake(&self, delay: std::time::Duration) {
        let proxy = self.wake.clone();
        let _ = std::thread::Builder::new()
            .name("deadline-wake".to_owned())
            .spawn(move || {
                std::thread::sleep(delay);
                let _ = proxy.send_event(AppEvent::Wake);
            });
    }

    fn load_page(&mut self, server_url: Option<&str>) -> Result<String, String> {
        if self.args.app {
            let target = server_url.ok_or("앱 모드에는 서버 주소가 필요합니다")?;
            // 경로·질의를 덧붙이지 않는다. HTTP의 빈 경로는 루트(/)로 요청된다.
            self.webview
                .load_url(target)
                .map_err(|err| format!("앱 페이지를 열지 못했습니다: {err}"))?;
            self.page_url = Some(target.to_owned());
            return Ok(format!("앱 서버 루트 페이지 요청 url={target}"));
        }
        if self.args.offline {
            return match &self.args.page {
                Some(path) => {
                    let target = match self.args.page_scheme {
                        cli::PageScheme::File => {
                            page::local_file_url(path, &self.args.page_params)?
                        }
                        cli::PageScheme::Chart => {
                            page::offline_chart_url(path, &self.args.page_params)?
                        }
                    };
                    self.webview
                        .load_url(&target)
                        .map_err(|err| format!("페이지를 열지 못했습니다: {err}"))?;
                    self.page_url = Some(target.clone());
                    Ok(format!("오프라인 파일 페이지 요청 url={target}"))
                }
                None => {
                    let html = page::builtin_html(None);
                    self.webview
                        .load_html(&html)
                        .map_err(|err| format!("내장 페이지를 열지 못했습니다: {err}"))?;
                    self.page_url = None;
                    Ok("내장 페이지 요청(오프라인)".to_owned())
                }
            };
        }
        match &self.args.page {
            Some(path) => {
                let server_url = server_url
                    .ok_or_else(|| "서버 주소 없이 파일 페이지를 열 수 없습니다".to_owned())?;
                let target = match self.args.page_scheme {
                    cli::PageScheme::Chart => {
                        page::page_url(path, server_url, &self.args.page_params)?
                    }
                    cli::PageScheme::File => {
                        let mut params = vec![("server".into(), server_url.into())];
                        params.extend(self.args.page_params.iter().cloned());
                        page::local_file_url(path, &params)?
                    }
                };
                self.webview
                    .load_url(&target)
                    .map_err(|err| format!("페이지를 열지 못했습니다: {err}"))?;
                self.page_url = Some(target.clone());
                Ok(format!("파일 페이지 요청 url={target}"))
            }
            None => {
                let html = page::builtin_html(server_url);
                self.webview
                    .load_html(&html)
                    .map_err(|err| format!("내장 페이지를 열지 못했습니다: {err}"))?;
                self.page_url = None;
                Ok(format!(
                    "내장 페이지 요청 server_url={}",
                    server_url.unwrap_or("없음")
                ))
            }
        }
    }

    fn on_server_event(&mut self, event: server::ServerEvent) -> Option<i32> {
        match event {
            server::ServerEvent::Ready { generation, url } => {
                if generation != self.generation || self.closing || self.args.offline {
                    return None;
                }
                let pid = self.server.as_ref().map_or(0, server::ServerProcess::pid);
                log::info(format!("서버 준비됨 url={url} pid={pid}"));
                self.server_url = Some(url.clone());
                match self.load_page(Some(&url)) {
                    Ok(message) => {
                        log::info(message);
                        self.phase = Phase::LoadingPage {
                            url: url.clone(),
                            deadline: Instant::now() + self.args.page_timeout,
                        };
                        self.schedule_wake(self.args.page_timeout);
                        None
                    }
                    Err(message) => {
                        log::error(message);
                        Some(EXIT_PAGE)
                    }
                }
            }
            server::ServerEvent::StartFailed {
                generation,
                message,
            } => {
                if generation != self.generation || self.closing {
                    return None;
                }
                self.discard_server();
                self.handle_server_failure(message)
            }
            server::ServerEvent::Exited {
                generation,
                code,
                stderr_tail,
            } => {
                if generation != self.generation || self.closing {
                    return None;
                }
                self.discard_server();
                let detail = match code {
                    Some(code) => format!("서버 자식 종료 code={code}"),
                    None => "서버 자식 종료(신호)".to_owned(),
                };
                let detail = if stderr_tail.is_empty() {
                    detail
                } else {
                    format!("{detail} 표준오류={stderr_tail:?}")
                };
                self.handle_server_failure(detail)
            }
        }
    }

    fn discard_server(&mut self) {
        if let Some(mut process) = self.server.take() {
            let pid = process.pid();
            match process.stop() {
                Some(status) => {
                    log::info(format!(
                        "서버 자식 회수 pid={pid} status={} code={:?}",
                        status,
                        status.code()
                    ));
                }
                None => log::info(format!("서버 자식 회수 pid={pid} (이미 종료됨)")),
            }
        }
    }

    fn handle_server_failure(&mut self, reason: String) -> Option<i32> {
        log::error(format!("서버 실패: {reason}"));
        if self.restarts_used >= 1 {
            log::error("서버 기동 실패: 1회 재기동 뒤에도 서버가 준비되지 않았습니다.");
            return Some(EXIT_SERVER);
        }
        self.restarts_used = 1;
        log::info("서버 재기동 시도 1/1");
        match self.start_server() {
            Ok(()) => None,
            Err(message) => {
                log::error(message);
                log::error("서버 기동 실패: 1회 재기동도 시작하지 못했습니다.");
                Some(EXIT_SERVER)
            }
        }
    }

    fn on_page_load(&mut self, finished: bool, url: &str) -> Option<i32> {
        if !finished {
            log::info(format!("페이지 로드 시작 url={url}"));
            return None;
        }
        match &self.phase {
            Phase::LoadingPage { url: requested, .. } => {
                log::info(format!("페이지 로드 완료 url={url} 요청={requested}"));
                self.phase = Phase::Loaded {
                    url: url.to_owned(),
                };
                self.probe_page("즉시");
                self.schedule_after_load();
            }
            _ => {
                log::info(format!("초기 페이지 로드 완료(무시) url={url}"));
            }
        }
        None
    }

    fn probe_page(&self, label: &str) {
        let label = label.to_owned();
        match self
            .webview
            .evaluate_script_with_callback(PROBE_SCRIPT, move |result| {
                log::info(format!("페이지 점검({label}) {result}"));
            }) {
            Ok(()) => {}
            Err(err) => log::error(format!("페이지 점검 스크립트를 실행하지 못했습니다: {err}")),
        }
    }

    /// 로드 완료 뒤 지연 점검·자동 내보내기를 예약한다.
    fn schedule_after_load(&self) {
        let probe_proxy = self.wake.clone();
        let _ = std::thread::Builder::new()
            .name("probe-delay".to_owned())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(900));
                let _ = probe_proxy.send_event(AppEvent::Probe);
            });
        if !self.args.export_on_ready.is_empty() {
            let export_proxy = self.wake.clone();
            let _ = std::thread::Builder::new()
                .name("export-delay".to_owned())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1_200));
                    let _ = export_proxy.send_event(AppEvent::ExportNow);
                });
        }
    }

    fn export_png_now(&self) {
        let Some(dir) = self.export_dir.clone() else {
            log::error("내보내기 PNG 실패: --export-dir 가 없습니다");
            return;
        };
        let tag = export::new_tag();
        log::info(format!("내보내기 PNG 요청 dir={}", dir.display()));
        #[cfg(target_os = "linux")]
        {
            use wry::WebViewExtUnix;
            export::start_png(&self.webview.webview(), &dir, &tag);
        }
        #[cfg(not(target_os = "linux"))]
        log::error("내보내기 PNG 는 Linux WebKitGTK 만 지원합니다");
    }

    fn export_csv_now(&self) {
        let Some(dir) = self.export_dir.clone() else {
            log::error("내보내기 CSV 실패: --export-dir 가 없습니다");
            return;
        };
        if self.args.offline {
            log::error("내보내기 CSV 실패: 오프라인 모드에는 서버 자료가 없습니다");
            return;
        }
        let Some(server_url) = self.server_url.clone() else {
            log::error("내보내기 CSV 실패: 서버 주소를 아직 모릅니다");
            return;
        };
        let tag = export::new_tag();
        match export::write_csv(&server_url, &self.args.csv_endpoint, &dir, &tag) {
            Ok((path, bytes, rows)) => log::info(format!(
                "내보내기 CSV 완료 path={} bytes={bytes} rows={rows} endpoint={}",
                path.display(),
                self.args.csv_endpoint
            )),
            Err(message) => log::error(format!("내보내기 CSV 실패: {message}")),
        }
    }

    fn maybe_export(&mut self) {
        if self.exported || self.args.export_on_ready.is_empty() {
            return;
        }
        self.exported = true;
        let plan: Vec<&str> = self
            .args
            .export_on_ready
            .iter()
            .map(|kind| kind.name())
            .collect();
        log::info(format!("내보내기 시작 plan={plan:?}"));
        for kind in self.args.export_on_ready.clone() {
            match kind {
                ExportKind::Png => self.export_png_now(),
                ExportKind::Csv => self.export_csv_now(),
            }
        }
    }

    fn set_zoom(&mut self, level: f64) {
        let level = level.clamp(0.3, 3.0);
        self.zoom_level = level;
        #[cfg(target_os = "linux")]
        {
            use webkit2gtk::WebViewExt as _;
            use wry::WebViewExtUnix;
            self.webview.webview().set_zoom_level(level);
        }
        log::info(format!("화면 배율 변경 zoom_level={level:.2}"));
    }

    fn reload_page(&mut self) -> Option<i32> {
        log::info("페이지 다시 불러오기");
        match self.load_page(self.server_url.clone().as_deref()) {
            Ok(message) => {
                log::info(message);
                self.phase = Phase::LoadingPage {
                    url: self.page_url.clone().unwrap_or_default(),
                    deadline: Instant::now() + self.args.page_timeout,
                };
                self.schedule_wake(self.args.page_timeout);
                None
            }
            Err(message) => {
                log::error(message);
                Some(EXIT_PAGE)
            }
        }
    }

    fn on_menu(&mut self, action: MenuAction) -> Option<i32> {
        match action {
            MenuAction::ExportPng => {
                log::info("메뉴: PNG 내보내기");
                self.export_png_now();
                None
            }
            MenuAction::ExportCsv => {
                log::info("메뉴: CSV 내보내기");
                self.export_csv_now();
                None
            }
            MenuAction::Quit => {
                log::info("메뉴: 종료");
                self.closing = true;
                Some(EXIT_OK)
            }
            MenuAction::Reload => {
                log::info("메뉴: 새로고침");
                self.reload_page()
            }
            MenuAction::ZoomIn => {
                log::info("메뉴: 확대");
                self.set_zoom(self.zoom_level + 0.1);
                None
            }
            MenuAction::ZoomOut => {
                log::info("메뉴: 축소");
                self.set_zoom(self.zoom_level - 0.1);
                None
            }
            MenuAction::About => {
                log::info(format!(
                    "메뉴: 정보 version={} offline={} server={:?} page={:?} zoom={:.2}",
                    env!("CARGO_PKG_VERSION"),
                    self.args.offline,
                    self.server_url,
                    self.page_url,
                    self.zoom_level
                ));
                self.probe_page("정보");
                None
            }
        }
    }

    fn check_deadlines(&mut self) -> Option<i32> {
        let now = Instant::now();
        enum Hit {
            Server,
            Page(String),
        }
        let hit = match &self.phase {
            Phase::WaitingForServer { deadline } if now >= *deadline => Some(Hit::Server),
            Phase::LoadingPage { url, deadline } if now >= *deadline => {
                Some(Hit::Page(url.clone()))
            }
            _ => None,
        };
        match hit {
            Some(Hit::Server) => {
                log::error(format!(
                    "서버 주소 대기 시간 초과: {}ms",
                    self.args.server_timeout.as_millis()
                ));
                self.discard_server();
                self.handle_server_failure(
                    "서버가 제한 시간 안에 주소를 출력하지 않았습니다".to_owned(),
                )
            }
            Some(Hit::Page(url)) => {
                log::error(format!(
                    "페이지 로드 완료 신호 시간 초과: {}ms url={url}",
                    self.args.page_timeout.as_millis()
                ));
                Some(EXIT_PAGE)
            }
            None => None,
        }
    }

    fn tick(&mut self, event: Event<'_, AppEvent>) -> Option<i32> {
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                log::info("창 닫기 요청 수신");
                self.closing = true;
                Some(EXIT_OK)
            }
            Event::UserEvent(AppEvent::Server(event)) => self.on_server_event(event),
            Event::UserEvent(AppEvent::PageLoad { finished, url }) => {
                self.on_page_load(finished, &url)
            }
            Event::UserEvent(AppEvent::Wake) => self.check_deadlines(),
            Event::UserEvent(AppEvent::Probe) => {
                self.probe_page("지연");
                None
            }
            Event::UserEvent(AppEvent::ExportNow) => {
                self.maybe_export();
                None
            }
            Event::UserEvent(AppEvent::FocusRequested) => {
                log::info("두 번째 실행 요청 수신: 창을 앞으로 가져옵니다");
                self._window.set_visible(true);
                self._window.set_focus();
                log::info("창 포커스/전면화 요청 완료");
                None
            }
            Event::UserEvent(AppEvent::Menu(action)) => self.on_menu(action),
            Event::NewEvents(_) => self.check_deadlines(),
            _ => None,
        }
    }

    fn desired_control_flow(&self, control_flow: &mut ControlFlow) {
        let deadline = match &self.phase {
            Phase::WaitingForServer { deadline } => Some(*deadline),
            Phase::LoadingPage { deadline, .. } => Some(*deadline),
            _ => None,
        };
        *control_flow = match deadline {
            Some(deadline) => ControlFlow::WaitUntil(deadline),
            None => ControlFlow::Wait,
        };
    }

    fn save_window_state(&self) {
        let Some(dir) = self.state_dir.clone() else {
            log::info("창 상태 저장 생략: --state-dir 없음");
            return;
        };
        let size = self._window.inner_size();
        let position = self._window.outer_position().ok();
        // 화면보다 큰 값이 저장되면 다음 실행이 빈 화면처럼 보이므로 저장할 때도 제한한다.
        let monitor_size = self
            ._window
            .current_monitor()
            .or_else(|| self._window.primary_monitor())
            .map(|monitor| monitor.size());
        let (mut width, mut height) = (size.width, size.height);
        if let Some(bounds) = monitor_size {
            width = width.clamp(
                window_state::MIN_WIDTH.min(bounds.width),
                bounds.width.max(1),
            );
            height = height.clamp(
                window_state::MIN_HEIGHT.min(bounds.height),
                bounds.height.max(1),
            );
        }
        let state = window_state::WindowState {
            width,
            height,
            x: position.map(|position| position.x),
            y: position.map(|position| position.y),
        };
        match window_state::save(&dir, &state) {
            Ok(()) => log::info(format!(
                "창 상태 저장 path={} size={}x{} pos={:?}",
                window_state::path(&dir).display(),
                state.width,
                state.height,
                position.map(|position| (position.x, position.y))
            )),
            Err(message) => log::error(message),
        }
    }

    fn cleanup(&mut self, code: i32) {
        self.closing = true;
        if let Phase::Loaded { url } = &self.phase {
            log::info(format!("마지막 로드 페이지 url={url}"));
        }
        self.save_window_state();
        if let Some(mut instance) = self.instance.take() {
            instance.cleanup();
        }
        self.discard_server();
        log::info(format!("종료 코드 {code}"));
    }
}

fn create_webview(
    window: &Window,
    proxy: EventLoopProxy<AppEvent>,
    page: Option<&std::path::Path>,
    state_dir: Option<&std::path::Path>,
) -> Result<(WebView, Option<WebContext>), String> {
    let mut web_context = if let Some(dir) = state_dir {
        let web_dir = dir.join("webdata");
        let _ = std::fs::create_dir_all(&web_dir);
        log::info(format!("웹 저장소 영속 경로: {}", web_dir.display()));
        Some(WebContext::new(Some(web_dir)))
    } else {
        None
    };
    let builder = match web_context.as_mut() {
        Some(ctx) => WebViewBuilder::new_with_web_context(ctx),
        None => WebViewBuilder::new(),
    };
    let builder = builder
        .with_initialization_script(ERROR_HOOK)
        .with_on_page_load_handler(move |event, url| {
            let finished = matches!(event, PageLoadEvent::Finished);
            // 이벤트 루프가 이미 끝났으면 Err 다.
            let _ = proxy.send_event(AppEvent::PageLoad { finished, url });
        });
    // 로컬 페이지는 file:// 대신 전용 스킴으로 제공한다. file:// 에서는 렌더러의
    // ES 모듈·wasm fetch가 CORS로 막힌다(검증 기록 참조). `--offline`은 단일 파일
    // offline.html 을 file://로 직접 열므로 이 등록을 쓰지 않는다.
    let builder = match page {
        Some(page_path) => {
            let (root, _name) = page::page_root(page_path)?;
            log::info(format!(
                "페이지 제공 스킴: {PAGE_SCHEME}://localhost/ root={}",
                root.display(),
                PAGE_SCHEME = page::PAGE_SCHEME
            ));
            builder.with_custom_protocol(page::PAGE_SCHEME.to_owned(), move |_id, request| {
                let path = request.uri().path().to_owned();
                page::protocol_response(page::serve_request(&root, &path))
            })
        }
        _ => builder,
    };
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .ok_or_else(|| "창의 기본 GTK 컨테이너를 얻지 못했습니다.".to_owned())?;
        let webview = builder
            .build_gtk(vbox)
            .map_err(|err| format!("웹뷰를 만들지 못했습니다: {err}"))?;
        configure_webkit(&webview);
        Ok((webview, web_context))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let webview = builder
            .build(window)
            .map_err(|err| format!("웹뷰를 만들지 못했습니다: {err}"))?;
        Ok((webview, web_context))
    }
}

/// 로컬 파일 페이지가 같은 폴더의 ES 모듈·wasm 을 읽을 수 있게 WebKit 설정을 조정한다.
/// 범용 파일 접근(allow_universal_access_from_file_urls)은 켜지 않는다.
#[cfg(target_os = "linux")]
fn configure_webkit(webview: &WebView) {
    use webkit2gtk::{SettingsExt, WebViewExt as _};
    use wry::WebViewExtUnix;
    let inner = webview.webview();
    match inner.settings() {
        Some(settings) => {
            if std::env::var_os("CHART_ASSISTANT_DESKTOP_DEBUG_CONSOLE").is_some() {
                settings.set_enable_write_console_messages_to_stdout(true);
                log::info("WebKit 설정: 콘솔 메시지 stdout 출력(디버그 환경 변수)");
            }
        }
        None => log::error("WebKit 설정 객체를 얻지 못했습니다"),
    }
}

fn run(args: Args) -> Result<(), (u8, String)> {
    log::start();
    log::info(format!(
        "시작 offline={} server={:?} page={:?} title={:?} size={}x{} server_timeout_ms={} page_timeout_ms={} state_dir={:?} export_dir={:?} export_on_ready={:?}",
        args.offline,
        args.server.as_ref().map(|path| path.display().to_string()),
        args.page.as_ref().map(|path| path.display().to_string()),
        args.title,
        args.width,
        args.height,
        args.server_timeout.as_millis(),
        args.page_timeout.as_millis(),
        args.state_dir.as_ref().map(|path| path.display().to_string()),
        args.export_dir.as_ref().map(|path| path.display().to_string()),
        args.export_on_ready.iter().map(|kind| kind.name()).collect::<Vec<_>>()
    ));

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let instance = match &args.state_dir {
        Some(state_dir) => {
            let focus_proxy = proxy.clone();
            match single_instance::acquire(state_dir, move || {
                let _ = focus_proxy.send_event(AppEvent::FocusRequested);
            }) {
                Ok(single_instance::Acquire::Primary(guard)) => Some(guard),
                Ok(single_instance::Acquire::Secondary) => {
                    log::info("두 번째 실행: 기존 인스턴스에 포커스를 요청하고 종료 코드 0");
                    return Ok(());
                }
                Err(message) => return Err((EXIT_INSTANCE, message)),
            }
        }
        None => {
            log::info("단일 인스턴스 비활성: --state-dir 없음(사용자 홈을 쓰지 않음)");
            None
        }
    };

    let export_dir = match &args.export_dir {
        Some(dir) => {
            std::fs::create_dir_all(dir).map_err(|err| {
                (
                    EXIT_ENV,
                    format!(
                        "--export-dir 폴더를 만들지 못했습니다: {}: {err}",
                        dir.display()
                    ),
                )
            })?;
            log::info(format!("내보내기 폴더 확인 dir={}", dir.display()));
            Some(dir.clone())
        }
        None => None,
    };

    let saved_state = args
        .state_dir
        .as_ref()
        .and_then(|dir| window_state::load(dir));
    let mut width = if args.width_given {
        args.width
    } else {
        saved_state.as_ref().map_or(args.width, |state| state.width)
    };
    let mut height = if args.height_given {
        args.height
    } else {
        saved_state
            .as_ref()
            .map_or(args.height, |state| state.height)
    };
    // 저장된 크기가 화면보다 크면 내용이 화면 밖으로 나가 빈 화면처럼 보인다.
    let monitor = event_loop
        .primary_monitor()
        .or_else(|| event_loop.available_monitors().next());
    let monitor_size = monitor.as_ref().map(|monitor| monitor.size());
    if let Some(size) = monitor_size {
        width = width.clamp(window_state::MIN_WIDTH.min(size.width), size.width.max(1));
        height = height.clamp(
            window_state::MIN_HEIGHT.min(size.height),
            size.height.max(1),
        );
    }
    let position = saved_state
        .as_ref()
        .and_then(|state| match (state.x, state.y) {
            (Some(x), Some(y)) => {
                let in_bounds = monitor_size.is_none_or(|size| {
                    x >= 0 && y >= 0 && (x as u32) < size.width && (y as u32) < size.height
                });
                in_bounds.then_some(PhysicalPosition::new(x, y))
            }
            _ => None,
        });
    if saved_state.is_some() {
        log::info(format!(
            "창 상태 복원 시도 size={}x{} position={:?}",
            width, height, position
        ));
    }

    let mut builder = WindowBuilder::new()
        .with_title(args.title.clone())
        .with_inner_size(PhysicalSize::new(width, height));
    if let Some(position) = position {
        builder = builder.with_position(position);
    }
    let window = builder
        .build(&event_loop)
        .map_err(|err| (EXIT_ENV, format!("창을 만들지 못했습니다: {err}")))?;
    menu::install(&window, proxy.clone()).map_err(|message| (EXIT_ENV, message))?;
    let scheme_page = if args.page_scheme == cli::PageScheme::Chart {
        args.page.as_deref()
    } else {
        None
    };
    let (webview, web_context) = create_webview(&window, proxy.clone(), scheme_page, args.state_dir.as_deref())
        .map_err(|message| (EXIT_ENV, message))?;
    let mut app = AppState::new(args, window, webview, web_context, proxy, instance, export_dir);
    if app.args.offline {
        app.start_offline_page()
            .map_err(|message| (EXIT_PAGE as u8, message))?;
    } else {
        app.start_server()
            .map_err(|message| (EXIT_SERVER as u8, message))?;
    }

    event_loop.run(move |event, _, control_flow| match app.tick(event) {
        Some(code) => {
            app.cleanup(code);
            *control_flow = ControlFlow::ExitWithCode(code);
        }
        None => app.desired_control_flow(control_flow),
    });
}

/// 일부 GPU/드라이버에서 WebKitGTK 의 DMABUF 경로가 빈 화면을 만든다.
/// 사용자가 직접 지정하지 않았다면 소프트웨어 합성으로 내려 빈 화면을 피한다.
fn apply_webkit_compat_env() {
    for (key, value) in [("WEBKIT_DISABLE_DMABUF_RENDERER", "1")] {
        if std::env::var_os(key).is_none() {
            std::env::set_var(key, value);
        }
    }
}

fn main() -> ExitCode {
    apply_webkit_compat_env();
    log::start();
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    let parsed = match cli::parse(raw) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(EXIT_ENV);
        }
    };
    match parsed {
        Parsed::Help => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Parsed::Version => {
            println!("chart-assistant-desktop {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Parsed::Run(args) => match run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err((code, message)) => {
                log::error(message);
                ExitCode::from(code)
            }
        },
    }
}
