# 공유 시장 캐시

`chart-market-cache`는 수집 요청을 기존 Rust 저장소·대기열에 연결하는 독립 라이브러리다. 공급처나 사용자 설정을 찾지 않고 명시한 SQLite 경로와 주입한 수집기만 사용한다.

- [공개 API](<API.md>)
- [검증 범위·재현·한계](<VERIFICATION.md>)
- [구현](<src/lib.rs>)
- [원본 두 번과 후보의 60연산 대조](<tests/contract.rs>)
- [병합·재검사·양보와 분봉 분리](<tests/concurrency.rs>)
- [소유자·대기·종료](<tests/lifecycle.rs>)
- [두 번 조인·재종료 중 해제·자기 종료](<tests/termination.rs>)

제품 경로는 Python/JS·하위 프로세스·네트워크를 호출하지 않는다. 원본 기록기는 검증 전용이다. 실제 앱 연결·공급처·설치본 전환을 완료한 단위는 아니다.
