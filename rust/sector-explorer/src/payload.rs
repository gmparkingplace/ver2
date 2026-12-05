//! 상위 라우터가 필드 이름을 문자열로 추정하지 않도록 하는 응답 자료형.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Benchmark {
    pub symbol: String,
    pub data_status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub symbol: String,
    pub name: String,
    pub data_status: String,
    pub reason: Option<String>,
    pub fetched_at: Option<String>,
    pub metric_status: String,
    pub value: Option<Value>,
    pub member_count: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewPayload {
    pub schema: String,
    pub mode: String,
    pub catalog_revision: String,
    pub snapshot_revision: String,
    pub as_of: Option<String>,
    pub checked_at: String,
    pub source: String,
    pub benchmark: Benchmark,
    pub sectors: Vec<Entry>,
    pub industry_etfs: Vec<Entry>,
    pub engine_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeIdentity {
    pub id: String,
    pub parent_id: Option<String>,
    pub kind: String,
    pub name: String,
    pub etf_symbol: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Etf {
    pub symbol: Option<String>,
    pub data_status: String,
    pub reason: Option<String>,
    pub fetched_at: Option<String>,
    pub metric_status: String,
    pub value: Option<Value>,
    pub review_frame: Option<Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Asset {
    pub symbol: String,
    pub name: String,
    pub kind: String,
    pub group: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub symbol: String,
    pub status: String,
    #[serde(rename = "expectedDate")]
    pub expected_date: Option<String>,
    pub frame: Option<Value>,
    // 원본에 누락된 reason과 null인 reason을 구별하는 공개 행은 Value 원문도 제공한다.
    #[serde(flatten)]
    pub metadata: serde_json::Map<String, Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub symbols: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub index: usize,
    pub size: usize,
    pub total: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Members {
    pub relation: String,
    pub registered: usize,
    pub evaluated: Option<usize>,
    pub breadth: Option<f64>,
    pub breadth_change: Option<f64>,
    pub spread: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodePayload {
    pub schema: String,
    pub mode: String,
    pub catalog_revision: String,
    pub snapshot_revision: String,
    pub as_of: Option<String>,
    pub checked_at: String,
    pub source: String,
    pub node: NodeIdentity,
    pub path: Vec<String>,
    pub benchmark: Benchmark,
    pub engine_status: String,
    pub etf: Etf,
    pub children: Vec<Value>,
    pub groups: Vec<Group>,
    pub assets: Vec<Asset>,
    pub rows: Vec<Row>,
    pub members: Members,
    pub page: Page,
    pub bundle: Option<Value>,
    pub focus: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_reason: Option<String>,
}
