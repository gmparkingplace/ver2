//! 관심목록 상태·로컬 저장(원본 `results/dashboard/watchlist.js`의 저장 계약 이식).
//!
//! 계산·조회는 하지 않는다. 그룹·종목 상태와 브라우저 `localStorage` 저장/복원만 맡는다.
//! 저장 키·JSON 형식·검증 규칙은 원본을 그대로 옮겼다.
//!
//! 저장 계약(원본 `watchlist.js`):
//! - 키: `cf_watchlists_v1`
//! - 값: `{"version":1,"activeGroupId":<string|null>,"groups":[{"id":...,"name":...,"symbols":[{"symbol":...,"name":...}]}]}`
//! - 로드 검증: `version===1`, `groups` 배열, 각 그룹 `id`·`name` 문자열, `symbols` 배열,
//!   각 종목 `symbol`·`name` 문자열, 그룹 id 중복 없음, 그룹 내 종목 중복 없음.
//! - 검증 실패(깨진 저장)면 **저장을 덮어쓰지 않고** 기본 상태로 표시한다.
//!
//! 그룹 id는 원본이 `crypto.randomUUID()`로 만든다. 이 모듈은 호출자가 id를 넘기게 해
//! 네이티브 시험을 결정적으로 만든다(앱은 wasm에서 uuid 형식 난수를 만든다).

use serde_json::Value;

