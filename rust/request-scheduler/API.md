# 호출 접점

구현 반영: 생성 순서와 거절 생성기, 종료 후 상태를 [고정 원문](verification/lane-order.json)과 직렬화 바이트로 대조했다. `cargo test --offline --locked` 20개(라이브러리 5개 + 통합 15개, 그중 생존 확인·자기 종료 2개) 및 `clippy --all-targets -- -D warnings` 통과. 같은 종료 동작을 공유 캐시 수준의 3사례로 원본 두 번과 대조한 기록은 `market-cache`의 [종료 검증](../market-cache/VERIFICATION.md)과 [termination.rs](../market-cache/tests/termination.rs)에 있다. 이 생성기는 공유 캐시에서 그대로 호출할 수 있다.

`RequestScheduler::new(wait_seconds, max_pending, expire_seconds)`는 기존 호출을 유지한다. `RequestScheduler::with_busy_factory(wait_seconds, max_pending, expire_seconds, factory)`는 진단 시각까지 대조해야 하는 호출자가 사용한다. `BusyFactory = Arc<dyn Fn(&str) -> QueueBusy + Send + Sync>`이며 기본 구현은 `QueueBusy::new`다. 이 함수는 오류 생성만 담당하며 잠금 안에서도 호출될 수 있으므로 스케줄러 재진입이나 입출력을 하지 않는다. 큐 대기와 우선순위 승격은 실제 단조시계를 계속 쓴다. 콜백이 반환한 `JobError`는 이 생성기로 교체하지 않는다.

`snapshot().lanes.pending`은 사전순이 아니라 처음 큐가 생성된 순서다. 상한이 0이라 첫 요청이 거절되더라도 빈 큐가 남는다.

`close(&self) -> Result<(), JobError>`는 대기 작업을 취소하고 **호출할 때마다** 생성 순서대로 워커별 최대 2초 기다린다. 첫 호출이 한도를 넘겨도 완료 신호와 손잡이를 유지하고, 끝난 워커의 손잡이만 회수한다. 그래서 두 번째·세 번째 호출도 원본의 `Thread.join(timeout=2)`처럼 다시 기다린다. 수집 콜백이 아직 실행 중이면 `any_worker_alive()`는 `true`이고, 호출자는 `close()`가 성공하고 이 값이 `false`가 된 뒤에만 저장소를 해제한다. 한도에 걸린 워커가 있어도 `close()`는 오류가 아니라 `Ok(())`를 돌려준다(원본 `join(timeout=2)`와 같다). 완료·실패로 끝난 워커의 수는 진단에 남는다.

자기 워커 차례에서는 기다리지 않고 `JobError::Failed(SelfJoin)`을 반환한다. 원본은 `RuntimeError('cannot join current thread')`다. 이 오류를 만나면 남은 워커의 대기를 중단하고 즉시 반환하며, 공유 캐시는 이를 `CacheError` 이름 `RuntimeError`로 사상하고 저장소를 닫지 않는다. 콜백이 잡고 정상 반환하면 완료, 그대로 전달하면 실패로 집계된다. 다른 워커가 먼저 생성됐다면 자기 워커 앞의 대기는 생략하지 않는다.
