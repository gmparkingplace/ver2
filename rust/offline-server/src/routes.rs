use crate::{Request, control_path};
use serde_json::Value;

/// 패턴·분석 응답과 대시보드 응답은 본문 외에도 헤더 순서가 다르다.
/// 이미 길이를 검사한 섹터 본문은 다시 파싱하거나 직렬화하지 않는다.
pub enum ServiceReply {
    Analysis(u16, Value),
    Dashboard(u16, Value),
    DashboardBytes(u16, Vec<u8>),
    /// 원본 `Handler.api` 응답: 본문은 Python 표기, 헤더에 `Cache-Control`이 없다.
    Api(u16, Value),
    /// 상태선·헤더·본문을 호출자가 이미 `Response`로 완성한 경우. 그대로 전송한다.
    Raw(crate::Response),
    /// `Api`와 같은 헤더 계약이되 본문 바이트를 호출자가 이미 만든 경우.
    /// 비유한 수 표식처럼 재직렬화하면 원본과 달라지는 본문에 쓴다.
    ApiBytes(u16, Vec<u8>),
    /// 응답 없이 연결만 닫는다. 원본에서 처리기 예외가 `do_GET` 밖으로 전파된 경우.
    Abort,
}

/// 헤더를 보낸 뒤 본문을 조각내어 계속 쓰는 응답(SSE 등).
///
/// `Server`·`Date`는 전송 계층이 먼저 쓰고, `headers`는 그 뒤에 순서대로 쓴다.
/// `write`는 헤더 뒤에 바로 호출되며 연결을 닫는 책임도 호출자에게 있다.
pub type StreamWriter = Box<dyn FnOnce(&mut dyn std::io::Write) -> std::io::Result<()> + Send>;

pub struct StreamReply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub write: StreamWriter,
}

/// 전역 루프백·같은 출처 검사를 통과한 요청만 받는다.
pub trait ServiceRoutes: Send + Sync {
    fn mode(&self) -> &'static str {
        "cached-patterns"
    }
    /// 승인된 요청에 한해 전송 계층이 읽어도 될 본문 길이.
    fn body_limit(&self, _request: &Request, _path: &str, _port: u16) -> usize {
        0
    }
    fn handle(
        &self,
        _request: &Request,
        _path: &str,
        _query: &str,
        _port: u16,
    ) -> Option<(u16, Value)> {
        None
    }
    /// 상태선·헤더·본문을 이미 완성한 원문 바이트. 있으면 전송 계층이 그대로 쓴다.
    /// 원본 처리기의 헤더 순서·임의 헤더(`Retry-After` 등)를 재구성 없이 보존할 때 쓴다.
    fn wire(&self, _request: &Request, _path: &str, _query: &str, _port: u16) -> Option<Vec<u8>> {
        None
    }
    /// 끊기지 않는 스트림 응답. 기본은 없음이며, 있으면 전송 계층이 직접 조각을 쓴다.
    fn stream(
        &self,
        _request: &Request,
        _path: &str,
        _query: &str,
        _port: u16,
    ) -> Option<StreamReply> {
        None
    }
    /// `path`는 `urlsplit`의 경로다. 기존 분석 처리기는 `urlparse`처럼 마지막 매개변수를 뺀다.
    fn response(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<ServiceReply> {
        self.handle(request, control_path(path), query, port)
            .map(|(s, v)| ServiceReply::Analysis(s, v))
    }
}