pub const STORAGE_KEY: &str = "cf_watchlists_v1";
pub const DEFAULT_GROUP_NAME: &str = "관심 종목";
pub const CORRUPTED_MESSAGE: &str = "즐겨찾기 저장 내용을 읽을 수 없어요";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchSymbol {
    pub symbol: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchGroup {
    pub id: String,
    pub name: String,
    pub symbols: Vec<WatchSymbol>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchState {
    pub version: u32,
    pub active_group_id: Option<String>,
    pub groups: Vec<WatchGroup>,
}

/// 저장 로드 결과. 원본처럼 깨진 저장은 상태를 바꾸지 않고 표시만 한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
    Missing,
    Valid(WatchState),
    Corrupted,
}

impl WatchState {
    pub fn new_default(id: &str) -> Self {
        Self {
            version: 1,
            active_group_id: Some(id.to_owned()),
            groups: vec![WatchGroup {
                id: id.to_owned(),
                name: DEFAULT_GROUP_NAME.to_owned(),
                symbols: Vec::new(),
            }],
        }
    }

    pub fn active(&self) -> Option<&WatchGroup> {
        self.active_group_id
            .as_ref()
            .and_then(|id| self.groups.iter().find(|group| &group.id == id))
    }

    fn active_mut(&mut self) -> Option<&mut WatchGroup> {
        let id = self.active_group_id.clone()?;
        self.groups.iter_mut().find(|group| group.id == id)
    }

    /// `watchlist.js::load`의 검증 규칙.
    pub fn parse(raw: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(raw).ok()?;
        if value.get("version").and_then(Value::as_u64) != Some(1) {
            return None;
        }
        let groups = value.get("groups")?.as_array()?;
        let mut parsed = Vec::with_capacity(groups.len());
        let mut ids = std::collections::BTreeSet::new();
        for group in groups {
            let id = group.get("id")?.as_str()?.to_owned();
            let name = group.get("name")?.as_str()?.to_owned();
            let symbols = group.get("symbols")?.as_array()?;
            let mut parsed_symbols = Vec::with_capacity(symbols.len());
            let mut symbol_set = std::collections::BTreeSet::new();
            for symbol in symbols {
                let code = symbol.get("symbol")?.as_str()?.to_owned();
                let symbol_name = symbol.get("name")?.as_str()?.to_owned();
                if !symbol_set.insert(code.clone()) {
                    return None;
                }
                parsed_symbols.push(WatchSymbol { symbol: code, name: symbol_name });
            }
            if !ids.insert(id.clone()) {
                return None;
            }
            parsed.push(WatchGroup { id, name, symbols: parsed_symbols });
        }
        let active = match value.get("activeGroupId") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => return None,
        };
        Some(Self { version: 1, active_group_id: active, groups: parsed })
    }

    /// 저장 로드. 원본 `init()`과 같은 판정(없음/정상/깨짐).
    pub fn load(raw: Option<&str>, _new_id: &str) -> Loaded {
        match raw {
            None | Some("") => Loaded::Missing,
            Some(raw) => match Self::parse(raw) {
                Some(mut state) => {
                    if state
                        .active_group_id
                        .as_ref()
                        .is_none_or(|id| !state.groups.iter().any(|group| &group.id == id))
                    {
                        state.active_group_id = state.groups.first().map(|group| group.id.clone());
                    }
                    Loaded::Valid(state)
                }
                None => Loaded::Corrupted,
            },
        }
    }

    /// `addGroup(name)` — id는 호출자가 만든다.
    pub fn add_group(&mut self, name: &str, id: &str) -> Result<(), &'static str> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("그룹 이름을 입력해 주세요");
        }
        if self.groups.iter().any(|group| group.name == trimmed) {
            return Err("같은 이름의 그룹이 이미 있어요");
        }
        self.groups.push(WatchGroup {
            id: id.to_owned(),
            name: trimmed.to_owned(),
            symbols: Vec::new(),
        });
        self.active_group_id = Some(id.to_owned());
        Ok(())
    }

    /// `deleteGroup(id)`.
    pub fn delete_group(&mut self, id: &str) -> Result<(), &'static str> {
        if self.groups.len() <= 1 {
            return Err("마지막 하나의 그룹은 삭제할 수 없어요");
        }
        if !self.groups.iter().any(|group| group.id == id) {
            return Err("그룹을 찾을 수 없어요");
        }
        self.groups.retain(|group| group.id != id);
        if self.active_group_id.as_deref() == Some(id) {
            self.active_group_id = self.groups.first().map(|group| group.id.clone());
        }
        Ok(())
    }

    /// `addSymbol(symbol, name)`.
    pub fn add_symbol(&mut self, symbol: &str, name: &str) -> Result<(), &'static str> {
        let Some(group) = self.active_mut() else {
            return Err("활성 그룹이 없어요");
        };
        if group.symbols.iter().any(|item| item.symbol == symbol) {
            return Err("이미 등록된 종목");
        }
        group.symbols.push(WatchSymbol {
            symbol: symbol.to_owned(),
            name: name.to_owned(),
        });
        Ok(())
    }

    /// `removeSymbol(symbol)`.
    pub fn remove_symbol(&mut self, symbol: &str) -> Result<(), &'static str> {
        let Some(group) = self.active_mut() else {
            return Err("활성 그룹이 없어요");
        };
        group.symbols.retain(|item| item.symbol != symbol);
        Ok(())
    }

    /// `JSON.stringify(state)`와 같은 키 순서의 저장 문자열.
    pub fn storage_json(&self) -> String {
        let groups: Vec<String> = self
            .groups
            .iter()
            .map(|group| {
                let symbols: Vec<String> = group
                    .symbols
                    .iter()
                    .map(|symbol| {
                        format!(
                            "{{\"symbol\":{},\"name\":{}}}",
                            quote(&symbol.symbol),
                            quote(&symbol.name)
                        )
                    })
                    .collect();
                format!(
                    "{{\"id\":{},\"name\":{},\"symbols\":[{}]}}",
                    quote(&group.id),
                    quote(&group.name),
                    symbols.join(",")
                )
            })
            .collect();
        format!(
            "{{\"version\":1,\"activeGroupId\":{},\"groups\":[{}]}}",
            match &self.active_group_id {
                Some(id) => quote(id),
                None => "null".to_owned(),
            },
            groups.join(",")
        )
    }

    /// 그룹 id 값을 발생 순서 토큰(`<id1>`, `<id2>`, …)으로 바꾼 저장 문자열.
    /// 원본 2회 기록은 `crypto.randomUUID`를 고정값으로 치환하고, 이 정규화로 id 값만
    /// 무시하고 **키 순서·구조·문자열을 바이트 비교**한다(치환·정규화 목록은 문서).
    pub fn normalized_storage_json(&self) -> String {
        let mut tokens = std::collections::BTreeMap::new();
        for (index, group) in self.groups.iter().enumerate() {
            tokens.insert(group.id.clone(), format!("<id{}>", index + 1));
        }
        let groups: Vec<String> = self
            .groups
            .iter()
            .map(|group| {
                let symbols: Vec<String> = group
                    .symbols
                    .iter()
                    .map(|symbol| {
                        format!(
                            "{{\"symbol\":{},\"name\":{}}}",
                            quote(&symbol.symbol),
                            quote(&symbol.name)
                        )
                    })
                    .collect();
                format!(
                    "{{\"id\":{},\"name\":{},\"symbols\":[{}]}}",
                    quote(tokens.get(&group.id).map(String::as_str).unwrap_or(&group.id)),
                    quote(&group.name),
                    symbols.join(",")
                )
            })
            .collect();
        let active = match &self.active_group_id {
            Some(id) => tokens.get(id).cloned().unwrap_or_else(|| id.clone()),
            None => "null".to_owned(),
        };
        let active_text = if active == "null" {
            "null".to_owned()
        } else {
            quote(&active)
        };
        format!(
            "{{\"version\":1,\"activeGroupId\":{active_text},\"groups\":[{}]}}",
            groups.join(",")
        )
    }
}

fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_contract_matches_original_shape() {
        let mut state = WatchState::new_default("id-1");
        state.add_group("테스트", "id-2").expect("그룹");
        state.add_symbol("005930.KS", "삼성전자").expect("종목");
        assert_eq!(
            state.storage_json(),
            "{\"version\":1,\"activeGroupId\":\"id-2\",\"groups\":[{\"id\":\"id-1\",\"name\":\"관심 종목\",\"symbols\":[]},{\"id\":\"id-2\",\"name\":\"테스트\",\"symbols\":[{\"symbol\":\"005930.KS\",\"name\":\"삼성전자\"}]}]}"
        );
        assert_eq!(
            state.normalized_storage_json(),
            "{\"version\":1,\"activeGroupId\":\"<id2>\",\"groups\":[{\"id\":\"<id1>\",\"name\":\"관심 종목\",\"symbols\":[]},{\"id\":\"<id2>\",\"name\":\"테스트\",\"symbols\":[{\"symbol\":\"005930.KS\",\"name\":\"삼성전자\"}]}]}"
        );
    }

    #[test]
    fn load_validation_matches_original_rules() {
        assert_eq!(WatchState::load(None, "id"), Loaded::Missing);
        assert_eq!(WatchState::load(Some("broken"), "id"), Loaded::Corrupted);
        assert_eq!(WatchState::load(Some("{\"version\":2}"), "id"), Loaded::Corrupted);
        let duplicated = "{\"version\":1,\"activeGroupId\":\"a\",\"groups\":[{\"id\":\"a\",\"name\":\"x\",\"symbols\":[]},{\"id\":\"a\",\"name\":\"y\",\"symbols\":[]}]}";
        assert_eq!(WatchState::load(Some(duplicated), "id"), Loaded::Corrupted);
        let valid = "{\"version\":1,\"activeGroupId\":\"b\",\"groups\":[{\"id\":\"a\",\"name\":\"x\",\"symbols\":[]},{\"id\":\"b\",\"name\":\"y\",\"symbols\":[{\"symbol\":\"AAPL\",\"name\":\"애플\"}]}]}";
        let loaded = match WatchState::load(Some(valid), "id") {
            Loaded::Valid(state) => state,
            other => panic!("정상 저장이 아닙니다: {other:?}"),
        };
        assert_eq!(loaded.active().expect("활성").name, "y");
    }

    #[test]
    fn operation_errors_match_original_messages() {
        let mut state = WatchState::new_default("a");
        assert_eq!(state.add_group("  ", "b"), Err("그룹 이름을 입력해 주세요"));
        state.add_group("테스트", "b").expect("그룹");
        assert_eq!(state.add_group("테스트", "c"), Err("같은 이름의 그룹이 이미 있어요"));
        assert_eq!(state.delete_group("a").expect("삭제"), ());
        assert_eq!(state.delete_group("b"), Err("마지막 하나의 그룹은 삭제할 수 없어요"));
        state.add_symbol("AAPL", "애플").expect("종목");
        assert_eq!(state.add_symbol("AAPL", "애플"), Err("이미 등록된 종목"));
    }
}
