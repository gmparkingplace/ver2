/* 토스 인증 정보는 서버에만 두고 브라우저에서는 체결만 소비한다. */
"use strict";
(() => {
  // 유일한 실시간 기준. 표시와 진입 근거가 같은 15초 규칙을 쓰고, 지나면 검증된 확정 일봉 또는 빈 가격으로 돌아간다.
  const FRESH_MS = 15000;
  let capability = false, realtimeScope = null, source = null, activeSymbol = null, state = "idle";
  let quote = null, nextChartAt = 0, generation = 0, expiryTimer = null;
  const forcedTransitions=new Map();
  const intraday = () => typeof isIntraTF === "function" ? isIntraTF(S.tf) : S.tf === "H4";
  // 2026-12-02: 봉 기준이 Yahoo여도 모든 주기에서 체결을 구독한다. 구버전 서버의 intraday 범위는 그대로 존중한다.
  const allowedTimeframe = () => realtimeScope !== "intraday" || intraday();
  const isFresh = () => {
    if (!quote || quote.generation !== generation || !S.autoRef || document.hidden) return false;
    const age = Date.now() - Date.parse(quote.timestamp);
    return quote.kind === "trade" && !quote.cached && state === "subscribed" &&
      Number.isFinite(age) && age >= 0 && age < FRESH_MS;
  };
  // 만료는 15초가 되는 순간 단발로 다시 그린다. 1초 동기화 간격이 자격을 늘리지 않는다.
  function scheduleExpiry() {
    if (expiryTimer !== null) { clearTimeout(expiryTimer); expiryTimer = null; }
    if (!quote) return;
    const stamp = Date.parse(quote.timestamp);
    const delay = Number.isFinite(stamp) ? stamp + FRESH_MS - Date.now() : NaN;
    if (!Number.isFinite(delay) || delay <= 0 || delay > FRESH_MS) return;
    expiryTimer = setTimeout(() => {
      expiryTimer = null;
      if (typeof window.__refreshHeader === "function") window.__refreshHeader();
      paint();
    }, delay + 8);
  }
  window.__tossGeneration = () => generation;
  window.__tossState = () => ({state, symbol: activeSymbol, capability});
  window.__tossQuote = () => !S.screenerReview && !S.selectedAsOf && allowedTimeframe() && activeSymbol === S.symbol && quote ? {...quote, generation, cached:quote.cached === true, age:Date.now()-Date.parse(quote.timestamp), symbol:activeSymbol, connection:state, enabled:S.autoRef && !document.hidden, fresh:isFresh()} : null;
  const supported = (s) => !!s && !s.startsWith("^") && !s.endsWith("-USD");
  function paint() {
    const el = document.getElementById("realtimeLine");
    if (!el) return;
    if (!capability) { el.hidden = true; return; }
    el.hidden = false;
    if (S.screenerReview || S.selectedAsOf) {
      el.textContent = "과거 시점 보기 · 실시간 가격 표시 없음"; return;
    }
    if (!allowedTimeframe()) {
      el.textContent = "Yahoo 일봉 기반 · 일·주·월봉은 실시간 체결을 구독하지 않아요 · " +
        (!S.autoRef ? "자동갱신 OFF" : document.hidden ? "캔들 조회 일시정지" : "캔들 스냅샷 60초 간격 조회"); return;
    }
    const labels = {idle:"실시간 수신 대기", connecting:"실시간 연결 중", subscribed:"실시간 구독 연결됨",
      reconnecting:"연결 끊김 · 재연결 중", rejected:"구독 거절", "quote-unavailable":"최근 가격 조회 실패"};
    if (!supported(S.symbol)) { el.textContent = "이 종목은 yfinance 조회를 사용해요 · 토스 실시간 체결 대상 아님"; return; }
    if (!S.autoRef) { el.textContent = "실시간 수신 일시정지 · 자동갱신 OFF"; return; }
    let text = "토스증권 · " + (labels[state] || "실시간 연결 확인 중");
    if (quote && activeSymbol === S.symbol) {
      const stamp = new Date(quote.timestamp);
      text += " · " + (isFresh() ? "시세 수신 시각" : "마지막 시세 시각");
      text += " · " + stamp.toLocaleString("ko-KR", {hour12:false});
      if (!isFresh()) text += " (새 체결 대기)";
    } else text += " · 새 체결 대기";
    if (intraday()) {
      const frame = frameOf(curSym());
      const label = typeof intraWord === "function" ? intraWord(S.tf) : "4시간봉";
      text += frame?.source === "toss" ? ` · ${label}: 토스 1분봉 집계` :
        frame?.source === "yfinance" ? ` · ${label}: yfinance 집계` : ` · ${label} 공급처 확인 중`;
    } else {
      const frame = frameOf(curSym());
      const basis = frame?.source === "yfinance" ? "Yahoo 일봉" : frame?.source === "toss" ? "토스 일봉" : "공급처 확인 중";
      text += ` · 봉 기준 ${basis} · 60초 간격 스냅샷`;
    }
    el.textContent = text;
  }
  function close() {
    if (expiryTimer !== null) { clearTimeout(expiryTimer); expiryTimer = null; }
    generation++;
    if (source) source.close();
    source = null; activeSymbol = null; quote = null; state = "idle";
  }
  function sync() {
    const wanted = capability && allowedTimeframe() && !S.selectedAsOf && !S.screenerReview && serverMode && S.autoRef && !document.hidden && supported(S.symbol) ? S.symbol : null;
    if (wanted === activeSymbol) { paint(); return; }
    close();
    if (!wanted) { paint(); return; }
    const symbol = wanted;
    activeSymbol = symbol; state = "connecting";
    source = new EventSource(API + "api/toss/stream?code=" + encodeURIComponent(symbol));
    const mine = source, mineGeneration = generation;
    mine.onmessage = event => {
      if (source !== mine || generation !== mineGeneration || S.symbol !== symbol) return;
      if (S.screenerReview || S.selectedAsOf || !allowedTimeframe()) { sync(); return; }
      let data;
      try { data = JSON.parse(event.data); } catch (_) { return; }
      if (data.kind === "status") {
        state = data.state;
      } else if ((data.kind === "quote" || data.kind === "trade") &&
                 Number.isFinite(data.price) && data.price > 0 && Number.isFinite(Date.parse(data.timestamp))) {
        const timestamp=Date.parse(data.timestamp), previous=Date.parse(quote?.timestamp);
        const demotion=quote?.kind === "trade" && data.kind === "quote" && timestamp <= previous;
        if (!demotion && (!quote || timestamp >= previous)) quote = {...data, generation:mineGeneration, receivedAt:data.receivedAt ?? new Date(Date.now()).toISOString()};
        if (data.kind === "trade") {
          state = "subscribed";
          // 진행 중인 마지막 캔들의 화면 표시만 실시간 체결가로 숨 쉬게 반영 (원본 확정 프레임은 변경하지 않음)
          try {
            if (!S.selectedAsOf && !S.screenerReview && typeof candles !== "undefined" && candles?.update && typeof frameOf === "function" && typeof curSym === "function") {
              const f = frameOf(curSym());
              const lastBar = f?.candles?.at(-1);
              if (f && f.confirmed === false && lastBar && Number.isFinite(lastBar.open)) {
                candles.update({
                  time: lastBar.time,
                  open: lastBar.open,
                  high: Math.max(lastBar.high, data.price),
                  low: Math.min(lastBar.low, data.price),
                  close: data.price,
                });
              }
            }
          } catch (_) {}
        }
        scheduleExpiry();
      }
      paint();
      // 체결이나 연결 상태가 도착하면 1초 타이머를 기다리지 않고 상단 가격·배지를 즉시 갱신한다.
      if (typeof window.__refreshHeader === "function") window.__refreshHeader();
    };
    mine.onerror = () => { if (source === mine && generation === mineGeneration) { quote = null; state = "reconnecting"; paint(); } };
    paint();
  }
  document.addEventListener("DOMContentLoaded", async () => {
    if (location.protocol !== "http:" && location.protocol !== "https:") return;
    async function discover() {
      try {
        const response = await fetch("api/market-provider");
        if (!response.ok) return;
        const data = await response.json(); capability = data.provider === "toss" && data.realtime === true;
        realtimeScope = data.realtimeScope;
      } catch (_) { capability = false; }
      sync();
    }
    await discover();
    setInterval(() => {
      sync();
      if (typeof renderSummary === "function") renderSummary();
      // 체결이 오면 상단 가격을 15초 규칙으로 다시 계산한다. 봉 재조회는 하지 않는다.
      if (typeof window.__refreshHeader === "function") window.__refreshHeader();
      const frame=frameOf(curSym()),now=Date.now();
      const active=['open','break'].includes(frame?.marketSession?.state);
      const interval=active&&intraday()?30000:60000;
      const key=S.symbol+'#'+S.tf;
      const transitions=[frame?.marketSession?.nextTransitionAt,frame?.nextConfirmationAt]
        .map(Date.parse).filter(t=>Number.isFinite(t)&&t<=now&&t>Date.parse(frame?.fetchedAt));
      const transition=transitions.length?Math.max(...transitions):null;
      const force=transition!==null&&forcedTransitions.get(key)!==transition;
      // 이미 장 마감 + 확정봉 완료 + 다음 장 경계 전이면 60초마다 불필요한 재조회(stale→판단 보류 왕복)를 보내지 않는다.
      const nextBoundary = Date.parse(frame?.marketSession?.nextTransitionAt);
      const closedConfirmed = frame?.marketSession?.state === 'closed' && frame?.confirmed === true &&
        transition === null && !S.lastErr && (!Number.isFinite(nextBoundary) || now < nextBoundary);
      if (serverMode && S.autoRef && !document.hidden && !S.refreshing && !S.screenerReview &&
          !closedConfirmed && now >= S.nextAutoAt && now >= nextChartAt &&
          (force || now-(S.lastRefreshAttemptAt||0)>=interval)) {
        if(force)forcedTransitions.set(key,transition);
        nextChartAt = now+5000;
        refreshLive({force,reason:"auto"});
      }
      if (typeof Watchlist !== "undefined" && Watchlist) Watchlist.tick(now);
    }, 1000);
    document.addEventListener("visibilitychange", sync);
    window.addEventListener("pagehide", close);
    window.addEventListener("pageshow", sync);
    document.getElementById("btnRefresh").addEventListener("click", discover);
    document.getElementById("btnAuto").addEventListener("click", sync);
    document.getElementById("sym").addEventListener("change", sync);
  });
})();
