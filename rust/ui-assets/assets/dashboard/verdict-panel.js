'use strict';
/* 종합판단 패널: 기존 진입 판단 렌더가 끝날 때마다 같은 입력으로 요약을 갱신한다.
   판단 계산은 verdict.js의 순수 매핑만 사용하고, 화면 표시 외의 상태는 바꾸지 않는다. */
(function () {
  var lastGood = null;
  var lastGoodKey = null;
  var goodByContext = new Map();

  function contextKey(obs) {
    if (typeof S === 'undefined') return '';
    return JSON.stringify([S.symbol,S.tf,S.entryFamily,S.entryStrategies,S.lowStrategies,S.entryMode,S.entryMaxAtr,
      S.selectedAsOf || null,obs && obs.f && obs.f.candles && obs.f.candles[obs.oi] && obs.f.candles[obs.oi].time]);
  }

  function renderIntegrated(technical, historical) {
    var node = document.getElementById('integratedSummary');
    if (!node || !window.IntegratedSummary) return;
    var view = window.IntegratedSummary.build({ticker: S.symbol, technical: technical,
      ai: window.__researchSummary, historical: historical,
      formatPrice: typeof fmtP === 'function' ? fmtP : String});
    node.textContent = view.text;
    node.dataset.status = view.status;
  }

  function stateOf(obs) {
    var historical = !!(typeof S !== 'undefined' && (S.screenerReview ||
      S.selectedAsOf && obs && typeof latestTime === 'function' && S.selectedAsOf !== latestTime(obs.f)));
    var entry = null;
    if (typeof entryEvaluation === 'function') {
      try { entry = entryEvaluation(obs); } catch (e) { entry = null; }
    }
    return { historical: historical, entry: entry };
  }

  function evaluateFamily(obs, family) {
    if (typeof entryEvaluation !== 'function' || typeof S === 'undefined') return null;
    var previous = S.entryFamily;
    S.entryFamily = family;
    try { return entryEvaluation(obs); } finally { S.entryFamily = previous; }
  }

  function labelOf(code) {
    return {buy: '매수', hold: '보유', sell: '매도', wait: '관망', blocked: '보류'}[code] || code;
  }

  // 가격·지표는 관찰 위치가 아니라 실제 판정봉에 묶는다. 최신 levels는 과거 값의 대체물이 아니다.
  function decisionScene(obs, entry) {
    var frame = obs && obs.f;
    if (!frame || !entry || entry.basis == null) return null;
    var index = frame.candles.findIndex(function (bar) { return bar.time === entry.basis; });
    if (index < 0) return null;
    var line = function (key) {
      var point = (frame.lines && frame.lines[key] || []).find(function (p) { return p.time === entry.basis; });
      return point && Number.isFinite(point.value) ? point.value : null;
    };
    var atr = frame.state && frame.state[index] && frame.state[index].atr14;
    return {index: index, bar: frame.candles[index], recent: frame.candles.slice(0, index + 1),
      atr: Number.isFinite(atr) && atr > 0 ? atr : null, sma20: line('sma20'), sma60: line('sma60')};
  }

  function stopPrice(obs, entry) {
    try {
      var scene = decisionScene(obs, entry);
      if (!scene) return null;
      var candles = scene.recent.slice(-10);
      var low = Math.min.apply(null, candles.map(function (bar) { return Number(bar.low); }));
      var atr = scene.atr;
      var close = Number(candles[candles.length - 1].close);
      var values = [low];
      if (isFinite(atr) && atr > 0) values.push(close - 2 * atr);
      var stop = Math.max.apply(null, values.filter(function (value) { return isFinite(value) && value < close; }));
      return isFinite(stop) ? stop : null;
    } catch (e) { return null; }
  }

  function lowTargets(obs, entry) {
    try {
      var scene = decisionScene(obs, entry);
      if (!scene) return null;
      var all = scene.recent.slice(0, -1);
      var candles = all.slice(-180);
      var close = Number(scene.bar.close);
      var atr = scene.atr;
      if (!isFinite(atr) || atr <= 0) {
        var ranges = candles.slice(-14).map(function (b) { return Number(b.high) - Number(b.low); });
        atr = ranges.reduce(function (a, b) { return a + b; }, 0) / Math.max(1, ranges.length);
      }
      var lows10 = candles.slice(-10).map(function (b) { return Number(b.low); });
      var stop = Math.min.apply(null, lows10) - 0.5 * atr;
      var candidates = [];
      for (var i = 2; i < candles.length - 2; i++) {
        var high = Number(candles[i].high);
        if (high >= Number(candles[i - 1].high) && high >= Number(candles[i - 2].high) &&
            high >= Number(candles[i + 1].high) && high >= Number(candles[i + 2].high)) {
          candidates.push({price: high, kind: 'swing'});
        }
      }
      var high20 = Math.max.apply(null, candles.slice(-20).map(function (b) { return Number(b.high); }));
      candidates.push({price: high20, kind: '20봉 고점'});
      // 간이 매물대: 최근 60봉 종가를 ATR/2 단위로 묶어 거래량이 가장 많은 구간의 상단
      var buckets = {}, step = atr * 0.5;
      candles.slice(-60).forEach(function (b) {
        var key = Math.round(Number(b.close) / step);
        buckets[key] = (buckets[key] || 0) + Number(b.volume || 0);
      });
      var best = Object.keys(buckets).sort(function (a, b) { return buckets[b] - buckets[a]; })[0];
      if (best !== undefined) candidates.push({price: (Number(best) + 1) * step, kind: '매물대 상단'});
      candidates = candidates.filter(function (c) { return c.price > close + atr; })
        .sort(function (a, b) { return a.price - b.price; });
      var picked = [];
      candidates.forEach(function (c) {
        if (picked.every(function (p) { return Math.abs(p.price - c.price) > atr * 0.5; })) picked.push(c);
      });
      if (!picked.length || !(stop < close)) return null;
      var rr = (picked[0].price - close) / (close - stop);
      return {target1: picked[0], target2: picked[1] || null, stop: stop, rr: rr};
    } catch (e) { return null; }
  }

  function metaLine(obs, entry) {
    var parts = [];
    if (entry && entry.basis != null && typeof fmtT === 'function') parts.push('기준 봉 ' + fmtT(entry.basis));
    if (entry) {
      var frame = obs && obs.f;
      var regular = entry.basis != null && frame?.marketSession?.scope === 'regular' &&
        frame.marketSession.state === 'closed' && frame.lastConfirmedTime === entry.basis;
      parts.push(entry.code === 'historical' ? '과거 조건 비교' : entry.code === 'blocked' ? '봉 판단 보류' :
        entry.provisional ? '진행봉 · 잠정' : regular ? '정규장 확정봉 기준' : '확정봉 기준');
      parts.push(entry.family === 'low' ? '저점 매수' : '추세·돌파');
    }
    if (typeof S !== 'undefined' && S.tf) parts.push(S.tf);
    if (entry && entry.fetchedAt && typeof fmtClock === 'function') parts.push('조회 ' + fmtClock(entry.fetchedAt));
    if (typeof S !== 'undefined' && S.lastErr) parts.push('최근 조회 오류');
    return parts.join(' · ');
  }

  function renderVerdictPanel(obs) {
    var panel = document.getElementById('verdictPanel');
    if (!panel) return;
    var st = stateOf(obs);
    if (st.historical || st.entry?.code === 'historical') cancelPending();
    var nextTransition = Date.parse(obs?.f?.marketSession?.nextTransitionAt);
    var sessionExpired = !st.historical && (st.entry?.timingReason === 'session-expired' ||
      Number.isFinite(nextTransition) && Date.now() >= nextTransition);
    var key = contextKey(obs);
    if (lastGoodKey !== key) { lastGood = goodByContext.get(key) || null; lastGoodKey = key; }
    var intradayTf = ['M5', 'M15', 'M30', 'H1', 'H2', 'H4'].indexOf((typeof S !== 'undefined' && S.tf) || 'D') >= 0;
    // 일·주·월봉은 저장 봉 판단을 그대로 두고, 갱신 실패 문구만 덧붙인다.
    if (typeof S !== 'undefined' && S.lastErr && !sessionExpired && !intradayTf && lastGood && lastGoodKey === key) {
      var currentMeta = document.getElementById('verdictMeta');
      if (currentMeta && currentMeta.textContent.indexOf('저장 봉 기준') < 0) {
        currentMeta.textContent += ' · 저장 봉 기준';
      }
      var savedLabel = document.getElementById('verdictLabel');
      var savedReason = document.getElementById('verdictReason');
      var savedEvidence = document.getElementById('verdictEvidence');
      if (savedLabel) savedLabel.textContent = lastGood.label;
      if (savedReason) savedReason.textContent = lastGood.reason;
      if (savedEvidence) { savedEvidence.textContent = lastGood.evidenceText || ''; savedEvidence.hidden = !lastGood.evidenceText; }
      panel.dataset.verdict = lastGood.code; panel.dataset.tone = lastGood.tone;
      renderIntegrated(lastGood, st.historical);
      return;
    }
    // 자동 갱신의 일시 실패는 기존 판단을 흔들지 않는다. 연속 실패일 때만 보류로 바꾼다.
    var error = (typeof S !== 'undefined' && S.lastErr) || null;
    var suppressed = false;
    var intraday = ['M5', 'M15', 'M30', 'H1', 'H2', 'H4'].indexOf((typeof S !== 'undefined' && S.tf) || 'D') >= 0;
    // 일·주·월봉은 저장된 봉으로 판단할 수 있으므로 조회 실패를 보류 사유로 쓰지 않는다.
    if (error && !intraday && st.entry) {
      error = null;
      suppressed = true;
    } else if (error && S.autoRef && (S.failStreak || 0) < 2 && panel.dataset.verdict && panel.dataset.verdict !== 'blocked') {
      error = null;
      suppressed = true;
    }
    function judge(entry) {
      return window.Verdict.verdictFor({
        entry: entry, historical: st.historical, lastError: error,
        market: typeof window.__marketContext === 'function' ? window.__marketContext() : null,
        formatPrice: typeof fmtP === 'function' ? fmtP : null
      });
    }
    var selectedVerdict = judge(st.entry);
    var trendVerdict = null, lowVerdict = null, lowPlan = null;
    var selectedBlocked = !!(st.entry && st.entry.code === 'blocked');
    var v = trendVerdict || selectedVerdict;
    if (selectedBlocked) {
      v = selectedVerdict;
    } else if (trendVerdict && lowVerdict) {
      var lowText = lowVerdict.code === 'blocked' ? '진입 금지' : lowVerdict.label;
      v = Object.assign({}, trendVerdict, {
        label: trendVerdict.code === 'wait' && lowVerdict.code === 'buy'
          ? '관망 · 저점 매수 기회' : trendVerdict.label,
        reason: trendVerdict.reason + ' · 저점 매수: ' + lowText
      });
    }
    if (!sessionExpired && !intraday && typeof S !== 'undefined' && S.lastErr && lastGood) {
      v = lastGood;
      suppressed = true;
    } else if (!sessionExpired && suppressed && lastGood) v = lastGood;
    else if (!error && v.code !== 'blocked') {
      lastGood = v; lastGoodKey = key; goodByContext.set(key, v);
      if (goodByContext.size > 64) goodByContext.delete(goodByContext.keys().next().value);
    }
    if (v.code === 'blocked' && typeof S !== 'undefined' && S.refreshing) {
      v = Object.assign({}, v, {code: 'wait', label: '자료 확인 중', tone: 'neutral',
        reason: '차트 자료를 불러오는 중이에요.'});
    }
    var label = document.getElementById('verdictLabel');
    var reason = document.getElementById('verdictReason');
    var meta = document.getElementById('verdictMeta');
    if (label) label.textContent = v.label;
    if (reason) reason.textContent = v.reason;
    var evidence = document.getElementById('verdictEvidence');
    if (evidence) { evidence.textContent = v.evidenceText || ''; evidence.hidden = !v.evidenceText; }
    if (meta) {
      var bits = [metaLine(obs, st.entry)];
      if (trendVerdict) bits.push('돌파·추세 ' + labelOf(trendVerdict.code));
      if (lowVerdict) bits.push('저점 매수 ' + (lowVerdict.code === 'blocked' ? '진입 금지' : lowVerdict.label));
      if (lowPlan && typeof fmtP === 'function') {
        var plan = ['1차 ' + fmtP(lowPlan.target1.price)];
        if (lowPlan.target2) plan.push('2차 ' + fmtP(lowPlan.target2.price));
        plan.push('손절 ' + fmtP(lowPlan.stop));
        plan.push(lowPlan.rr.toFixed(1) + 'R');
        bits.push(plan.join(' · '));
      }
      var stop = stopPrice(obs, st.entry);
      if (stop !== null && typeof fmtP === 'function') bits.push('손절 참고 ' + fmtP(stop));
      var ai = typeof window !== 'undefined' && !S.screenerReview ? window.__researchSummary : null;
      if (ai && S.symbol === ai.ticker && ai.headline) {
        bits.push('AI ' + ai.headline + (ai.paths ? ' · 경로 ' + ai.paths + '개' : ''));
      }
      if ((suppressed || (typeof S !== 'undefined' && S.lastErr && !intraday)) && S.lastErr) bits.push('저장 봉 기준');
      meta.textContent = bits.filter(Boolean).join(' · ');
    }
    panel.dataset.verdict = v.code;
    panel.dataset.tone = v.tone;
    panel.dataset.detail = v.detail;
    renderIntegrated(v, st.historical);
    publishSignal(obs, st, selectedVerdict);
    return v;
  }

  var lastSignal = null;
  var lastPayload = null;
  var pendingTimer = null;

  function isoTime(time) {
    if (typeof time === 'string') {
      if (/^\d{4}-\d{2}-\d{2}$/.test(time)) return time + 'T00:00:00Z';
      var parsed = new Date(time);
      return isNaN(parsed.getTime()) ? null : parsed.toISOString().replace(/\.\d{3}Z$/, 'Z');
    }
    return typeof time === 'number' ? new Date(time * 1000).toISOString().replace(/\.\d{3}Z$/, 'Z') : null;
  }

  function cancelPending() {
    clearTimeout(pendingTimer);
    pendingTimer = null;
  }

  function signalPayload(obs, st, verdict) {
    if (!obs || !obs.f || typeof S === 'undefined' || S.screenerReview || st.historical ||
        !st.entry || st.entry.code === 'historical') return null;
    var scene = decisionScene(obs, st.entry);
    if (!scene || !S.symbol || !Number.isFinite(scene.bar.close)) return null;
    var asOf = isoTime(scene.bar.time);
    if (!asOf) return null;
    var last10 = scene.recent.slice(-10), last20 = scene.recent.slice(-20);
    var levels = last10.length < 5 ? null : {
      low10: Math.min.apply(null, last10.map(function (bar) { return Number(bar.low); })),
      high20: Math.max.apply(null, last20.map(function (bar) { return Number(bar.high); })),
      sma20: scene.sma20, sma60: scene.sma60, atr14: scene.atr,
      stopPrice: stopPrice(obs, st.entry)
    };
    return {
      contract: 'momentum-v1', ticker: S.symbol, timeframe: S.tf, as_of: asOf,
      provisional: !!st.entry.provisional, basis: st.entry.basis,
      price: {value: scene.bar.close, source: 'chart-app'}, levels: levels,
      verdict: {code: verdict.code, label: verdict.label,
        ruleVersion: (window.EntryModel && window.EntryModel.VERSION) || 'entry-model-v1'},
      evidence: (st.entry.exitEvidence || []).map(function (item) { return Object.assign({}, item); })
    };
  }

  function publishSignal(obs, st, verdict) {
    try {
      var payload = signalPayload(obs, st, verdict);
      if (!payload) { cancelPending(); return; }
      var signature = JSON.stringify(payload);
      if (signature === lastPayload) { cancelPending(); return; }
      cancelPending();
      var key = contextKey(obs), frame = obs.f;
      pendingTimer = setTimeout(function () {
        pendingTimer = null;
        // 예약 후 복기·종목·주기·설정·자료가 바뀌었거나 장 경계를 지났으면 보내지 않는다.
        if (S.screenerReview || st.historical || st.entry.code === 'historical') return;
        var current = typeof currentObs === 'function' ? currentObs() : obs;
        if (!current || current.f !== frame || contextKey(current) !== key) return;
        var currentState = stateOf(current);
        var currentVerdict = window.Verdict.verdictFor({entry: currentState.entry, historical: currentState.historical,
          lastError: S.lastErr || null, market: typeof window.__marketContext === 'function' ? window.__marketContext() : null,
          formatPrice: typeof fmtP === 'function' ? fmtP : null});
        if (JSON.stringify(signalPayload(current, currentState, currentVerdict)) !== signature) return;
        lastPayload = signature;
        lastSignal = [payload.ticker, payload.timeframe, payload.as_of, payload.verdict.code].join('|');
        fetch('/api/signal-snapshot', {
          method: 'POST', headers: {'Content-Type': 'application/json'},
          body: signature, cache: 'no-store'
        }).catch(function () { /* 게시 실패는 차트 표시에 영향을 주지 않는다 */ });
      }, 800);
    } catch (e) { cancelPending(); /* 게시 실패는 화면을 막지 않는다 */ }
  }

  window.SignalPublisher = {publish: publishSignal, last: function () { return lastSignal; }};
  window.VerdictPanel = { render: renderVerdictPanel };

  if (typeof window.renderEntryPanel === 'function') {
    var original = window.renderEntryPanel;
    window.renderEntryPanel = function (obs) {
      var out = original.apply(this, arguments);
      try { renderVerdictPanel(obs); } catch (e) { /* 요약 실패가 진입 판단을 막지 않는다 */ }
      return out;
    };
  }
})();
