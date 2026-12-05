# 빌드 생성 파일 — 서버 내장 화면

저장소 루트에서 `python3 -B tools/embed-ui.py`로 재생성합니다.
`--ui`는 `results/dashboard/`의 최신 다크 화면과 기존 TradingView Lightweight Charts를 제공합니다.
`--wasm-preview`는 `rust/ui/web/`의 비교 화면입니다. 두 모드는 서로 또는 `--static`과 함께 쓸 수 없습니다.
기본 화면의 `/`와 `/index.html`은 `/chart-first.html`의 별칭입니다.
동결 자료는 첫 실험의 화면 입력만 복사하며 개인 설정·캐시 DB는 포함하지 않습니다.
