pub mod cli;
mod deployment;
pub mod http;
pub mod json;
mod low;
use cli::Args;
use http::{quote, BaseUrl, HttpError};
use json::Value;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}
impl Output {
    fn error(s: String) -> Self {
        Self {
            stdout: String::new(),
            stderr: format!("{s}\n"),
            code: 2,
        }
    }
}
const CONTROL_UNAVAILABLE: &str =
    "Local chart unavailable. Start the integrated app and refresh its browser tab.";
const CACHE_UNAVAILABLE: &str = "Local chart unavailable. Start the integrated app.";
fn map_error(e: HttpError, kind: &str) -> String {
    match e {
    HttpError::Status(code)=>match kind {"control"=>format!("Control API returned HTTP {code}. Check tabs, arguments, and whether the updated server is running."),"monitor"=>format!("서버 감시 HTTP {code}"),"lookup"=>format!("조회 실패 HTTP {code}"),_=>format!("패턴 캐시 HTTP {code}. 기능 설정과 서버 버전을 확인하세요.")},
    HttpError::Unavailable=>match kind {"control"=>CONTROL_UNAVAILABLE,"monitor"=>"Local chart unavailable.",_=>CACHE_UNAVAILABLE}.into(),
    HttpError::InvalidJson(s)|HttpError::Security(s)=>s,
}
}
struct Client {
    url: BaseUrl,
}
impl Client {
    fn control(&self, path: &str, body: Option<Value>) -> Result<Value, String> {
        let data = body.map(|v| v.request());
        self.url
            .request(
                &format!("/api/control/{path}"),
                data.as_deref(),
                &[
                    ("Content-Type", "application/json"),
                    ("X-Chart-Control", "1"),
                ],
                Duration::from_secs(8),
            )
            .map_err(|e| map_error(e, "control"))
    }
    fn cached(&self, path: &str) -> Result<Value, String> {
        self.url
            .request(path, None, &[], Duration::from_secs(8))
            .map_err(|e| map_error(e, "cache"))
    }
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a Value, String> {
    v.get(k)
        .ok_or_else(|| format!("Invalid local response: missing {k}"))
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    field(v, k)?
        .text()
        .ok_or_else(|| format!("Invalid local response: {k} is not a string"))
}
fn value<'a>(args: &'a Args, k: &str) -> Result<&'a str, String> {
    args.value(k)
        .ok_or_else(|| format!("Missing argument: {k}"))
}

