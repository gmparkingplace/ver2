//! 원본 `handle`: `/api/pattern-jobs` GET 하나만 받는 로컬 경계.
//! 같은 출처 검사와 응답 헤더는 `chart-analysis-jobs`의 기존 경계를 재사용한다.

use crate::jobs::AsyncPatterns;
use chart_analysis_jobs::{local, AnalysisReply};
use chart_offline_server::{parsed_path, Request, ServiceReply, ServiceRoutes};
use serde_json::{json, Value};
use std::sync::Arc;

pub struct PatternJobsApi {
    jobs: Arc<AsyncPatterns>,
}

impl PatternJobsApi {
    pub fn new(jobs: Arc<AsyncPatterns>) -> Self {
        Self { jobs }
    }

    pub fn jobs(&self) -> &Arc<AsyncPatterns> {
        &self.jobs
    }

    /// 경로가 이 API의 것이 아니면 `None`. 원본은 `False`를 돌려준다.
    pub fn route(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<AnalysisReply> {
        let path = parsed_path(path);
        if path != "/api/pattern-jobs" {
            return None;
        }
        if !local(request, port) {
            return Some(reply(403, json!({"kind": "same-origin-required"})));
        }
        if request.method != "GET" {
            return Some(reply(405, json!({"kind": "method-not-allowed"})));
        }
        let values = query_values(query, "id");
        if values.len() != 1 {
            return Some(reply(400, json!({"kind": "invalid-pattern-job-id"})));
        }
        match self.jobs.get(&values[0]) {
            Err(crate::Error::InvalidJobId) => {
                Some(reply(400, json!({"kind": "invalid-pattern-job-id"})))
            }
            Err(_) => Some(reply(500, json!({"kind": "pattern-job-unavailable"}))),
            Ok(None) => Some(reply(404, json!({"kind": "pattern-job-not-found"}))),
            Ok(Some(value)) => Some(reply(200, value)),
        }
    }
}

impl ServiceRoutes for PatternJobsApi {
    fn handle(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<(u16, Value)> {
        self.route(request, path, query, port)
            .map(|reply| (reply.status, reply.payload))
    }

    fn response(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<ServiceReply> {
        self.route(request, path, query, port)
            .map(|reply| ServiceReply::Analysis(reply.status, reply.payload))
    }
}

fn reply(status: u16, payload: Value) -> AnalysisReply {
    AnalysisReply { status, payload }
}

/// 원본 `parse_qs(..., keep_blank_values=True)`의 빈 값 보존과 `+` 해석.
fn query_values(query: &str, name: &str) -> Vec<String> {
    query
        .split('&')
        .filter(|field| !field.is_empty())
        .map(|field| {
            let (key, value) = field.split_once('=').unwrap_or((field, ""));
            (unquote_plus(key), unquote_plus(value))
        })
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value)
        .collect()
}

fn unquote_plus(value: &str) -> String {
    let input = value.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'%' if input
                .get(index + 1..index + 3)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit)) =>
            {
                let high = (input[index + 1] as char).to_digit(16).unwrap_or(0);
                let low = (input[index + 2] as char).to_digit(16).unwrap_or(0);
                bytes.push((high * 16 + low) as u8);
                index += 2;
            }
            b'+' => bytes.push(b' '),
            byte => bytes.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
