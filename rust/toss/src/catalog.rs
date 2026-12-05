//! 공식 시장 목록·이름 검색·거래소 해석. 자료는 명시한 REST 클라이언트에서만 받는다.
use crate::client::lock;
use crate::{TossClient, TossError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use unicode_casefold::UnicodeCaseFold;

pub struct Catalog {
    client: Arc<TossClient>,
    cache: Mutex<(Vec<Value>, f64)>,
}
impl Catalog {
    pub fn new(client: Arc<TossClient>) -> Self {
        Self {
            client,
            cache: Mutex::new((vec![], 0.0)),
        }
    }
    pub fn catalog(&self) -> Result<Vec<Value>, TossError> {
        let mut cached = lock(&self.cache);
        if !cached.0.is_empty() && self.client.clock.monotonic() - cached.1 < 21600.0 {
            return Ok(cached.0.clone());
        }
        let mut rows = Vec::new();
        for market in ["KOSPI", "KOSDAQ", "NASDAQ", "NYSE", "AMEX"] {
            let reply = self
                .client
                .get("/api/v1/stocks/all", &[("market".into(), market.into())])?;
            for row in reply
                .as_array()
                .ok_or_else(|| TossError::new("market-response-invalid"))?
            {
                let code = row["symbol"]
                    .as_str()
                    .ok_or_else(|| TossError::new("market-response-invalid"))?;
                let name = row["name"]
                    .as_str()
                    .ok_or_else(|| TossError::new("market-response-invalid"))?;
                rows.push(json!({"symbol":crate::canonical(code,market),"code":code,"name":name,"market":market}));
            }
        }
        *cached = (rows.clone(), self.client.clock.monotonic());
        Ok(rows)
    }
    pub fn search(&self, query: &str) -> Result<Vec<Value>, TossError> {
        let query = fold(query.trim());
        if query.is_empty() {
            return Ok(vec![]);
        }
        let mut rows: Vec<_> = self
            .catalog()?
            .into_iter()
            .filter(|row| {
                fold(row["name"].as_str().unwrap_or("")).contains(&query)
                    || fold(row["symbol"].as_str().unwrap_or("")).contains(&query)
            })
            .collect();
        rows.sort_by_key(|row| {
            (
                !["name", "code", "symbol"]
                    .iter()
                    .any(|key| fold(row[*key].as_str().unwrap_or("")) == query),
                row["name"].as_str().unwrap_or("").to_owned(),
            )
        });
        rows.truncate(30);
        Ok(rows)
    }
    pub fn resolve(&self, value: &str) -> Result<String, TossError> {
        let upper = value.trim().to_uppercase();
        // 원본의 한국 숫자 분기와 같은 6자리 조건. 일반 종목 분기는 A-Z로 시작한다.
        let digits = upper
            .strip_suffix(".KS")
            .or_else(|| upper.strip_suffix(".KQ"))
            .unwrap_or(&upper);
        if digits.chars().count() == 6
            && crate::symbol::toss_symbol(&format!("{digits}.KS"))
                .ok()
                .as_deref()
                == Some(digits)
        {
            let rows = self
                .client
                .get("/api/v1/stocks", &[("symbols".into(), digits.into())])?;
            let row = rows
                .as_array()
                .and_then(|rows| rows.first())
                .ok_or_else(|| TossError::new("symbol-not-found"))?;
            return Ok(crate::canonical(
                row["symbol"]
                    .as_str()
                    .ok_or_else(|| TossError::new("market-response-invalid"))?,
                row["market"]
                    .as_str()
                    .ok_or_else(|| TossError::new("market-response-invalid"))?,
            ));
        }
        if upper.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && upper.len() <= 20
            && upper.bytes().all(|byte| {
                byte.is_ascii_uppercase() || byte.is_ascii_digit() || b".-".contains(&byte)
            })
        {
            return Ok(upper);
        }
        let folded = fold(value.trim());
        let hits: Vec<_> = self
            .search(value)?
            .into_iter()
            .filter(|row| fold(row["name"].as_str().unwrap_or("")) == folded)
            .collect();
        if hits.len() != 1 {
            return Err(TossError::new("symbol-name-not-unique"));
        }
        hits[0]["symbol"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| TossError::new("market-response-invalid"))
    }
}
fn fold(value: &str) -> String {
    value.case_fold().collect()
}
