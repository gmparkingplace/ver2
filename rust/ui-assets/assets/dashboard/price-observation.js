/*
 * 장중 "가격만 관찰" 모델. 설계: docs/design-live-glass-20261202/Architecture.md 4.4
 *
 * 이 모듈은 표시용 관찰만 만든다. 기존 EntryModel·ChartTiming·원천 봉·지표·신호를
 * 수정하거나 대체하지 않으며, 반환값에 진입 후보·판단 코드·매수 허가 필드를 두지 않는다.
 *
 *   const built = PriceObservation.buildBasis({symbol,tf,selectedAsOf,daily,meta,maxAtr,entryModel,now});
 *   const obs   = PriceObservation.observe({built,quote,ctx,now});
 *
 * buildBasis 는 직전 확정 일봉(c)까지만 읽어 기준을 동결한다. c 이후 봉·지표·신호는
 * 기준에 들어가지 않는다. observe 는 적격 체결가를 그 동결 기준과만 비교한다.
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.PriceObservation = factory();
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';
  const FINITE = Number.isFinite;
  const POSITIVE = (v) => FINITE(v) && v > 0;
  const exact = (a, b) => typeof a === typeof b && a === b;
  const unsupported = (reason) => ({ ok: false, reason });
  const indexOf = (frame, time) => (frame && frame.candles ? frame.candles : []).findIndex((bar) => exact(bar.time, time));
  const byTime = (arr, time) => (arr || []).find((point) => exact(point.time, time)) || null;
  const round = (value, digits) => {
    const scale = Math.pow(10, digits);
    return Math.round(value * scale) / scale;
  };
  const isStock = (symbol) => !!symbol && !String(symbol).startsWith('^') && !String(symbol).endsWith('-USD');

  // F 원신호 계산에 쓰는 기존 모델. 브라우저는 전역, 시험은 require 로 주입한다.
  function resolveEntryModel(injected) {
    if (injected) return injected;
    if (typeof EntryModel !== 'undefined' && EntryModel && typeof EntryModel.evaluate === 'function') return EntryModel;
    return null;
  }

  /*
   * 직전 확정 일봉 기준을 만든다.
   * 입력: {symbol, tf, selectedAsOf, daily, maxAtr, entryModel}
   * 반환: {ok:true, basis} 또는 {ok:false, reason, detail}
   *   reason: unsupported-context | unsupported-symbol | daily-missing | source-mismatch |
   *           session-not-open | confirmed-missing | history-short | basis-meta-missing |
   *           basis-meta-invalid | scale-unverified | basis-date-mismatch | entry-model-missing
   */
  function buildBasis(input) {
    const x = input || {};
    if (x.selectedAsOf != null) return unsupported('unsupported-context');
    if (x.tf !== 'D') return unsupported('unsupported-context');
    if (!isStock(x.symbol)) return unsupported('unsupported-symbol');
    const daily = x.daily;
    if (!daily || !Array.isArray(daily.candles) || daily.candles.length < 2) return unsupported('daily-missing');
    // 가격 비교는 Yahoo 조정계열 확정 봉을 기준으로만 한다. 토스 일봉·집계 봉은 여기 섞지 않는다.
    if (daily.source !== 'yfinance') return { ...unsupported('source-mismatch'), detail: daily.source || 'unknown' };
    // 서버 달력 원천은 'exchange-calendar'(정규장) 또는 'toss'(통합장)로 표기된다.
    // 가격 관찰은 정규장(Yahoo 조정계열)에서만 하므로 scope 로 판정한다.
    const session = daily.marketSession;
    if (!session || session.state !== 'open' || session.scope !== 'regular') {
      return { ...unsupported('session-not-open'), detail: session ? `${session.state}/${session.scope}` : 'missing' };
    }
    if (daily.lastConfirmedTime == null) return unsupported('confirmed-missing');
    const confirmed = indexOf(daily, daily.lastConfirmedTime);
    if (confirmed < 0) return unsupported('confirmed-missing');
    if (confirmed < 19) return unsupported('history-short');
    const frame = daily.candles;
    // 정렬·중복 검사: 순서가 어긋난 이력으로 고점을 만들지 않는다.
    for (let i = 1; i < frame.length; i += 1) {
      if (!(String(frame[i - 1].time) < String(frame[i].time))) return unsupported('basis-meta-invalid');
    }
    const basisTime = frame[confirmed].time;
    const previousSessionDate = frame[confirmed - 1].time;
    if (!(String(basisTime) < String(session.sessionDate))) return { ...unsupported('basis-date-mismatch'), detail: 'not-previous-session' };
    const meta = x.meta === undefined ? daily.dailyBasisMeta : x.meta;
    if (!meta || meta.version !== 1) return unsupported('basis-meta-missing');
    // 서버 메타는 "자료 기준일"(마지막 봉)과 그 직전 봉을 가리킨다. 진행봉 유무와 무관하게
    // 같은 페이로드에 붙은 메타인지 먼저 확인하고, 화면에 쓰는 기준 전일은 확정봉 기준으로 따로 센다.
    const last = frame[frame.length - 1].time;
    if (meta.basisTime != null && !exact(meta.basisTime, last)) {
      return { ...unsupported('basis-meta-invalid'), detail: 'basis-time' };
    }
    if (meta.previousSessionDate != null && frame.length >= 2 && !exact(meta.previousSessionDate, frame[frame.length - 2].time)) {
      return { ...unsupported('basis-meta-invalid'), detail: 'previous-session-date' };
    }
    const adjustment = meta.adjustment || {};
    const factor = Number(adjustment.basisFactor);
    if (!FINITE(factor) || factor <= 0 || Math.abs(factor - 1) > 1e-9) {
      return { ...unsupported('scale-unverified'), detail: 'adjustment-factor' };
    }
    if (Array.isArray(adjustment.actionsSince) && adjustment.actionsSince.length) {
      return { ...unsupported('scale-unverified'), detail: 'corporate-action' };
    }
    if (meta.priceScaleVerified !== true) return { ...unsupported('scale-unverified'), detail: 'meta-flag' };

    // 20봉 고점은 "다음 거래일 관찰용"이다. c 를 포함한 20개(c-19..c)이며,
    // 기존 state[c].don_hi(c 제외)나 오늘 진행봉 고점을 쓰지 않는다.
    let high20 = -Infinity, low10 = Infinity;
    for (let i = confirmed - 19; i <= confirmed; i += 1) {
      const high = frame[i].high, low = frame[i].low;
      if (!POSITIVE(high) || !POSITIVE(low)) return unsupported('basis-meta-invalid');
      if (high > high20) high20 = high;
      if (i >= confirmed - 9 && low < low10) low10 = low;
    }
    const state = (daily.state || [])[confirmed] || {};
    const point = (arr) => { const hit = byTime(arr, basisTime); return hit ? Number(hit.value) : NaN; };
    const sma20 = point(daily.lines ? daily.lines.sma20 : []);
    const sma60 = point(daily.lines ? daily.lines.sma60 : []);
    const atr = Number(state.atr14), volRatio = Number(state.vol_ratio);
    if (!POSITIVE(atr) || !FINITE(sma20) || !FINITE(sma60) || !FINITE(volRatio)) {
      return unsupported('basis-meta-invalid');
    }
    const rawF = ['entry', 'exit', 'none', 'missing'].includes(state.sigF) ? state.sigF
      : (Array.isArray(daily.marks && daily.marks.F) ? (byTime(daily.marks.F, basisTime) ? byTime(daily.marks.F, basisTime).side : 'none') : 'missing');
    if (rawF === 'missing') return unsupported('basis-meta-invalid');

    // 기존 신호의 원점·상한은 EntryModel 이 계산한 값을 그대로 읽는다.
    const entry = resolveEntryModel(x.entryModel);
    if (!entry) return unsupported('entry-model-missing');
    const maxAtr = Number.isFinite(x.maxAtr) ? x.maxAtr : 0.5;
    // 타이밍 게이트를 통과한 것처럼 꾸미지 않는다. 구조 필드(matched·anchor·상한)만 읽는다.
    const evaluated = entry.evaluate({ frame: daily, index: confirmed, selected: ['F'], mode: 'all', maxAtr,
      timing: { judgmentReady: false, judgmentMode: 'blocked', message: '' }, historical: false });
    const matched = evaluated.matched === true;
    const signalAge = FINITE(evaluated.signalAge) ? evaluated.signalAge : null;
    const hasSignal = matched && rawF === 'entry' && signalAge !== null && signalAge >= 0 && signalAge <= 3 &&
      POSITIVE(evaluated.chaseLimit) && POSITIVE(evaluated.referencePrice);
    const basis = {
      symbol: x.symbol,
      basisTime,
      previousSessionDate,
      sessionDate: session.sessionDate,
      confirmedIndex: confirmed,
      high20Next: round(high20, 6),
      low10Next: round(low10, 6),
      sma20AtBasis: round(sma20, 6),
      sma60AtBasis: round(sma60, 6),
      atrAtBasis: round(atr, 6),
      volRatioAtBasis: round(volRatio, 6),
      closeAtBasis: round(frame[confirmed].close, 6),
      rawFAtBasis: rawF,
      trendOkAtBasis: sma20 > sma60,
      volumeOkAtBasis: volRatio > 1,
      breakoutWidthOkAtBasis: round((frame[confirmed].close - (state.don_hi == null ? NaN : state.don_hi)) / atr, 6),
      maxAtr,
      signal: hasSignal ? {
        anchorTime: evaluated.anchorTime,
        signalAge,
        referencePrice: evaluated.referencePrice,
        chaseLimit: evaluated.chaseLimit,
        referenceType: evaluated.referenceType,
      } : null,
      // 같은 자료·설정에서 틱마다 동일해야 한다. 이 값이 바뀌면 기준이 교체된 것이다.
      signature: null,
    };
    basis.signature = [x.symbol, basisTime, previousSessionDate, basis.high20Next, basis.low10Next,
      basis.closeAtBasis, basis.sma20AtBasis, basis.sma60AtBasis, basis.atrAtBasis, basis.volRatioAtBasis, basis.rawFAtBasis,
      maxAtr, basis.signal ? basis.signal.anchorTime : 'no-signal',
      basis.signal ? round(basis.signal.chaseLimit, 6) : 'no-limit'].join('|');
    return { ok: true, basis };
  }

  function tradeEligible(quote, ctx, now) {
    if (!quote || !ctx) return false;
    if (quote.symbol !== ctx.symbol) return false;
    if (quote.kind !== 'trade' || quote.cached === true) return false;
    if (quote.connection !== 'subscribed' || quote.enabled !== true) return false;
    if (ctx.autoRefresh !== true || ctx.hidden === true) return false;
    if (quote.generation != null && ctx.generation != null && quote.generation !== ctx.generation) return false;
    const stamp = typeof quote.timestamp === 'string' ? Date.parse(quote.timestamp) : NaN;
    const age = now - stamp;
    return Number.isFinite(age) && age >= 0 && age < 15000 && POSITIVE(quote.price);
  }

  /*
   * 관찰 결과. kind: unsupported | paused | no-basis | no-trade | observed
   * 관찰에는 candidate/진입/매수 같은 필드를 만들지 않는다.
   */
  function observe(input) {
    const x = input || {};
    const ctx = x.ctx || {};
    const now = x.now;
    const base = { kind: 'unsupported', reason: null, summary: '', price: null, tradeTime: null,
      basis: null, checks: [], limit: null, signal: null, position: null,
      aboveHigh: null, aboveLimit: null, widthOk: null };
    if (ctx.selectedAsOf != null || ctx.tf !== 'D') return { ...base, reason: 'unsupported-context' };
    if (ctx.symbolSupported === false) return { ...base, reason: 'unsupported-symbol' };
    const built = x.built;
    if (!built || built.ok !== true) {
      return { ...base, kind: 'no-basis', reason: (built && built.reason) || 'no-basis',
        summary: '가격 관찰 보류 · 확정 기준 확인 중' };
    }
    const basis = built.basis;
    if (ctx.autoRefresh !== true || ctx.hidden === true) {
      return { ...base, kind: 'paused', reason: 'paused', basis, summary: '가격 관찰 일시정지' };
    }
    if (ctx.symbol !== basis.symbol) return { ...base, kind: 'no-trade', reason: 'symbol-mismatch', basis };
    const quote = x.quote;
    if (!tradeEligible(quote, ctx, now)) {
      const hasTrade = !!quote && quote.symbol === basis.symbol && quote.kind === 'trade';
      return { ...base, kind: 'no-trade', reason: hasTrade ? 'stale-trade' : 'missing-trade', basis,
        summary: hasTrade ? '새 체결 대기 · 관찰 중지' : '체결 확인 대기' };
    }
    const price = quote.price;
    const high = basis.high20Next, atr = basis.atrAtBasis;
    const aboveHigh = price > high;
    const position = price === high ? 'equal' : aboveHigh ? 'above' : 'below';
    const width = atr > 0 ? (price - high) / atr : null;
    const widthOk = width !== null && width > 0.1;
    const limit = basis.signal ? basis.signal.chaseLimit : null;
    const aboveLimit = FINITE(limit) && POSITIVE(limit) ? price > limit : null;
    const checks = [
      { id: 'above-high', label: '직전 20일 고점', operator: '>', observed: price, reference: high,
        met: aboveHigh, position },
      { id: 'breakout-width', label: '돌파 폭 0.1 ATR 초과', operator: '>', observed: width,
        reference: 0.1, met: widthOk, unit: 'atr' },
      { id: 'above-prior-limit', label: '직전 F 신호 상한 이내', operator: '>', observed: price,
        reference: limit, met: aboveLimit === true ? false : aboveLimit === false ? true : null, unit: 'limit' },
      { id: 'trend-at-basis', label: '직전 확정봉 20·60일 평균 배열', operator: '>', observed: basis.sma20AtBasis,
        reference: basis.sma60AtBasis, met: basis.trendOkAtBasis, basisOnly: true },
      { id: 'volume-at-basis', label: '직전 확정봉 거래량 비율', operator: '>', observed: basis.volRatioAtBasis,
        reference: 1, met: basis.volumeOkAtBasis, unit: 'ratio', basisOnly: true },
    ];
    let summary;
    if (aboveLimit === true) summary = '가격만 관찰 · 직전 F 신호 상한 초과';
    else if (position === 'above') summary = widthOk ? '가격만 관찰 · 직전 20일 고점 위'
      : '가격만 관찰 · 직전 20일 고점 위 · 돌파 폭 0.1 ATR 미만';
    else if (position === 'equal') summary = '가격만 관찰 · 직전 20일 고점과 같음';
    else summary = '가격만 관찰 · 직전 20일 고점 아래';
    return { ...base, kind: 'observed', reason: null, summary, price, tradeTime: quote.timestamp,
      basis, checks, limit, signal: basis.signal ? { ...basis.signal } : null, position,
      aboveHigh, aboveLimit, widthOk };
  }

  return { buildBasis, observe, isStock, tradeEligible };
});
