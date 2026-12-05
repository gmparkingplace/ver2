use crate::frame::{blank, fetched_at, prepare};
use crate::reply::join;
use crate::*;
use chart_sector_catalog::{Catalog, Node, NodeKind};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub(crate) type EngineCache = Arc<Mutex<VecDeque<(String, Value)>>>;

/// 상태는 이 서비스 안에만 있으며 저장소를 만들거나 전역 설정을 찾지 않는다.
pub struct Explorer<S, E = BudgetedEngine<NativeEngine>> {
    pub source: S,
    pub engine: E,
    engine_cache: EngineCache,
    pub replies: Replies,
    shared_replies: Option<Arc<Mutex<Replies>>>,
}
impl<S: Source> Explorer<S, BudgetedEngine<NativeEngine>> {
    pub fn native(source: S) -> Self {
        Self::new(source, BudgetedEngine::new(NativeEngine))
    }
}
impl<S: Source, E: Engine> Explorer<S, E> {
    pub fn new(source: S, engine: E) -> Self {
        Self {
            source,
            engine,
            engine_cache: Arc::default(),
            replies: Replies::default(),
            shared_replies: None,
        }
    }
    pub(crate) fn shared(
        source: S,
        engine: E,
        engine_cache: EngineCache,
        replies: Arc<Mutex<Replies>>,
    ) -> Self {
        Self {
            source,
            engine,
            engine_cache,
            replies: Replies::default(),
            shared_replies: Some(replies),
        }
    }
    /// 구조화된 응답. 전송 바이트는 원본 키 순서를 보존하는 `reply`를 사용한다.
    pub fn overview_typed(
        &mut self,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<payload::OverviewPayload, Error> {
        serde_json::from_value(self.overview(catalog, provider, context)?)
            .map_err(|_| Error::new(503, "sector-explorer-unavailable"))
    }
    pub fn node_typed(
        &mut self,
        id: &str,
        page: usize,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<payload::NodePayload, Error> {
        serde_json::from_value(self.node(id, page, catalog, provider, context)?)
            .map_err(|_| Error::new(503, "sector-explorer-unavailable"))
    }
    pub fn clear(&mut self) {
        if let Ok(mut cache) = self.engine_cache.lock() {
            cache.clear();
        }
        self.replies.clear();
        if let Some(replies) = &self.shared_replies {
            if let Ok(mut replies) = replies.lock() {
                replies.clear();
            }
        }
    }
    pub fn catalog(&self, catalog: &Catalog) -> Result<Value, Error> {
        let payload = chart_sector_catalog::catalog_payload(Some(catalog))
            .map_err(|_| Error::new(503, "catalog-invalid"))?;
        serde_json::from_str(&payload.to_json()).map_err(|_| Error::new(503, "catalog-invalid"))
    }
    fn codes(&self, catalog: &Catalog, request: &Request) -> Result<Vec<String>, Error> {
        let mut codes = vec![catalog.benchmark.clone()];
        match request {
            Request::Catalog => {}
            Request::Overview => {
                for node in catalog
                    .sector_nodes()
                    .into_iter()
                    .chain(catalog.etf_nodes())
                {
                    if let Some(code) = &node.etf_symbol {
                        if !codes.contains(code) {
                            codes.push(code.clone());
                        }
                    }
                }
            }
            Request::Node { id, .. } => {
                let node = catalog
                    .node(id)
                    .ok_or_else(|| Error::new(404, "unknown-node"))?;
                if let Some(code) = &node.etf_symbol {
                    if !codes.contains(code) {
                        codes.push(code.clone());
                    }
                }
                for code in catalog.member_symbols(id) {
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
            }
        }
        Ok(codes)
    }
    fn rows(
        &mut self,
        catalog: &Catalog,
        codes: &[String],
        provider: &str,
        context: &Context,
        member_count: usize,
    ) -> Value {
        let mut rows = object(std::iter::empty::<(String, Value)>());
        match self.source.rows(codes, provider, context) {
            Err(_) => {
                for code in codes {
                    rows[code] = blank(code, context, "cache-error", "saved-frame-unreadable");
                }
            }
            Ok(saved) => {
                for item in saved {
                    if let Some(code) = item["symbol"]
                        .as_str()
                        .filter(|c| codes.iter().any(|v| v == *c))
                    {
                        rows[code] =
                            if chart_json_compat::dumps(&item, chart_json_compat::Layout::Body)
                                .is_err()
                            {
                                blank(code, context, "cache-error", "invalid-saved-frame")
                            } else {
                                item.clone()
                            };
                    }
                }
                for code in codes {
                    if rows.get(code).is_none() {
                        rows[code] = blank(code, context, "missing", "no-saved-frame");
                    }
                }
            }
        }
        let etfs: Vec<_> = catalog
            .sector_nodes()
            .into_iter()
            .chain(catalog.etf_nodes())
            .filter_map(|v| v.etf_symbol.as_deref())
            .collect();
        let limit = crate::frame::member_history_limit(member_count);
        for code in codes {
            let observation = code == &catalog.benchmark || etfs.contains(&code.as_str());
            let bars = prepare(&mut rows[code], context, observation, limit);
            // 요청 전용 내부 값. 공개 행에서는 제거한다.
            rows[code]["_engineBars"] = json!(bars);
        }
        rows
    }
    fn execute(
        &mut self,
        request: &Value,
        catalog: &Catalog,
    ) -> Result<Result<Value, EngineError>, Error> {
        let key = digest(&json!([
            catalog.revision,
            request["asOf"],
            ENGINE_VERSION,
            self.engine.identity(),
            digest(request)
        ]));
        {
            let mut cache = self
                .engine_cache
                .lock()
                .map_err(|_| Error::new(503, "sector-explorer-unavailable"))?;
            if let Some(index) = cache.iter().position(|(k, _)| k == &key) {
                if let Some((k, v)) = cache.remove(index) {
                    cache.push_back((k, v.clone()));
                    return Ok(Ok(v));
                }
            }
        }
        let result = crate::execute(&mut self.engine, request);
        if let Err(error) = &result {
            if let Some(status) = error.http_status {
                return Err(Error::new(status, &error.reason));
            }
        }
        if let Ok(value) = &result {
            let mut cache = self
                .engine_cache
                .lock()
                .map_err(|_| Error::new(503, "sector-explorer-unavailable"))?;
            // 슬롯 반환 후 다른 동일 키 실행이 성공했더라도 원본처럼 한 항목을 교체한다.
            if let Some(index) = cache.iter().position(|(k, _)| k == &key) {
                cache.remove(index);
            }
            cache.push_back((key, value.clone()));
            while cache.len() > 32 {
                cache.pop_front();
            }
        }
        Ok(result)
    }
    pub fn overview(
        &mut self,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<Value, Error> {
        self.build(&Request::Overview, catalog, provider, context)
            .map(|(v, _)| v)
    }
    pub fn node(
        &mut self,
        id: &str,
        page: usize,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<Value, Error> {
        self.build(
            &Request::Node {
                id: id.into(),
                page,
            },
            catalog,
            provider,
            context,
        )
        .map(|(v, _)| v)
    }
    fn build(
        &mut self,
        request: &Request,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<(Value, Vec<Value>), Error> {
        let codes = self.codes(catalog, request)?;
        let total = match request {
            Request::Node { id, .. } => catalog.member_count(id),
            _ => 0,
        };
        if let Request::Node { page, .. } = request {
            bounds(total, *page)?;
        }
        let mut rows = self.rows(catalog, &codes, provider, context, total);
        let result = match request {
            Request::Overview => self.overview_rows(catalog, context, &codes, &rows)?,
            Request::Node { id, page } => {
                self.node_rows(id, *page, catalog, context, &codes, &rows)?
            }
            Request::Catalog => self.catalog(catalog)?,
        };
        for code in &codes {
            remove(&mut rows[code], "_engineBars");
        }
        Ok((result, codes.iter().map(|c| rows[c].clone()).collect()))
    }
    fn overview_rows(
        &mut self,
        catalog: &Catalog,
        context: &Context,
        codes: &[String],
        rows: &Value,
    ) -> Result<Value, Error> {
        let sectors = catalog.sector_nodes();
        let industries = catalog.etf_nodes();
        let mut requests = vec![];
        if context.as_of.is_some() && has_bars(rows, &catalog.benchmark) {
            for nodes in [&sectors, &industries] {
                let mut bars = object([(
                    catalog.benchmark.clone(),
                    rows[&catalog.benchmark]["_engineBars"].clone(),
                )]);
                for node in nodes {
                    if let Some(code) = &node.etf_symbol {
                        if has_bars(rows, code) {
                            bars[code] = rows[code]["_engineBars"].clone();
                        }
                    }
                }
                if bars.as_object().is_some_and(|v| v.len() > 1) {
                    requests.push(json!({"op":"sectors","asOf":context.as_of,"benchmark":catalog.benchmark,"bars":bars}));
                }
            }
        }
        let mut statuses = vec![];
        let mut reason = None;
        let mut observations = object([] as [(&str, Value); 0]);
        let mut failures = object([] as [(&str, Value); 0]);
        for req in requests {
            match self.execute(&req, catalog)? {
                Ok(value) => {
                    statuses.push("ready".to_string());
                    if let Some(items) = value["sectors"].as_array() {
                        for item in items {
                            observations[get_text(item, "symbol")] = item.clone();
                        }
                    }
                }
                Err(error) => {
                    statuses.push(error.status.clone());
                    reason = Some(error.reason.clone());
                    if let Some(bars) = req["bars"].as_object() {
                        for code in bars.keys().filter(|c| *c != &catalog.benchmark) {
                            failures[code] = json!({"status":error.status,"reason":error.reason});
                        }
                    }
                }
            }
        }
        let status = if statuses.is_empty() {
            "not-needed"
        } else if statuses.iter().all(|s| s == "ready") {
            "ready"
        } else if statuses.iter().any(|s| s == "ready") {
            "partial"
        } else {
            &statuses[0]
        };
        let benchmark = get_text(&rows[&catalog.benchmark], "status");
        let entries = |nodes: &[&Node]| {
            Value::Array(
                nodes
                    .iter()
                    .map(|node| {
                        let code = node.etf_symbol.as_deref().unwrap_or("");
                        let row = &rows[code];
                        let value = &observations[code];
                        let error = &failures[code];
                        let engine = if error.is_object() {
                            get_text(error, "status")
                        } else {
                            status
                        };
                        let (metric, metric_reason) =
                            metric(get_text(row, "status"), value, engine, benchmark, context);
                        object([
                            ("id", json!(node.id)),
                            ("symbol", json!(code)),
                            ("name", json!(node.name)),
                            ("dataStatus", row["status"].clone()),
                            (
                                "reason",
                                first_reason(&[&row["reason"], &error["reason"], &metric_reason]),
                            ),
                            ("fetchedAt", fetched_at(&row["frame"], context)),
                            ("metricStatus", json!(metric)),
                            ("value", value.clone()),
                            ("memberCount", json!(catalog.member_count(&node.id))),
                        ])
                    })
                    .collect(),
            )
        };
        let mut payload = common("overview", catalog, context, codes, rows);
        payload["benchmark"] = json!({"symbol":catalog.benchmark,"dataStatus":benchmark});
        payload["sectors"] = entries(&sectors);
        payload["industryEtfs"] = entries(&industries);
        payload["engineStatus"] = json!(status);
        if let Some(reason) = reason {
            payload["engineReason"] = json!(reason);
        }
        Ok(payload)
    }
    fn node_rows(
        &mut self,
        id: &str,
        page: usize,
        catalog: &Catalog,
        context: &Context,
        codes: &[String],
        rows: &Value,
    ) -> Result<Value, Error> {
        let node = catalog
            .node(id)
            .ok_or_else(|| Error::new(404, "unknown-node"))?;
        let assets = catalog.assets(id);
        let groups = catalog.groups(id);
        let group_values = Value::Array(
            groups
                .iter()
                .map(|g| json!({"name":g.name,"symbols":g.symbols}))
                .collect(),
        );
        let (start, end) = bounds(assets.len(), page)?;
        let node_etf = node.etf_symbol.as_deref();
        let parent = node.parent_id.as_deref().and_then(|id| catalog.node(id));
        let bundle_sector = node_etf.or_else(|| parent.and_then(|p| p.etf_symbol.as_deref()));
        let mut req = None;
        if let Some(code) = node_etf.filter(|code| {
            context.as_of.is_some() && has_bars(rows, &catalog.benchmark) && has_bars(rows, code)
        }) {
            let mut bars = object([
                (
                    catalog.benchmark.clone(),
                    rows[&catalog.benchmark]["_engineBars"].clone(),
                ),
                (code.into(), rows[code]["_engineBars"].clone()),
            ]);
            let mut bundles = object([] as [(&str, Value); 0]);
            if !groups.is_empty() {
                bundles[code] = group_values.clone();
                for asset in &assets {
                    bars[&asset.symbol] = rows[&asset.symbol]["_engineBars"].clone();
                }
            }
            req = Some(
                json!({"op":"observe","asOf":context.as_of,"benchmark":catalog.benchmark,"sectorSymbols":[code],"bars":bars,"bundles":bundles}),
            );
        } else if let Some(code) = bundle_sector.filter(|_| {
            context.as_of.is_some()
                && !groups.is_empty()
                && assets.iter().any(|a| has_bars(rows, &a.symbol))
        }) {
            let bars = object(
                assets
                    .iter()
                    .map(|a| (a.symbol.clone(), rows[&a.symbol]["_engineBars"].clone())),
            );
            req = Some(
                json!({"op":"bundle","asOf":context.as_of,"benchmark":catalog.benchmark,"sector":code,"groups":group_values,"bars":bars}),
            );
        }
        let mut bundle_reason = None;
        if let Some(request) = &req {
            if !groups.is_empty()
                && (groups.len() > 20
                    || assets.len() > 200
                    || compact(request, false).len() + 1 > MAX_INPUT)
            {
                bundle_reason = Some("bundle-input-too-large");
                if request["op"] == "observe" {
                    let mut next = request.clone();
                    next["bundles"] = json!({});
                    if let Some(code) = node_etf {
                        next["bars"] = object([
                            (
                                catalog.benchmark.clone(),
                                request["bars"][&catalog.benchmark].clone(),
                            ),
                            (code.into(), request["bars"][code].clone()),
                        ]);
                    }
                    req = Some(next);
                } else {
                    req = None;
                }
            }
        }
        let mut engine_status = "not-needed".to_string();
        let mut engine_reason = None;
        let mut bundle = Value::Null;
        let mut observation = Value::Null;
        let mut focus = false;
        if let Some(request) = &req {
            match self.execute(request, catalog)? {
                Err(error) => {
                    engine_status = error.status;
                    engine_reason = Some(error.reason);
                }
                Ok(value) => {
                    engine_status = "ready".into();
                    if request["op"] == "observe" {
                        observation = value["sectors"].get(0).cloned().unwrap_or(Value::Null);
                        bundle = remove(&mut observation, "bundle").unwrap_or(Value::Null);
                        focus = value["focus"]
                            .as_array()
                            .is_some_and(|v| v.iter().any(|c| c.as_str() == node_etf));
                    } else {
                        bundle = value;
                    }
                }
            }
        }
        let evaluated = if bundle["summary"].is_object() {
            bundle["summary"]["evaluated"].clone()
        } else if !assets.is_empty() && (bundle_reason.is_some() || engine_reason.is_some()) {
            Value::Null
        } else {
            json!(0)
        };
        let members = json!({"relation":"editorial-sample","registered":assets.len(),"evaluated":evaluated,"breadth":bundle["summary"]["breadth"],"breadthChange":bundle["summary"]["breadthChange"],"spread":bundle["summary"]["spread"]});
        let benchmark = get_text(&rows[&catalog.benchmark], "status");
        let etf = if let Some(code) = node_etf {
            let row = &rows[code];
            let status = get_text(row, "status");
            let (metric, mut reason) =
                metric(status, &observation, &engine_status, benchmark, context);
            if metric == "unavailable" && engine_reason.is_some() && status == "ready" {
                reason = json!(engine_reason);
            }
            object([
                ("symbol", json!(code)),
                ("dataStatus", json!(status)),
                ("reason", first_reason(&[&row["reason"], &reason])),
                ("fetchedAt", fetched_at(&row["frame"], context)),
                ("metricStatus", json!(metric)),
                ("value", observation),
                (
                    "reviewFrame",
                    if status == "ready" {
                        row["frame"].clone()
                    } else {
                        Value::Null
                    },
                ),
            ])
        } else {
            json!({"symbol":null,"dataStatus":"not-applicable","reason":"no-representative-etf","fetchedAt":null,"metricStatus":"not-applicable","value":null,"reviewFrame":null})
        };
        let mut payload = common("node", catalog, context, codes, rows);
        payload["node"] = json!({"id":node.id,"parentId":node.parent_id,"kind":node.kind.as_str(),"name":node.name,"etfSymbol":node.etf_symbol});
        payload["path"] = json!(parent
            .into_iter()
            .map(|p| p.id.clone())
            .chain(std::iter::once(node.id.clone()))
            .collect::<Vec<_>>());
        payload["benchmark"] = json!({"symbol":catalog.benchmark,"dataStatus":benchmark});
        payload["engineStatus"] = json!(engine_status);
        payload["etf"] = etf;
        payload["children"] = Value::Array(if node.kind == NodeKind::Sector {
            catalog
                .children(id)
                .into_iter()
                .map(|n| summary(catalog, n))
                .collect()
        } else {
            vec![]
        });
        payload["groups"] = group_values;
        payload["assets"] = Value::Array(
            assets[start..end]
                .iter()
                .map(|a| json!({"symbol":a.symbol,"name":a.name,"kind":a.kind,"group":a.group}))
                .collect(),
        );
        payload["rows"] = Value::Array(
            assets[start..end]
                .iter()
                .map(|a| {
                    let mut row = rows[&a.symbol].clone();
                    remove(&mut row, "_engineBars");
                    row
                })
                .collect(),
        );
        payload["members"] = members;
        payload["page"] = json!({"index":page,"size":PAGE_SIZE,"total":assets.len()});
        payload["bundle"] = bundle;
        payload["focus"] = json!(focus);
        if let Some(reason) = bundle_reason {
            payload["bundleStatus"] = json!("unavailable");
            payload["bundleReason"] = json!(reason);
        }
        if let Some(reason) = engine_reason {
            payload["engineReason"] = json!(reason);
        }
        Ok(payload)
    }
    fn reply_key(
        &mut self,
        request: &Request,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Option<String> {
        if provider != "yfinance" || !context.reusable() {
            return None;
        }
        let codes = self.codes(catalog, request).ok()?;
        if codes
            .iter()
            .any(|code| chart_market_calendar::market_of(code) != chart_market_calendar::Market::Us)
        {
            return None;
        }
        let stamp = self.source.publication_stamp(&codes)?;
        let (id, page) = match request {
            Request::Node { id, page } => (json!(id), *page),
            _ => (Value::Null, 0),
        };
        Some(digest(&json!([
            catalog.revision,
            catalog.digest,
            id,
            page,
            provider,
            context.as_of,
            context.sessions,
            context.session,
            ENGINE_VERSION,
            self.engine.identity(),
            stamp
        ])))
    }
    /// 상위 HTTP 라우터용 본문 생성. 실제 소켓이나 설치 경로는 열지 않는다.
    pub fn reply(
        &mut self,
        request: &Request,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Reply {
        let result = (|| -> Result<Vec<u8>, Error> {
            if *request == Request::Catalog {
                return checked_body(self.catalog(catalog)?);
            }
            let key = self.reply_key(request, catalog, provider, context);
            let cached = match (key.as_deref(), &self.shared_replies) {
                (Some(key), Some(replies)) => {
                    let parts = replies
                        .lock()
                        .map_err(|_| Error::new(503, "sector-explorer-unavailable"))?
                        .parts(key, context);
                    parts.map(|parts| join(&parts, context.checked_at().as_bytes()))
                }
                (Some(key), None) => self.replies.get(key, context),
                (None, _) => None,
            };
            if let Some(raw) = cached {
                if raw.len() > MAX_RESPONSE {
                    return Err(Error::new(503, "response-too-large"));
                }
                return Ok(raw);
            }
            let (payload, rows) = self.build(request, catalog, provider, context)?;
            if let Some(key) = key.filter(|k| {
                reusable(&payload, &rows)
                    && self.reply_key(request, catalog, provider, context).as_ref() == Some(k)
            }) {
                if let Ok(parts) = clock_parts(&payload) {
                    let raw = join(&parts, context.checked_at().as_bytes());
                    if raw.len() > MAX_RESPONSE {
                        return Err(Error::new(503, "response-too-large"));
                    }
                    if let Some(replies) = &self.shared_replies {
                        replies
                            .lock()
                            .map_err(|_| Error::new(503, "sector-explorer-unavailable"))?
                            .put(key, context, parts);
                    } else {
                        self.replies.put(key, context, parts);
                    }
                    return Ok(raw);
                }
            }
            checked_body(payload)
        })();
        match result {
            Ok(body) => Reply {
                status: 200,
                body,
                headers: vec![("Cache-Control".into(), "no-store".into())],
            },
            Err(error) => Reply::error(&error),
        }
    }
}
fn checked_body(payload: Value) -> Result<Vec<u8>, Error> {
    let raw = body(&payload).into_bytes();
    if raw.len() > MAX_RESPONSE {
        Err(Error::new(503, "response-too-large"))
    } else {
        Ok(raw)
    }
}
fn has_bars(rows: &Value, code: &str) -> bool {
    rows[code]["_engineBars"]
        .as_array()
        .is_some_and(|v| !v.is_empty())
}
fn first_reason(values: &[&Value]) -> Value {
    values
        .iter()
        .find(|v| !v.is_null() && ***v != json!(""))
        .map(|v| (*v).clone())
        .unwrap_or(Value::Null)
}
fn bounds(total: usize, page: usize) -> Result<(usize, usize), Error> {
    if page > 10000 {
        return Err(Error::new(400, "invalid-page"));
    }
    if (total == 0 && page != 0) || (total > 0 && page > (total - 1) / PAGE_SIZE) {
        return Err(Error::new(400, "page-out-of-range"));
    }
    let start = page * PAGE_SIZE;
    Ok((start, (start + PAGE_SIZE).min(total)))
}
fn metric<'a>(
    status: &str,
    value: &Value,
    engine: &'a str,
    benchmark: &str,
    context: &Context,
) -> (&'a str, Value) {
    if !value.is_null() {
        return if value["state"] == "insufficient" {
            ("pending", json!("insufficient-window"))
        } else {
            ("ready", Value::Null)
        };
    }
    if context.as_of.is_none() {
        return ("unavailable", json!("calendar-unavailable"));
    }
    if status != "ready" {
        return (
            if [
                "missing",
                "calendar",
                "stale",
                "unconfirmed",
                "insufficient",
                "calendar-gap",
            ]
            .contains(&status)
            {
                "pending"
            } else {
                "unavailable"
            },
            Value::Null,
        );
    }
    if benchmark != "ready" {
        return ("pending", json!("benchmark-unavailable"));
    }
    if ["unavailable", "error"].contains(&engine) {
        return ("unavailable", json!(engine));
    }
    ("pending", json!("engine-not-run"))
}
fn summary(catalog: &Catalog, node: &Node) -> Value {
    json!({"id":node.id,"kind":node.kind.as_str(),"parentId":node.parent_id,"name":node.name,"etfSymbol":node.etf_symbol,"aliases":node.aliases,"memberCount":catalog.member_count(&node.id)})
}
fn common(
    mode: &str,
    catalog: &Catalog,
    context: &Context,
    codes: &[String],
    rows: &Value,
) -> Value {
    object([
        ("schema", json!(SCHEMA)),
        ("mode", json!(mode)),
        ("catalogRevision", json!(catalog.revision)),
        (
            "snapshotRevision",
            json!(snapshot_revision(catalog, context, rows, codes)),
        ),
        ("asOf", json!(context.as_of)),
        ("checkedAt", json!(context.checked_at())),
        ("source", json!("yfinance")),
    ])
}
fn reusable(payload: &Value, rows: &[Value]) -> bool {
    if payload["asOf"].is_null()
        || !["ready", "not-needed"].contains(&get_text(payload, "engineStatus"))
        || !payload["bundleReason"].is_null()
    {
        return false;
    }
    if payload["mode"] == "node"
        && payload["page"]["total"].as_u64().map(|v| v as usize)
            != payload["rows"].as_array().map(Vec::len)
    {
        return false;
    }
    !rows.is_empty()
        && rows.iter().all(|row| {
            get_text(row, "status") == "ready"
                || (get_text(row, "status") == "missing"
                    && row["reason"] == "no-saved-frame"
                    && row["frame"].is_null())
        })
}
