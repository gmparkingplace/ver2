# 이식 용어

| 원본 표현 | 뜻 | Rust 대응 또는 확인 위치 |
|---|---|---|
| 일봉 / `Bar` | 날짜순 OHLCV. 확정 시각이나 승인된 판단과는 별개 | `chart_entry_core::Bar`, `checked_bars` |
| `frame` | 봉·원신호 상태·지표선·표식, 별도 공급처 메타데이터 | `chart_entry_core::producer::produce`, `run`의 `frame` |
| 원신호 A/B/C/F | 추세 전환·침체 반등·고점 돌파·추세와 거래량 돌파 | `chart_entry_core::contract`의 일봉 판단. 저점 R/H 대체 금지 |
| 관찰 / `focus` | 섹터의 상대 변화와 후속으로 볼 우선순위, 매수 신호가 아님 | `chart_sector_core::run`, `sectors`/`bundle`/`observe` |
| `basis` / `observationBasis` | 전략 평가 기준 봉과 차트 관찰 봉. 동일하다고 가정하지 않는다 | 일봉 판단 결과 |
| `timingReason` | 실시간 동기화 사유가 아니라 현재 판단 모드의 근거 | `chart-timing.js`의 `assess`를 대조 |
| `dataRevision` / `decisionIdentity` | 자료의 개정 및 검색 시 사용한 자료·봉·설정의 식별. 다른 선택에는 원래 식별자를 붙이지 않는다 | `entry-panel.js`의 `evaluateEntryContext`를 대조 |
| 저장 자료 모드 | 새 시세 조회 없이 저장된 차트만 제공. 월봉이 없으면 다른 주기로 대체하지 않는다 | `run.py`의 `create_server(..., False)` 및 직접 파일 열기 |
