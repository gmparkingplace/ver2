//! 공유형 진입점. 계산·행 검증·응답 조인은 기존 Explorer 한 벌을 그대로 호출한다.
use crate::service::EngineCache;
use crate::*;
use chart_sector_catalog::Catalog;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// 요청별 사본을 반환한다. 저장 읽기 동안의 좁은 잠금은 어댑터가 관리한다.
/// 엔진 실행이 끝날 때까지 저장소 잠금을 유지해서는 안 된다.
pub trait SharedSource: Send + Sync {
    fn rows(
        &self,
        codes: &[String],
        provider: &str,
        context: &Context,
    ) -> Result<Vec<Value>, String>;
    fn publication_stamp(&self, codes: &[String]) -> Option<Value>;
}
/// 공유 가능한 직접 계산기. 슬롯·예산은 ConcurrentEngine이 담당한다.
pub trait SharedEngine: Send + Sync {
    fn identity(&self) -> Value;
    /// 입력 직렬화 크기 검사 뒤, 슬롯 획득 전에 설치/가용성을 확인한다.
    /// 직접 NativeEngine에는 설치 파일이 없다. 외부 실행기를 자동 탐색하지 않는다.
    fn preflight(&self, _request: &Value) -> Result<(), EngineError> {
        Ok(())
    }
    fn run(&self, request: &Value) -> Result<Value, EngineError>;
}
impl SharedEngine for NativeEngine {
    fn identity(&self) -> Value {
        Engine::identity(self)
    }
    fn run(&self, request: &Value) -> Result<Value, EngineError> {
        Engine::run(&mut NativeEngine, request)
    }
}

/// 실행 한 건만 허용한다. 캐시 미스마다 비대기 슬롯 → 30회/60초 예산 순서다.
/// 같은 키 동시 미스도 합류하거나 슬롯 획득 후 캐시를 재검사하지 않는다.
pub struct ConcurrentEngine<E, C = MonotonicClock> {
    pub inner: E,
    pub clock: C,
    executing: AtomicBool,
    calls: Mutex<VecDeque<f64>>,
}
impl<E: SharedEngine> ConcurrentEngine<E> {
    pub fn new(inner: E) -> Self {
        Self::with_clock(inner, MonotonicClock::default())
    }
}
impl<E: SharedEngine, C: EngineClock + Send + Sync> ConcurrentEngine<E, C> {
    pub fn with_clock(inner: E, clock: C) -> Self {
        Self {
            inner,
            clock,
            executing: AtomicBool::new(false),
            calls: Mutex::new(VecDeque::new()),
        }
    }
}
struct Slot<'a>(&'a AtomicBool);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
fn failure(reason: &str, http_status: Option<u16>) -> EngineError {
    EngineError {
        status: "error".into(),
        reason: reason.into(),
        http_status,
    }
}
impl<E: SharedEngine, C: EngineClock + Send + Sync> SharedEngine for ConcurrentEngine<E, C> {
    fn identity(&self) -> Value {
        self.inner.identity()
    }
    fn run(&self, request: &Value) -> Result<Value, EngineError> {
        if compact(request, false).len() + 1 > MAX_INPUT {
            return Err(failure("engine-input-too-large", None));
        }
        self.inner.preflight(request)?;
        if self
            .executing
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(failure("sector-engine-busy", Some(429)));
        }
        let _slot = Slot(&self.executing);
        {
            let mut calls = self
                .calls
                .lock()
                .map_err(|_| failure("sector-explorer-unavailable", Some(503)))?;
            let tick = self.clock.seconds();
            while calls.front().is_some_and(|time| tick - time >= 60.0) {
                calls.pop_front();
            }
            if calls.len() >= 30 {
                return Err(failure("sector-engine-rate-limit", Some(429)));
            }
            calls.push_back(tick);
        }
        self.inner
            .run(request)
            .and_then(|value| crate::engine_output::validate_value(value, request))
    }
}

