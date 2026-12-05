//! 원본 소스 계약 검사.
//!
//! 이 crate는 `results/dashboard/obs-model.js`와 `chart-first.html`의 특정 시점 동작을
//! 옮겼다. 원본이 바뀌면 오라클만 다시 만들지 말고 이 시험을 먼저 확인한다.
//! 파일은 읽기만 한다.

fn read(relative: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} 읽기 실패: {error}", path.display()))
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn assert_contains(source: &str, snippet: &str) {
    assert!(
        source.contains(&normalize(snippet)),
        "원본에서 다음 정의를 찾지 못했다: {snippet}"
    );
}

#[test]
fn obs_model_rules_still_match_the_port() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../results/dashboard/obs-model.js");
    if !path.exists() {
        eprintln!("건너뜀: 기존 언어 삭제됨(백업·동결 기록은 verification에 있음): results/dashboard/obs-model.js");
        return;
    }
    let source = normalize(&read("results/dashboard/obs-model.js"));
    for snippet in [
        "var OBS = { proxATR: 0.5, nearLowATR: 1.0, volOk: 1.0, rsiLo: 30, rsiHi: 50 };",
        "var RULE_VERSION = \"OBS-2026-09-07\";",
        "close: \"종가\", sma60: \"장기 평균\", sma20: \"단기 평균\",",
        "don_hi: \"최근 고점\", don_lo: \"직전 저점\", rsi14: \"RSI\",",
        "vol_ratio: \"거래량 비율\", atr14: \"ATR\",",
        "push({ id: \"close\", role: \"decisive\", label: \"종가\", observedRaw: null, referenceRaw: null, result: \"unknown\", missingReason: \"가격 자료 없음\", sourceField: \"close\" });",
        "missingReason: \"판단 입력 없음\"",
        "if (!miss(st.don_lo) && close < st.don_lo) {",
        "if (!miss(st.rsi14) && st.rsi14 > OBS.rsiLo && st.rsi14 < OBS.rsiHi && !miss(st.sma20) && close > st.sma20) {",
        "if (!miss(st.sma60) && !miss(st.sma20) && close > st.sma60 && st.sma20 > st.sma60) {",
        "(st.don_hi - close) / atr > 0 && (st.don_hi - close) / atr <= OBS.proxATR",
        "(close - st.don_lo) / atr >= 0 && (close - st.don_lo) / atr <= OBS.nearLowATR",
        "return finish(\"breaklow\", \"최근 10봉 최저가 아래\",",
        "return finish(\"rebound\", \"반등 시도\",",
        "return finish(\"uptrend\", \"상승 흐름\",",
        "return finish(\"watch\", \"기준선 접근 주시\",",
        "return finish(\"support\", \"저점 부근·지지 확인 중\",",
        "var label = weak ? \"관망 · 장기 평균 아래\" : \"관망 · 추가 조건 확인 중\";",
        "return finish(\"flat\", label,",
        "return finish(\"unknown\", \"확인 불가\",",
    ] {
        assert_contains(&source, snippet);
    }
}

#[test]
fn chart_call_site_formatting_still_matches_the_port() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../results/dashboard/chart-first.html");
    if !path.exists() {
        eprintln!("건너뜀: 기존 언어 삭제됨(백업·동결 기록은 verification에 있음): results/dashboard/chart-first.html");
        return;
    }
    let source = normalize(&read("results/dashboard/chart-first.html"));
    for snippet in [
        "const isKR = (s) => /\\.(KS|KQ)$/.test(s || \"\") || s === \"^KS11\" || s === \"^KQ11\";",
        "const INTRA_WORD = {M5:\"5분봉\", M15:\"15분봉\", M30:\"30분봉\", H1:\"1시간봉\", H2:\"2시간봉\", H4:\"4시간봉\"};",
        "const isIntraTF = (tf) => Object.prototype.hasOwnProperty.call(INTRA_MINUTES, tf);",
        "const avgWord = (n) => S.tf === \"W\" ? `${n}주 평균` : isIntraTF(S.tf) ? `최근 ${n}개 ${intraWord(S.tf)} 평균` : S.tf === \"M\" ? `${n}개월 평균` : `${n}일 평균`;",
        "const fmtP = (v) => { if (v == null || isNaN(Number(v))) return \"-\"; const sym = S.symbol || \"\"; if (isKR(sym)) return Number(v).toLocaleString(\"ko-KR\", { maximumFractionDigits: 0 }) + \"원\"; return \"$\" + Number(v).toLocaleString(\"en-US\", { maximumFractionDigits: 2 }); };",
        "function obsCtx(confirmed) { return { price: fmtP, avgWord, symbol: S.symbol, timeframe: S.tf, sourceVersion: S.sourceKind === \"live\" ? \"server-live\" : \"data.js-exp008\", confirmed: !!confirmed, }; }",
        "judgeObs: (st) => ObsModel.judgeObs(st, obsCtx(true)),",
    ] {
        assert_contains(&source, snippet);
    }
}
