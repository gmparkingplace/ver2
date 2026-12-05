use crate::{SectorWatch, WatchError};
use chart_offline_server::{Request, ServiceReply, ServiceRoutes};
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use std::sync::Arc;

/// 기존 `ServiceRoutes` 조합에서 이 처리기의 `response`를 먼저 위임한다.
/// 탐색 기능을 꺼도 감시 설정·상태 경로는 남으며, 감시 내부 게이트만 막는다.
pub struct WatchRoutes {
    pub watch: Option<Arc<SectorWatch>>,
}
struct Setting(bool);
impl<'de> Deserialize<'de> for Setting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SettingVisitor;
        impl<'de> Visitor<'de> for SettingVisitor {
            type Value = Setting;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("enabled 불리언 객체")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Setting, M::Error> {
                let mut value = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key != "enabled" || value.is_some() {
                        return Err(de::Error::custom("enabled-boolean-required"));
                    }
                    value = Some(map.next_value::<bool>()?);
                }
                value
                    .map(Setting)
                    .ok_or_else(|| de::Error::custom("enabled-boolean-required"))
            }
        }
        deserializer.deserialize_map(SettingVisitor)
    }
}
fn values<'a>(request: &'a Request, key: &str) -> Vec<&'a str> {
    request
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
        .collect()
}
impl WatchRoutes {
    pub fn handle_request(
        &self,
        request: &Request,
        path: &str,
        query: &str,
    ) -> Option<(u16, Value)> {
        if !matches!(
            path,
            "/api/sector-watch/status" | "/api/sector-watch/settings"
        ) {
            return None;
        }
        let error = |code, reason: &str| (code, json!({"error":reason,"kind":reason}));
        if !query.is_empty() {
            return Some(error(400, "invalid-query"));
        }
        let status = path.ends_with("/status");
        if request.method != if status { "GET" } else { "POST" } {
            return Some(error(405, "method-not-allowed"));
        }
        let Some(watch) = &self.watch else {
            return Some(error(503, "watch-runtime-unavailable"));
        };
        if status {
            return Some((200, watch.status()));
        }
        let origins = values(request, "Origin");
        let origin = format!("http://{}", request.header("Host").unwrap_or("None"));
        if !origins.is_empty() && origins != [origin.as_str()] {
            return Some(error(403, "same-origin-required"));
        }
        if values(request, "X-Chart-Sector-Watch") != ["1"] {
            return Some(error(403, "explicit-setting-required"));
        }
        if request
            .header("Content-Type")
            .unwrap_or("text/plain")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase()
            != "application/json"
        {
            return Some(error(415, "json-required"));
        }
        let lengths = values(request, "Content-Length");
        if request
            .header("Transfer-Encoding")
            .is_some_and(|v| !v.is_empty())
            || lengths.len() != 1
            || lengths[0].is_empty()
            || !lengths[0].bytes().all(|b| b.is_ascii_digit())
        {
            return Some(error(400, "invalid-body-length"));
        }
        let length = lengths[0].parse::<usize>().unwrap_or(usize::MAX);
        if length == 0 || length > 64 {
            return Some(error(413, "body-too-large"));
        }
        let body = &request.body[..length.min(request.body.len())];
        if serde_json::from_slice::<crate::json::Unique>(body).is_err() {
            return Some(error(400, "invalid-json"));
        }
        // 중복 키는 원본 `_unique_object`에서 ValueError가 되어 invalid-json이다.
        let setting = match serde_json::from_slice::<Setting>(body) {
            Ok(v) => v,
            Err(_) => return Some(error(400, "enabled-boolean-required")),
        };
        Some(match watch.configure(&json!(setting.0), true) {
            Ok(v) => (200, v),
            Err(WatchError { name, message }) => error(
                if name == "RuntimeError" {
                    409
                } else if name == "OSError" || message == "watch-state-unreadable" {
                    503
                } else {
                    400
                },
                if name == "RuntimeError" {
                    "watch-owned-or-stopping"
                } else if name == "OSError" || message == "watch-state-unreadable" {
                    "watch-state-unavailable"
                } else {
                    "invalid-json"
                },
            ),
        })
    }
}
impl ServiceRoutes for WatchRoutes {
    fn body_limit(&self, _request: &Request, path: &str, _port: u16) -> usize {
        if path == "/api/sector-watch/settings" {
            64
        } else {
            0
        }
    }
    fn response(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        _port: u16,
    ) -> Option<ServiceReply> {
        self.handle_request(request, path, query)
            .map(|(s, v)| ServiceReply::Dashboard(s, v))
    }
}
