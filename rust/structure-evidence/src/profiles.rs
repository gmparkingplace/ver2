//! 원본 자체 프로필. balanced·legacy는 의도적으로 지원하지 않는다.
use serde_json::{json, Value};
pub const PROFILES: &[&str] = &["baseline"];
pub const RULE_VERSION: &str = "structure-evidence-d-v1";
pub fn parameters(profile: &str) -> Result<Value, String> {
    if profile != "baseline" {
        return Err("unknown-structure-evidence-profile".into());
    }
    Ok(json!({"version":1,"toleranceAtr":0.25,"headExcessAtr":0.25,
        "minSeparationBars":3,"maxSpanBars":60,"maxTotalBars":90,
        "breakoutAtr":0.1,"invalidationAtr":0.3,"retestBandAtr":0.15,
        "candidateBars":20,"trackingBars":30,"priorTrendBars":30,"priorTrendMinBars":10,
        "flatTrendPct":2.0,"volumeBaselineBars":20,"volumeSupportRatio":1.2}))
}
pub fn config_id(profile: &str) -> Result<String, String> {
    let digest = chart_market_store::revision(&parameters(profile)?).map_err(|e| e.to_string())?;
    Ok(format!("structure-evidence-v1-{}", &digest[..10]))
}
pub fn rule_version(timeframe: &str, profile: &str) -> Result<&'static str, String> {
    if timeframe != "D" {
        return Err("unsupported-structure-evidence-timeframe".into());
    }
    parameters(profile)?;
    Ok(RULE_VERSION)
}