/// 실제 조회와 원본 첫 일치 규칙을 계산 엔진과 분리한다.
#[derive(Debug)]
pub struct VpInput {
    pub lookup: Value,
    pub candles: Vec<Value>,
    pub index: usize,
    pub symbol: String,
}
pub fn lookup_vp(base: &BaseUrl, code: &str, as_of: Option<&str>) -> Result<VpInput, String> {
    let j = base
        .request(
            &format!("/api/lookup?code={}", quote(code, true)),
            None,
            &[],
            Duration::from_secs(20),
        )
        .map_err(|e| map_error(e, "lookup"))?;
    if let Some(e) = j.get("error") {
        return Err(format!(
            "조회 오류: {}",
            e.python_str().chars().take(100).collect::<String>()
        ));
    }
    let candles = j
        .get("candles")
        .and_then(Value::array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| format!("차트 자료 없음: {code}"))?;
    let index = if let Some(date) = as_of {
        candles
            .iter()
            .position(|c| c.get("time").and_then(Value::text) == Some(date))
            .ok_or_else(|| format!("해당 날짜 봉 없음 (정확한 봉 날짜 사용): {date}"))?
    } else {
        candles.len() - 1
    };
    let candles = candles.to_vec();
    Ok(VpInput {
        lookup: j,
        candles,
        index,
        symbol: code.into(),
    })
}
fn to_engine_value(value: &Value) -> Result<serde_json::Value, String> {
    Ok(match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::Number(s) => {
            let n = s.parse::<f64>().map_err(|e| e.to_string())?;
            if let Some(n) = serde_json::Number::from_f64(n) {
                serde_json::Value::Number(n)
            } else {
                return Err("매물대 계산 입력에 JSON 표준 밖 비유한 수가 있습니다.".into());
            }
        }
        Value::Array(a) => {
            serde_json::Value::Array(a.iter().map(to_engine_value).collect::<Result<_, _>>()?)
        }
        Value::Object(o) => serde_json::Value::Object(
            o.iter()
                .map(|(k, v)| Ok((k.clone(), to_engine_value(v)?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}
fn run_vp(client: &Client, args: &Args) -> Result<Value, String> {
    let date = value(args, "as-of")?;
    let input = lookup_vp(
        &client.url,
        value(args, "symbol")?,
        if date == "latest" { None } else { Some(date) },
    )?;
    // 계산은 공유 Rust 라이브러리에 직접 전달하며 원본 JS를 읽지 않는다.
    let candles: Vec<serde_json::Value> = input
        .candles
        .iter()
        .map(to_engine_value)
        .collect::<Result<_, _>>()?;
    let profile = chart_volume_profile::build_at(&candles, input.index)
        .map_err(|e| format!("매물대 계산 실패: {e}"))?;
    // 원본은 JS stringify를 Python json.loads로 다시 읽는다. 정수처럼 출력된
    // 엔진 값은 정수로, 나머지는 Python float 표기로 돌아오도록 같은 경계를 둔다.
    let profile = match profile {
        Some(p) => json::parse(&p.to_js_json())?,
        None => Value::Null,
    };
    let selected = &input.candles[input.index];
    if !matches!(selected, Value::Object(_)) {
        return Err(format!("{}번째 봉이 객체가 아닙니다.", input.index));
    }
    Ok(Value::object(vec![
        (
            "symbol",
            input
                .lookup
                .get("symbol")
                .cloned()
                .unwrap_or_else(|| Value::string(input.symbol)),
        ),
        ("asOf", selected.get("time").cloned().unwrap_or(Value::Null)),
        ("index", Value::Number(input.index.to_string())),
        (
            "source",
            input.lookup.get("source").cloned().unwrap_or(Value::Null),
        ),
        ("jsOrigin", Value::string(deployment::vp_origin()?)),
        ("volumeProfile", profile),
    ]))
}
fn execute(args: &Args) -> Result<(Value, i32), String> {
    // low는 HTTP 클라이언트를 만들지 않고 같은 프로세스의 Rust 엔진을 호출한다.
    if args.action == "low" {
        return low::run(args).map(|v| (v, 0));
    }
    let client = Client {
        url: BaseUrl::parse(&args.url)?,
    };
    let result = match args.action.as_str() {
        "tabs" => client.control("tabs", None)?,
        "result" => client.control(&format!("result?id={}", value(args, "id")?), None)?,
        "patterns" => client.cached(&format!(
            "/api/patterns?symbol={}&tf={}&kind={}",
            quote(value(args, "symbol")?, true),
            value(args, "tf")?,
            value(args, "kind")?
        ))?,
        "events" => {
            if args.subaction.as_deref() == Some("list") {
                let mut path = format!("/api/events?cursor={}", value(args, "cursor")?);
                if let Some(symbol) = args.value("symbol").filter(|s| !s.is_empty()) {
                    path.push_str(&format!("&symbol={}", quote(symbol, true)));
                }
                if let Some(tf) = args.value("tf") {
                    path.push_str(&format!("&tf={tf}"));
                }
                client.cached(&path)?
            } else {
                let event =
                    client.cached(&format!("/api/events/{}", quote(value(args, "id")?, false)))?;
                client.cached(&format!(
                    "/api/snapshots/{}",
                    quote(text(&event, "basisSnapshotId")?, false)
                ))?
            }
        }
        "monitor" => {
            let action = args.subaction.as_deref().ok_or("Missing monitor action")?;
            if action == "status" {
                client.cached("/api/monitor/status")?
            } else {
                let session = client.cached("/api/analysis-session")?;
                let token = text(&session, "sessionToken")?;
                let body = Value::object(vec![("action", Value::string(action))]).request();
                client
                    .url
                    .request(
                        "/api/monitor/control",
                        Some(&body),
                        &[
                            ("Content-Type", "application/json"),
                            ("X-Chart-Session", token),
                        ],
                        Duration::from_secs(8),
                    )
                    .map_err(|e| map_error(e, "monitor"))?
            }
        }
        "vp" => run_vp(&client, args)?,
        "inspect" | "view" | "auto" => {
            let mut values = vec![];
            if args.action == "view" {
                for key in ["symbol", "tf", "period"] {
                    if let Some(v) = args.value(key) {
                        values.push((key, Value::string(v)));
                    }
                }
                if let Some(date) = args.value("as-of") {
                    values.push((
                        "asOf",
                        if date == "latest" {
                            Value::Null
                        } else {
                            Value::string(date)
                        },
                    ));
                }
            }
            if args.action == "auto" {
                values.push(("enabled", Value::Bool(value(args, "enabled")? == "on")));
            }
            let body = Value::object(vec![
                (
                    "tab",
                    args.tab.as_deref().map_or(Value::Null, Value::string),
                ),
                ("action", Value::string(&args.action)),
                ("args", Value::object(values)),
            ]);
            let mut result = client.control("command", Some(body))?;
            let id = text(&result, "id")?.to_string();
            let end = Instant::now() + Duration::from_secs(48);
            while matches!(text(&result, "status")?, "queued" | "running") && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(400));
                result = client.control(&format!("result?id={id}"), None)?;
            }
            let code = if text(&result, "status")? == "done" {
                0
            } else {
                2
            };
            return Ok((result, code));
        }
        _ => return Err("Unknown action".into()),
    };
    Ok((result, 0))
}
pub fn run(argv: &[String]) -> Output {
    match cli::parse(argv) {
        cli::Parsed::Help(s) => Output {
            stdout: s,
            stderr: String::new(),
            code: 0,
        },
        cli::Parsed::Error(s) => Output {
            stdout: String::new(),
            stderr: s,
            code: 2,
        },
        cli::Parsed::Run(args) => match execute(&args) {
            Ok((v, code)) => Output {
                stdout: format!("{}\n", v.pretty()),
                stderr: String::new(),
                code,
            },
            Err(s) => Output::error(s),
        },
    }
}
