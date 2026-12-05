use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../core/src/producer.rs");
    println!("cargo:rerun-if-changed={}", source.display());
    let text = fs::read_to_string(source)?;
    let text = text.split("#[cfg(test)]").next().ok_or("원본 경계 없음")?;
    let mut generated = text
        .lines()
        .filter(|line| !line.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    generated.push_str(
        r#"
// 기존 비공개 계산기를 변경·복사하지 않고 같은 모듈 안에서 호출한다.
pub fn mean(v: &[f64], w: usize) -> Vec<f64> { rolling_mean(v, w, w) }
pub fn rsi(v: &[f64], w: usize) -> Vec<f64> { wilder_rsi(v, w) }
pub fn atr(h: &[f64], l: &[f64], c: &[f64], w: usize) -> Vec<f64> { atr_wilder(h,l,c,w) }
pub fn extreme(v: &[f64], w: usize, max: bool) -> Vec<f64> { shifted_rolling_extreme(v,w,max) }
"#,
    );
    fs::write(
        PathBuf::from(env::var("OUT_DIR")?).join("producer.rs"),
        generated,
    )?;
    Ok(())
}
