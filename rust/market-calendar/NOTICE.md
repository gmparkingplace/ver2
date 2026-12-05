# NOTICE

이 crate의 Rust 코드는 chart-assistant 프로젝트의 일부로 작성되었다.

## 포함 자료

`data/sessions.bin`과 `data/manifest.json`의 달력 자료는 다음 패키지의 공개 일정에서 파생되었다.

- 이름: exchange_calendars
- 버전: 4.13.2
- 라이선스: Apache License 2.0
- 원천: https://github.com/gerrymanoim/exchange_calendars
- 라이선스 원문: `THIRD_PARTY_LICENSES/exchange_calendars-4.13.2-LICENSE`
- 라이선스 SHA-256: `e35c4578f7db4498e62e278978f6c42e0fce6f21f9993a060b08a33549cd3044`

원천 패키지의 일정 표를 세션 날짜·UTC 개장·폐장·분리구간과 시간대 전이로 정규화해 압축 저장했다. 원천 코드를 포함하거나 재배포하지 않는다. 이 자료에는 원천 저작자의 보증이나 이 프로젝트와의 제휴가 없다.

## 상표

Toss 및 관련 명칭은 해당 권리자의 상표다. 이 crate는 Toss API를 호출하지 않으며, Toss 달력 모양은 합성 fixture로만 검증한다. exchange_calendars도 이 프로젝트와 무관하다.
