use chart_sector_explorer::*;
use serde_json::{json, Value};
use std::cell::Cell;
struct Clock(Cell<f64>);
impl EngineClock for Clock {
    fn seconds(&self) -> f64 {
        self.0.get()
    }
}
struct Counting(usize);
impl Engine for Counting {
    fn identity(&self) -> Value {
        json!("counting")
    }
    fn run(&mut self, _: &Value) -> Result<Value, EngineError> {
        self.0 += 1;
        Ok(json!({}))
    }
}
#[test]
fn thirty_calls_exact_sixty_second_boundary() {
    let mut engine = BudgetedEngine::with_clock(Counting(0), Clock(Cell::new(0.0)));
    for _ in 0..30 {
        assert!(engine.run(&json!({})).is_ok());
    }
    assert_eq!(engine.run(&json!({})).unwrap_err().http_status, Some(429));
    engine.clock.0.set(59.999999);
    assert!(engine.run(&json!({})).is_err());
    engine.clock.0.set(60.0);
    assert!(engine.run(&json!({})).is_ok());
    assert_eq!(engine.inner.0, 31);
}
#[test]
fn typed_payload_preserves_complete_original_fields() {
    let fixture: Value =
        serde_json::from_str(include_str!("../verification/original.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let value = case["value"].clone();
        match case["mode"].as_str().unwrap() {
            "overview" => {
                let typed: payload::OverviewPayload =
                    serde_json::from_value(value.clone()).unwrap();
                assert_eq!(serde_json::to_value(typed).unwrap(), value);
            }
            "node" => {
                let typed: payload::NodePayload = serde_json::from_value(value.clone()).unwrap();
                assert_eq!(serde_json::to_value(typed).unwrap(), value);
            }
            _ => {}
        }
    }
}