struct SourceRef<'a, S>(&'a S);
impl<S: SharedSource> Source for SourceRef<'_, S> {
    fn rows(
        &mut self,
        codes: &[String],
        provider: &str,
        context: &Context,
    ) -> Result<Vec<Value>, String> {
        self.0.rows(codes, provider, context)
    }
    fn publication_stamp(&mut self, codes: &[String]) -> Option<Value> {
        self.0.publication_stamp(codes)
    }
}
struct EngineRef<'a, E>(&'a E);
impl<E: SharedEngine> Engine for EngineRef<'_, E> {
    fn identity(&self) -> Value {
        self.0.identity()
    }
    fn run(&mut self, request: &Value) -> Result<Value, EngineError> {
        self.0.run(request)
    }
}

/// 서버 전체에 한 인스턴스를 둔다. 이 타입 전체를 Mutex로 감싸지 않는다.
/// 완료 응답·엔진 LRU는 별도 잠금이며 저장 읽기/계산 중에는 보유하지 않는다.
pub struct SharedExplorer<S, E = ConcurrentEngine<NativeEngine>> {
    pub source: S,
    pub engine: E,
    engine_cache: EngineCache,
    replies: Arc<Mutex<Replies>>,
}
impl<S: SharedSource> SharedExplorer<S> {
    pub fn native(source: S) -> Self {
        Self::new(source, ConcurrentEngine::new(NativeEngine))
    }
}
impl<S: SharedSource, E: SharedEngine> SharedExplorer<S, E> {
    /// E는 이미 슬롯/예산이 적용된 SharedEngine이어야 한다.
    /// 직접 계산기는 ConcurrentEngine::new(inner)로 한 번만 감싼다.
    pub fn new(source: S, engine: E) -> Self {
        Self {
            source,
            engine,
            engine_cache: Arc::default(),
            replies: Arc::default(),
        }
    }
    fn request(&self) -> Explorer<SourceRef<'_, S>, EngineRef<'_, E>> {
        Explorer::shared(
            SourceRef(&self.source),
            EngineRef(&self.engine),
            self.engine_cache.clone(),
            self.replies.clone(),
        )
    }
    pub fn reply(
        &self,
        request: &Request,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Reply {
        self.request().reply(request, catalog, provider, context)
    }
    pub fn overview(
        &self,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<Value, Error> {
        self.request().overview(catalog, provider, context)
    }
    pub fn node(
        &self,
        id: &str,
        page: usize,
        catalog: &Catalog,
        provider: &str,
        context: &Context,
    ) -> Result<Value, Error> {
        self.request().node(id, page, catalog, provider, context)
    }
    /// v1/v2가 같은 슬롯·30회/60초 예산을 공유한다. v1에는 LRU를 적용하지 않는다.
    pub fn v1_snapshot(
        &self,
        sector: Option<&str>,
        catalog: &[Value],
        provider: &str,
        context: &Context,
    ) -> Result<Value, Error> {
        crate::v1::snapshot(
            &mut SourceRef(&self.source),
            &mut EngineRef(&self.engine),
            sector,
            catalog,
            provider,
            context,
        )
    }
    pub fn v1_reply(
        &self,
        request: &crate::v1::Request,
        catalog: &[Value],
        provider: &str,
        context: &Context,
    ) -> Reply {
        crate::v1::reply(
            &mut SourceRef(&self.source),
            &mut EngineRef(&self.engine),
            request,
            catalog,
            provider,
            context,
        )
    }
    /// 진행 중 요청을 취소하지 않는다. 실행 예산도 초기화하지 않는다.
    pub fn clear(&self) -> Result<(), Error> {
        self.engine_cache
            .lock()
            .map_err(|_| Error::new(503, "sector-explorer-unavailable"))?
            .clear();
        self.replies
            .lock()
            .map_err(|_| Error::new(503, "sector-explorer-unavailable"))?
            .clear();
        Ok(())
    }
}
