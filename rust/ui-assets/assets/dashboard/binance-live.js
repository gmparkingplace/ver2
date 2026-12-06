/* 암호화폐(*-USD) 전용 Binance 공개 WebSocket 실시간 스트림 (가입·API 키 불필요).
   주식 종목은 건드리지 않고 기존 toss-live.js에 그대로 위임한다. */
"use strict";
(() => {
  if (typeof window === "undefined" || typeof WebSocket === "undefined") return;

  const FRESH_MS = 15000;
  const HEADER_THROTTLE_MS = 250;
  const TF_TO_INTERVAL = {
    D: "1d",
    W: "1w",
    M: "1M",
    H4: "4h",
    H2: "2h",
    H1: "1h",
    M30: "30m",
    M15: "15m",
    M5: "5m",
  };

  const isCrypto = (sym) => typeof sym === "string" && /-USD$/i.test(sym.trim());

  function toBinancePair(sym) {
    if (!isCrypto(sym)) return null;
    const rawBase = sym.trim().toUpperCase().replace(/-USD$/, "");
    const base = rawBase.replace(/[0-9]+$/, "");
    if (!base || !/^[A-Z]{2,12}$/.test(base)) return null;
    return base + "USDT";
  }

  function intervalOf(tf) {
    return TF_TO_INTERVAL[tf] || "1d";
  }

  let ws = null;
  let activeKey = null; // `${symbol}|${interval}`
  let activeSymbol = null;
  let activePair = null;
  let activeInterval = null;
  let state = "idle"; // idle | connecting | subscribed | reconnecting
  let quote = null;
  let generation = 0;
  let reconnectTimer = null;
  let reconnectDelay = 2000;
  let expiryTimer = null;
  let lastHeaderRefreshAt = 0;
  let headerTimer = null;

  const origTossQuote = typeof window.__tossQuote === "function" ? window.__tossQuote : null;
  const origTossState = typeof window.__tossState === "function" ? window.__tossState : null;
  const origTossGeneration = typeof window.__tossGeneration === "function" ? window.__tossGeneration : null;

  function isFresh() {
    if (!quote || quote.generation !== generation || typeof S === "undefined" || !S.autoRef || document.hidden) {
      return false;
    }
    const age = Date.now() - Date.parse(quote.receivedAt || quote.timestamp);
    return state === "subscribed" && Number.isFinite(age) && age >= 0 && age < FRESH_MS;
  }

  function scheduleHeaderRefresh() {
    if (typeof window.__refreshHeader !== "function") return;
    const now = Date.now();
    const wait = HEADER_THROTTLE_MS - (now - lastHeaderRefreshAt);
    if (wait <= 0) {
      lastHeaderRefreshAt = now;
      window.__refreshHeader();
    } else if (headerTimer === null) {
      headerTimer = setTimeout(() => {
        headerTimer = null;
        lastHeaderRefreshAt = Date.now();
        if (typeof window.__refreshHeader === "function") window.__refreshHeader();
      }, wait);
    }
  }

  function scheduleExpiry() {
    if (expiryTimer !== null) {
      clearTimeout(expiryTimer);
      expiryTimer = null;
    }
    if (!quote) return;
    const stamp = Date.parse(quote.receivedAt || quote.timestamp);
    const delay = Number.isFinite(stamp) ? stamp + FRESH_MS - Date.now() : NaN;
    if (!Number.isFinite(delay) || delay <= 0 || delay > FRESH_MS) return;
    expiryTimer = setTimeout(() => {
      expiryTimer = null;
      paint();
      scheduleHeaderRefresh();
    }, delay + 16);
  }

  window.__binanceLiveState = () => ({
    state,
    symbol: activeSymbol,
    pair: activePair,
    interval: activeInterval,
    provider: "binance",
    capability: true,
  });

  window.__tossState = () => {
    if (typeof S !== "undefined" && isCrypto(S.symbol)) {
      return {
        state,
        symbol: activeSymbol || S.symbol,
        pair: activePair,
        interval: activeInterval,
        provider: "binance",
        capability: true,
      };
    }
    return origTossState ? origTossState() : { state: "idle", symbol: null, capability: false };
  };

  window.__tossGeneration = () => {
    if (typeof S !== "undefined" && isCrypto(S.symbol)) return generation;
    return origTossGeneration ? origTossGeneration() : 0;
  };

  window.__tossQuote = () => {
    if (typeof S !== "undefined" && isCrypto(S.symbol)) {
      if (S.screenerReview || S.selectedAsOf || activeSymbol !== S.symbol || !quote) return null;
      const refTs = Date.parse(quote.receivedAt || quote.timestamp);
      return {
        ...quote,
        provider: "binance",
        generation,
        cached: false,
        age: Number.isFinite(refTs) ? Math.max(0, Date.now() - refTs) : 0,
        symbol: activeSymbol,
        connection: state,
        enabled: S.autoRef && !document.hidden,
        fresh: isFresh(),
      };
    }
    return origTossQuote ? origTossQuote() : null;
  };

  function paint() {
    if (typeof S === "undefined" || !isCrypto(S.symbol)) return;
    const el = document.getElementById("realtimeLine");
    if (!el) return;
    el.hidden = false;
    if (S.screenerReview || S.selectedAsOf) {
      el.textContent = "과거 시점 보기 · 실시간 가격 표시 없음";
      return;
    }
    if (!S.autoRef) {
      el.textContent = "Binance 실시간 일시정지 · 자동갱신 OFF";
      return;
    }
    const labels = {
      idle: "실시간 수신 대기",
      connecting: "실시간 연결 중",
      subscribed: "실시간 구독 연결됨",
      reconnecting: "연결 끊김 · 재연결 중",
    };
    const pairLabel = activePair ? `${activePair} (${activeInterval || intervalOf(S.tf)})` : S.symbol;
    let text = `Binance 공개 스트림 · ${pairLabel} · ${labels[state] || "연결 확인 중"}`;
    if (quote && activeSymbol === S.symbol) {
      const stamp = new Date(quote.timestamp);
      text += " · " + (isFresh() ? "시세 수신 시각" : "마지막 시세 시각");
      text += " · " + stamp.toLocaleString("ko-KR", { hour12: false });
    }
    el.textContent = text;
  }

  function clearTimers() {
    if (reconnectTimer !== null) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
    if (expiryTimer !== null) {
      clearTimeout(expiryTimer);
      expiryTimer = null;
    }
    if (headerTimer !== null) {
      clearTimeout(headerTimer);
      headerTimer = null;
    }
  }

  function close() {
    clearTimers();
    generation++;
    if (ws) {
      try {
        ws.onopen = null;
        ws.onmessage = null;
        ws.onerror = null;
        ws.onclose = null;
        ws.close();
      } catch (_) {}
    }
    ws = null;
    activeKey = null;
    activeSymbol = null;
    activePair = null;
    activeInterval = null;
    quote = null;
    state = "idle";
    reconnectDelay = 2000;
  }

  function applyLiveBar(k) {
    if (typeof S === "undefined" || S.selectedAsOf || S.screenerReview) return;
    if (typeof candles === "undefined" || !candles || typeof candles.update !== "function") return;
    if (typeof frameOf !== "function" || typeof curSym !== "function") return;
    const f = frameOf(curSym());
    const lastBar = f?.candles?.at(-1);
    if (!lastBar || !Number.isFinite(lastBar.open)) return;

    const kClose = Number(k.c);
    const kHigh = Number(k.h);
    const kLow = Number(k.l);
    const kVol = Number(k.v);
    if (!Number.isFinite(kClose) || kClose <= 0) return;

    const nextOpen = lastBar.open;
    const nextHigh = Math.max(lastBar.high, Number.isFinite(kHigh) ? kHigh : kClose, kClose);
    const nextLow = Math.min(lastBar.low, Number.isFinite(kLow) ? kLow : kClose, kClose);

    try {
      candles.update({
        time: lastBar.time,
        open: nextOpen,
        high: nextHigh,
        low: nextLow,
        close: kClose,
      });
    } catch (_) {}

    if (typeof volS !== "undefined" && volS && typeof volS.update === "function" && Number.isFinite(kVol) && kVol >= 0) {
      try {
        const upColor =
          typeof ChartTheme !== "undefined" ? ChartTheme.colors.volumeUp : "rgba(211,47,47,.5)";
        const downColor =
          typeof ChartTheme !== "undefined" ? ChartTheme.colors.volumeDown : "rgba(24,89,201,.5)";
        volS.update({
          time: lastBar.time,
          value: kVol,
          color: kClose >= nextOpen ? upColor : downColor,
        });
      } catch (_) {}
    }
  }

  function connect(symbol, pair, interval) {
    close();
    activeSymbol = symbol;
    activePair = pair;
    activeInterval = interval;
    activeKey = `${symbol}|${interval}`;
    state = "connecting";
    const mineGen = generation;
    const url = `wss://data-stream.binance.vision/ws/${pair.toLowerCase()}@kline_${interval}`;

    let sock;
    try {
      sock = new WebSocket(url);
    } catch (_) {
      state = "reconnecting";
      paint();
      return;
    }
    ws = sock;

    sock.onopen = () => {
      if (ws !== sock || generation !== mineGen) return;
      reconnectDelay = 2000;
      state = "subscribed";
      paint();
      scheduleHeaderRefresh();
    };

    sock.onmessage = (event) => {
      if (ws !== sock || generation !== mineGen || typeof S === "undefined" || S.symbol !== symbol) return;
      if (S.screenerReview || S.selectedAsOf || !S.autoRef || document.hidden) {
        sync();
        return;
      }
      let msg;
      try {
        msg = JSON.parse(event.data);
      } catch (_) {
        return;
      }
      const k = msg && msg.e === "kline" ? msg.k : null;
      if (!k) return;
      const price = Number(k.c);
      if (!Number.isFinite(price) || price <= 0) return;

      const eventMs = Number.isFinite(Number(msg.E)) ? Number(msg.E) : Date.now();
      const nowIso = new Date().toISOString();
      state = "subscribed";
      quote = {
        kind: "trade",
        provider: "binance",
        pair,
        interval,
        price,
        open: Number(k.o),
        high: Number(k.h),
        low: Number(k.l),
        volume: Number(k.v),
        timestamp: new Date(eventMs).toISOString(),
        receivedAt: nowIso,
        generation: mineGen,
      };

      applyLiveBar(k);
      scheduleExpiry();
      paint();
      scheduleHeaderRefresh();
    };

    sock.onerror = () => {
      if (ws !== sock || generation !== mineGen) return;
      state = "reconnecting";
      paint();
    };

    sock.onclose = () => {
      if (ws !== sock || generation !== mineGen) return;
      ws = null;
      if (typeof S === "undefined" || !isCrypto(S.symbol) || !S.autoRef || document.hidden) {
        state = "idle";
        paint();
        return;
      }
      state = "reconnecting";
      paint();
      const wait = reconnectDelay;
      reconnectDelay = Math.min(reconnectDelay * 2, 10000);
      reconnectTimer = setTimeout(() => {
        reconnectTimer = null;
        if (generation !== mineGen) return;
        sync(true);
      }, wait);
    };

    paint();
  }

  function sync(forceReconnect) {
    if (typeof S === "undefined") return;
    const eligible =
      !S.selectedAsOf &&
      !S.screenerReview &&
      S.autoRef &&
      !document.hidden &&
      isCrypto(S.symbol);

    if (!eligible) {
      if (ws || activeKey) close();
      if (isCrypto(S.symbol)) paint();
      return;
    }

    const pair = toBinancePair(S.symbol);
    if (!pair) {
      if (ws || activeKey) close();
      paint();
      return;
    }

    const interval = intervalOf(S.tf);
    const wantedKey = `${S.symbol}|${interval}`;
    if (!forceReconnect && wantedKey === activeKey && ws) {
      paint();
      return;
    }
    connect(S.symbol, pair, interval);
  }

  document.addEventListener("DOMContentLoaded", () => {
    if (location.protocol !== "http:" && location.protocol !== "https:") return;
    sync();
    setInterval(() => {
      sync();
      if (typeof S !== "undefined" && isCrypto(S.symbol)) paint();
    }, 1000);
    document.addEventListener("visibilitychange", () => sync());
    window.addEventListener("pagehide", close);
    window.addEventListener("pageshow", () => sync());
    const btnAuto = document.getElementById("btnAuto");
    if (btnAuto) btnAuto.addEventListener("click", () => setTimeout(() => sync(), 0));
    const symEl = document.getElementById("sym");
    if (symEl) symEl.addEventListener("change", () => setTimeout(() => sync(), 0));
  });
})();
