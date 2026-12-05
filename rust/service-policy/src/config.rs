//! 호출자가 주입한 환경과 읽기 전용 설정 파일.

use crate::json::{self, JsonKind, Parsed, Slim};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// 프로세스 환경을 복사하지 않고 호출자가 명시한 값만 담는 환경 스냅숏.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    values: BTreeMap<OsString, OsString>,
}

impl Env {
    pub fn new() -> Self {
        Self::default()
    }

    /// 값을 넣고 같은 객체를 돌려준다. 같은 키는 마지막 값이 남는다.
    pub fn set(&mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> &mut Self {
        self.values.insert(key.into(), value.into());
        self
    }

    /// 키 하나를 가진 새 환경.
    pub fn with(key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        let mut env = Self::new();
        env.set(key, value);
        env
    }

    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        let mut env = Self::new();
        for (key, value) in pairs {
            env.set(key, value);
        }
        env
    }

    /// 원본 `os.environ.get`과 같이 없으면 `None`, 있으면 값 그대로다.
    pub fn get(&self, key: &str) -> Option<&OsStr> {
        self.values.get(OsStr::new(key)).map(OsString::as_os_str)
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// `.local.json`을 읽은 결과. 원본 예외 분류를 그대로 나눈다.
pub(crate) enum Config {
    Missing,
    Io,
    Invalid,
    NonObject(JsonKind),
    Object(Vec<(String, Slim)>),
}

pub(crate) fn read(root: &Path) -> Config {
    let path = root.join(".local.json");
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Config::Missing,
        Err(_) => return Config::Io,
    };
    match json::parse(&bytes) {
        Ok(Parsed::Object(pairs)) => Config::Object(pairs),
        Ok(Parsed::NonObject(value)) => Config::NonObject(value.kind()),
        Err(_) => Config::Invalid,
    }
}

/// 중복 키는 파서가 마지막 값으로 접어 두었다.
pub(crate) fn lookup<'a>(pairs: &'a [(String, Slim)], key: &str) -> Option<&'a Slim> {
    pairs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}
