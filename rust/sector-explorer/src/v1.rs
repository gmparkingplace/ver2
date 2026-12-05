//! `/api/sector-screener` 전용 조회. v2의 강화된 프레임 절단/캐시는 적용하지 않는다.
pub use crate::engine_output::{parse_output, MAX_OUTPUT};
pub use crate::frame::member_history_limit;
use crate::frame::prepare_v1;
pub use crate::v1_catalog::catalog;
use crate::v1_catalog::is_sector;
use crate::*;
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub sector: Option<String>,
}
pub fn parse_query(method: &str, target: &str) -> Result<Option<Request>, Error> {
    let target = target.split('#').next().unwrap_or(target);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/api/sector-screener" {
        return Ok(None);
    }
    if method != "GET" {
        return Err(Error::new(405, "method-not-allowed"));
    }
    let sector = if query.is_empty() {
        None
    } else {
        Some(
            query
                .strip_prefix("sector=")
                .filter(|s| is_sector(s))
                .ok_or_else(|| Error::new(400, "invalid-query"))?
                .to_string(),
        )
    };
    Ok(Some(Request { sector }))
}
fn unavailable() -> Error {
    Error::new(503, "sector-screener-unavailable")
}
/// 카탈로그·저장 자료·달력은 호출자가 명시적으로 제공한다. 매번 저장 행을 새로 읽는다.
pub fn snapshot<S: Source, E: Engine>(
    source: &mut S,
    engine: &mut E,
    sector: Option<&str>,
    catalog: &[Value],
    provider: &str,
    context: &Context,
) -> Result<Value, Error> {
    if sector.is_some_and(|s| !is_sector(s)) {
        return Err(Error::new(400, "invalid-sector"));
    }
    let selected = sector.and_then(|s| catalog.iter().find(|i| i["symbol"] == s));
    let entries: Vec<_> = selected.map_or_else(|| catalog.iter().collect(), |s| vec![s]);
    let assets = selected.and_then(|s| s["assets"].as_array());
    let mut codes = vec!["IWM".to_string()];
    codes.extend(
        entries
            .iter()
            .filter_map(|i| i["symbol"].as_str().map(str::to_string)),
    );
    codes.extend(
        assets
            .into_iter()
            .flatten()
            .filter_map(|a| a["symbol"].as_str().map(str::to_string)),
    );
    let limit = member_history_limit(assets.map_or(0, Vec::len));
    // 원본 frames 예외는 전체 503이다. v2의 행별 읽기 실패 변환을 섞지 않는다.
    let saved = source
        .rows(&codes, provider, context)
        .map_err(|_| unavailable())?;
    let mut rows = object([] as [(&str, Value); 0]);
    for row in saved {
        let code = row["symbol"].as_str().ok_or_else(unavailable)?.to_string();
        rows[&code] = row;
    }
    let mut bars = object([] as [(&str, Value); 0]);
    for code in &codes {
        if rows.get(code).is_none() {
            rows[code] =
                json!({"symbol":code,"status":"missing","expectedDate":context.as_of,"frame":null});
        }
        let row = &mut rows[code];
        if (row["status"] != "ready" || context.as_of.is_none())
            && chart_json_compat::dumps(row, chart_json_compat::Layout::Body).is_err()
        {
            row["status"] = json!("cache-error");
            row["reason"] = json!("invalid-saved-frame");
            row["frame"] = Value::Null;
        }
        bars[code] = json!(prepare_v1(
            row,
            context,
            code == "IWM" || is_sector(code),
            limit
        ));
    }
    let mut result = object([
        ("schema", json!("sector-screener-v1")),
        ("engineVersion", json!(ENGINE_VERSION)),
        (
            "mode",
            json!(if selected.is_some() {
                "detail"
            } else {
                "overview"
            }),
        ),
        ("asOf", json!(context.as_of)),
        ("checkedAt", json!(context.checked_at())),
        ("source", json!("yfinance")),
        ("benchmark", json!("IWM")),
        ("benchmarkStatus", rows["IWM"]["status"].clone()),
        ("engineStatus", json!("not-needed")),
    ]);
    let mut summaries = object([] as [(&str, Value); 0]);
    for item in &entries {
        let code = get_text(item, "symbol");
        let row = &rows[code];
        summaries[code] = json!({"symbol":code,"name":item["name"],"dataStatus":row["status"],"reason":row["reason"],
            "fetchedAt":row["frame"]["fetchedAt"],"value":null,"memberCount":item["assets"].as_array().map_or(0,Vec::len)});
    }
    let has = |code: &str| bars[code].as_array().is_some_and(|v| !v.is_empty());
    let mut request = None;
    if let Some(selected) = selected {
        let code = get_text(selected, "symbol");
        let assets = selected["assets"].as_array().ok_or_else(unavailable)?;
        let groups = selected["groups"].as_array().ok_or_else(unavailable)?;
        result["sector"] = summaries[code].clone();
        result["groups"] = selected["groups"].clone();
        result["bundle"] = Value::Null;
        result["focus"] = json!(false);
        result["assets"] = selected["assets"].clone();
        result["rows"] = json!(assets
            .iter()
            .map(|a| rows[get_text(a, "symbol")].clone())
            .collect::<Vec<_>>());
        if let Some(reason) = selected.get("catalogReason") {
            result["groupStatus"] = reason.clone();
        }
        if context.as_of.is_some() && has("IWM") && has(code) {
            let mut req = json!({"op":"observe","asOf":context.as_of,"benchmark":"IWM","sectorSymbols":[code],"bars":{"IWM":bars["IWM"],code:bars[code]},"bundles":{}});
            if !groups.is_empty() {
                req["bundles"][code] = selected["groups"].clone();
                for asset in assets {
                    let s = get_text(asset, "symbol");
                    req["bars"][s] = bars[s].clone();
                }
            }
            request = Some(req);
        } else if context.as_of.is_some() && !groups.is_empty() {
            request = Some(
                json!({"op":"bundle","asOf":context.as_of,"benchmark":"IWM","sector":code,"groups":groups,
                "bars":object(assets.iter().map(|a|{let s=get_text(a,"symbol");(s,bars[s].clone())}))}),
            );
        }
    } else {
        result["sectors"] = json!(summaries
            .as_object()
            .ok_or_else(unavailable)?
            .values()
            .collect::<Vec<_>>());
        // 원본의 고정 코드 순서는 카탈로그 순서와 별개다. 임의로 정렬하지 않는다.
        let mut available = object([("IWM", bars["IWM"].clone())]);
        for code in [
            "XLK", "XLF", "XLE", "XLV", "XLI", "XLY", "XLP", "XLU", "XLB", "XLRE", "XLC",
        ] {
            if has(code) {
                available[code] = bars[code].clone();
            }
        }
        if context.as_of.is_some()
            && has("IWM")
            && available.as_object().is_some_and(|v| v.len() > 1)
        {
            request = Some(
                json!({"op":"sectors","asOf":context.as_of,"benchmark":"IWM","bars":available}),
            );
        }
    }
    if let Some(request) = request {
        // 양 경로는 같은 Engine을 호출한다. v1에는 결과 캐시가 없다.
        let output = crate::execute(engine, &request);
        match output {
            Err(error) => {
                if let Some(status) = error.http_status {
                    return Err(Error::new(status, error.reason));
                }
                result["engineStatus"] = json!(error.status);
                result["engineReason"] = json!(error.reason);
            }
            Ok(value) => {
                result["engineStatus"] = json!("ready");
                if request["op"] == "bundle" {
                    result["bundle"] = value;
                } else {
                    if let Some(observations) = value["sectors"].as_array() {
                        for observation in observations {
                            summaries[get_text(observation, "symbol")]["value"] =
                                observation.clone();
                        }
                        if let Some(selected) = selected {
                            let code = get_text(selected, "symbol");
                            result["sector"] = summaries[code].clone();
                            result["bundle"] = value["sectors"][0]["bundle"].clone();
                            result["focus"] = json!(value["focus"]
                                .as_array()
                                .is_some_and(|v| v.iter().any(|s| s == code)));
                        } else {
                            result["sectors"] = json!(summaries
                                .as_object()
                                .ok_or_else(unavailable)?
                                .values()
                                .collect::<Vec<_>>());
                        }
                    }
                }
            }
        }
    }
    Ok(result)
}
pub fn reply<S: Source, E: Engine>(
    source: &mut S,
    engine: &mut E,
    request: &Request,
    catalog: &[Value],
    provider: &str,
    context: &Context,
) -> Reply {
    match snapshot(
        source,
        engine,
        request.sector.as_deref(),
        catalog,
        provider,
        context,
    ) {
        Ok(value) => match chart_json_compat::dumps(&value, chart_json_compat::Layout::Body) {
            Ok(body) => Reply {
                status: 200,
                body: body.into_bytes(),
                headers: vec![("Cache-Control".into(), "no-store".into())],
            },
            Err(_) => Reply::error(&unavailable()),
        },
        Err(error) => Reply::error(&error),
    }
}
