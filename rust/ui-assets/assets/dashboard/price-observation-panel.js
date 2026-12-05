/*
 * "가격만 관찰" 화면 어댑터. 설계: docs/design-live-glass-20261202/Design.md 3.2, Architecture.md 4.4
 *
 * - 모델(price-observation.js)이 만든 값만 표시한다. 판단 카드·차트·표식·관심목록을 바꾸지 않는다.
 * - 이 파일은 DOM 갱신만 한다. 네트워크 요청·봉 재조회·원천 변경을 하지 않는다.
 * - 표시 슬롯은 workspace-refresh.js 가 만든 #priceObservationLine 과
 *   상세 창의 #basisObservation / #basisObservationBody 를 사용한다(없으면 조용히 건너뛴다).
 */
(function () {
  'use strict';
  const REASON_TEXT = {
    'unsupported-context': '최신 일봉 보기에서만 가격을 관찰해요',
    'unsupported-symbol': '이 종목은 가격 관찰 대상이 아니에요',
    'daily-missing': '일봉 확정 자료 확인 중',
    'source-mismatch': 'Yahoo 일봉 확정 기준 확인 중',
    'session-not-open': '정규장 밖 · 가격 관찰 중지',
    'confirmed-missing': '확정 일봉 확인 중',
    'history-short': '20봉 이력이 부족해요',
    'basis-meta-missing': '가격 기준 확인 중',
    'basis-meta-invalid': '가격 기준 정합성 확인 필요',
    'scale-unverified': '가격 기준이 확인되지 않아 비교를 보류해요',
    'basis-date-mismatch': '기준 거래일 확인 필요',
    'entry-model-missing': '판단 모듈 확인 필요',
    'missing-trade': '새 체결 대기',
    'stale-trade': '새 체결 대기 · 관찰 중지',
    'symbol-mismatch': '같은 종목 체결 확인 중',
    paused: '자동갱신 OFF 또는 숨김 · 관찰 일시정지',
  };
  const SIGNAL_TEXT = (signal) => signal
    ? `직전 F 신호 ${signal.anchorTime} · ${signal.signalAge}봉 경과 · 상한 ${signal.chaseLimit}` : '직전 F 신호 없음';
  const fmt = (value, digits) => (Number.isFinite(value) ? Number(value).toFixed(digits) : '—');
  // 가격은 앱의 기존 표기 규칙(fmtP)을 따른다. 없으면 4자리 고정으로 안전하게 표시한다.
  const fmtPrice = (value) => {
    if (!Number.isFinite(value)) return '—';
    if (typeof fmtP === 'function') { try { return fmtP(value); } catch (_) {} }
    return Number(value).toFixed(4);
  };
  const stampText = (value) => {
    if (value == null || value === '') return '—';
    const stamp = new Date(value);
    if (!Number.isFinite(stamp.getTime())) return String(value);
    return stamp.toLocaleString('ko-KR', { hour12: false });
  };

  const state = () => (typeof S !== 'undefined' ? S : null);
  // chart-first.html 의 curSym 은 top-level const 라서 window 속성이 아니다.
  // 같은 전역 렉시컬 환경에서 직접 참조해야 하며, 없으면 null 로 둔다.
  const dailyOf = () => (typeof curSym === 'function' ? curSym() : null);
  const quoteOf = () => (typeof window.__tossQuote === 'function' ? window.__tossQuote() : null);

  function context() {
    const s = state();
    if (!s) return null;
    const selected = Array.isArray(s.entryStrategies) ? s.entryStrategies : ['F'];
    if (s.tf !== 'D' || s.selectedAsOf || s.screenerReview) return null;
    if ((s.entryFamily || 'legacy') !== 'legacy') return null;
    if (selected.length !== 1 || selected[0] !== 'F') return null;
    const quote = quoteOf();
    return {
      symbol: s.symbol, tf: s.tf, selectedAsOf: s.selectedAsOf || null,
      daily: dailyOf(), quote,
      maxAtr: Number.isFinite(s.entryMaxAtr) ? s.entryMaxAtr : 0.5,
      autoRefresh: s.autoRef === true, hidden: document.hidden,
      generation: quote && quote.generation != null ? quote.generation : null,
      symbolSupported: window.PriceObservation ? window.PriceObservation.isStock(s.symbol) : false,
      entryModel: typeof window.EntryModel !== 'undefined' ? window.EntryModel : null,
    };
  }

  function observeNow() {
    const ctx = context();
    if (!ctx || !window.PriceObservation) return null;
    const built = window.PriceObservation.buildBasis(ctx);
    const observation = window.PriceObservation.observe({ built, quote: ctx.quote, ctx, now: Date.now() });
    return { built, observation, ctx };
  }

  function lineText(model) {
    if (!model) return '';
    const observation = model.observation;
    if (!observation) return '';
    if (observation.kind === 'observed') return observation.summary;
    if (observation.kind === 'unsupported') return REASON_TEXT[observation.reason] || '가격 관찰 대상 아님';
    const reason = REASON_TEXT[observation.reason] || '관찰 보류';
    return `가격 관찰 보류 · ${reason}`;
  }

  function renderLine(model) {
    const el = document.getElementById('priceObservationLine');
    if (!el) return;
    const unsupported = !model || !model.observation || model.observation.kind === 'unsupported';
    if (unsupported) {
      el.hidden = true;
      el.textContent = '';
      delete el.dataset.state;
      return;
    }
    const observation = model.observation;
    el.hidden = false;
    el.textContent = lineText(model);
    el.title = observation.kind === 'observed'
      ? `${observation.summary}\n체결 ${observation.tradeTime || '—'} · 기준 ${model.built.basis ? model.built.basis.basisTime : '—'}`
      : lineText(model);
    el.dataset.state = observation.kind === 'observed' ? (observation.aboveLimit ? 'limit' : 'observed')
      : observation.kind === 'paused' ? 'paused' : 'waiting';
    el.dataset.basis = model.built && model.built.basis ? model.built.basis.basisTime : '';
  }

  function rows(model) {
    const out = [];
    const push = (key, value) => out.push([key, value]);
    if (!model) {
      push('관찰 상태', '최신 일봉 · 추세추종 · F 단독에서만 표시해요');
      push('주의', '이 관찰은 기존 전략 판단과 별개이며 매수·매도 판단을 대신하지 않아요.');
      return out;
    }
    const { built, observation, ctx } = model;
    const basis = built && built.basis;
    if (!built || built.ok !== true) {
      push('관찰 상태', lineText(model));
      push('차단 사유', built ? (REASON_TEXT[built.reason] || built.reason) : '자료 없음');
      if (built && built.detail) push('세부', built.detail);
      push('원천', 'Yahoo 일봉(확정) · 토스 체결(가격)');
      push('주의', '이 관찰은 기존 전략 판단과 별개예요. 매수·매도 판단을 대신하지 않아요.');
      return out;
    }
    push('기준 거래일', `${basis.basisTime} (그 전 거래일 ${basis.previousSessionDate})`);
    push('직전 20일 고점(기준 봉 포함)', fmtPrice(basis.high20Next));
    push('직전 확정봉 종가', fmtPrice(basis.closeAtBasis));
    push('기존 F 신호', SIGNAL_TEXT(basis.signal));
    push('ATR·배수', `${fmt(basis.atrAtBasis, 4)} · ${basis.maxAtr}`);
    push('직전 확정봉 상태', `20일선 ${fmt(basis.sma20AtBasis, 4)} · 60일선 ${fmt(basis.sma60AtBasis, 4)} · 거래량 비율 ${fmt(basis.volRatioAtBasis, 3)}`);
    push('관찰', lineText(model));
    if (observation && observation.price != null) push('관찰 가격', `${fmtPrice(observation.price)} · ${stampText(observation.tradeTime)}`);
    if (observation && observation.limit != null) push('상한 판정', observation.aboveLimit ? '상한 초과' : '상한 이내');
    if (observation && Array.isArray(observation.checks)) {
      for (const check of observation.checks) {
        if (check.met == null) continue;
        // 비율(ATR 배수·거래량 비율)은 가격 통화로 표시하지 않는다.
        const numeric = check.unit === 'atr' || check.unit === 'ratio';
        const observed = numeric ? fmt(check.observed, 3) : fmtPrice(check.observed);
        const reference = numeric ? fmt(check.reference, 3) : fmtPrice(check.reference);
        push(check.label, `${check.met ? '충족' : '미충족'} · 관찰값 ${observed} · 기준 ${reference}`);
      }
    }
    push('원천 분리', '가격은 토스 체결, 기준·지표·기존 판단은 Yahoo 일봉이에요. 체결을 봉·지표에 합산하지 않아요.');
    push('주의', '오늘 거래량과 종가는 아직 확정되지 않았어요. 이 관찰을 F 충족이나 진입 신호로 쓰지 않아요.');
    if (ctx && ctx.symbol) push('종목', ctx.symbol);
    return out;
  }

  function renderDetail(model) {
    const body = document.getElementById('basisObservationBody');
    if (!body) return;
    body.replaceChildren();
    const table = document.createElement('table');
    table.className = 'basisObservationTable';
    const tbody = document.createElement('tbody');
    for (const [key, value] of rows(model)) {
      const tr = document.createElement('tr');
      const th = document.createElement('th');
      th.scope = 'row';
      th.textContent = key;
      const td = document.createElement('td');
      td.textContent = value;
      tr.append(th, td);
      tbody.append(tr);
    }
    table.append(tbody);
    body.append(table);
  }

  let lastKey = null;
  function signatureOf(model) {
    if (!model) return 'none';
    const built = model.built, observation = model.observation;
    const basis = built && built.ok === true ? built.basis.signature : `block:${built ? built.reason : 'no-build'}`;
    return [basis, observation ? observation.kind : 'none', observation ? observation.summary : '',
      observation ? observation.price : '', observation ? observation.tradeTime : ''].join('#');
  }
  function render() {
    let model = null;
    try { model = observeNow(); } catch (error) { model = null; }
    // 값이 그대로면 DOM 을 다시 만들지 않는다(초당 재계산·재렌더 비용 차단).
    const key = signatureOf(model);
    if (key === lastKey) return model;
    lastKey = key;
    renderLine(model);
    renderDetail(model);
    return model;
  }

  document.addEventListener('DOMContentLoaded', () => {
    // 기존 상단 갱신 훅과 같은 시점에 한 번 더 계산한다(봉 재조회 없음).
    if (typeof window.paintBasis === 'function') {
      const paint = window.paintBasis;
      window.paintBasis = function () {
        const result = paint.apply(this, arguments);
        render();
        return result;
      };
    }
    if (typeof window.__refreshHeader === 'function') {
      const refresh = window.__refreshHeader;
      window.__refreshHeader = function () {
        const result = refresh.apply(this, arguments);
        render();
        return result;
      };
    }
    setInterval(() => {
      if (document.hidden) return;
      if (typeof S !== 'undefined' && S.selectedAsOf) return;
      render();
    }, 1000);
    document.addEventListener('visibilitychange', render);
    render();
  });

  window.PriceObservationPanel = { render, current: () => { const model = observeNow(); return model ? model.observation : null; } };
})();
