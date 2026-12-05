//! 배치 호환 식별자는 계산 구현의 출처가 아니다. JS 원문을 열거나 요청하지 않는다.
use std::path::{Path, PathBuf};

pub const ORIGINS: [&str; 3] = [
    "repo-tree",
    "server:/volume-profile.js",
    "server:/results/dashboard/volume-profile.js",
];

fn executable() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("실행기 위치 확인 실패: {e}"))
}
fn metadata(exe: &Path) -> Result<serde_json::Value, String> {
    let path = exe.with_file_name("chartctl.deployment.json");
    match std::fs::read_to_string(&path) {
        Ok(s) => {
            let v: serde_json::Value =
                serde_json::from_str(&s).map_err(|e| format!("배치 메타데이터 JSON 오류: {e}"))?;
            if !v.is_object()
                || v.as_object().is_some_and(|o| {
                    o.keys()
                        .any(|k| !["jsOrigin", "project"].contains(&k.as_str()))
                })
            {
                return Err("배치 메타데이터는 jsOrigin/project 객체여야 합니다.".into());
            }
            Ok(v)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Value::Null),
        Err(e) => Err(format!("배치 메타데이터 읽기 실패: {e}")),
    }
}
fn repository(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .find(|p| p.join("rust/chartctl/Cargo.toml").is_file())
        .map(Path::to_path_buf)
}
pub fn vp_origin() -> Result<String, String> {
    if let Ok(origin) = std::env::var("CHARTCTL_JS_ORIGIN") {
        return origin_at(Path::new("/"), &serde_json::json!({"jsOrigin":origin}));
    }
    let exe = executable()?;
    let m = metadata(&exe)?;
    origin_at(&exe, &m)
}
fn origin_at(exe: &Path, m: &serde_json::Value) -> Result<String, String> {
    if let Some(origin) = m.get("jsOrigin") {
        return origin
            .as_str()
            .filter(|o| ORIGINS.contains(o))
            .map(str::to_owned)
            .ok_or_else(|| {
                "배치 jsOrigin은 repo-tree 또는 지원하는 server:/ 정적 경로여야 합니다.".into()
            });
    }
    if repository(exe).is_some() {
        return Ok("repo-tree".into());
    }
    Err("독립 배치에는 실행기 옆 chartctl.deployment.json의 jsOrigin을 명시하세요.".into())
}
pub fn project() -> Result<PathBuf, String> {
    let exe = executable()?;
    let m = metadata(&exe)?;
    if let Some(p) = m.get("project") {
        let p = p
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("배치 project는 비어 있지 않은 경로여야 합니다.")?;
        let p = PathBuf::from(p);
        return Ok(if p.is_absolute() {
            p
        } else {
            exe.with_file_name(p)
        });
    }
    repository(&exe)
        .ok_or_else(|| "설치본에서는 low --project 통합프로젝트폴더를 지정하세요.".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_origins_are_not_inferred_from_server() {
        for origin in ORIGINS {
            assert_eq!(
                origin_at(
                    Path::new("/nonexistent/chartctl"),
                    &serde_json::json!({"jsOrigin":origin})
                )
                .unwrap(),
                origin
            );
        }
        assert!(origin_at(
            Path::new("/nonexistent/chartctl"),
            &serde_json::json!({"jsOrigin":"rust-library"})
        )
        .is_err());
        assert!(origin_at(Path::new("/nonexistent/chartctl"), &serde_json::Value::Null).is_err());
    }
}
