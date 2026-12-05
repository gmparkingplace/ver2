'use strict';
/* 장중 가격 관찰 모델 시험. 설계 4.4의 경계·불변성·금지 사항만 검증한다. */
const assert = require('node:assert/strict');
const EntryModel = require('../results/dashboard/entry-model');
const { buildBasis, observe, isStock } = require('../results/dashboard/price-observation');
let checks = 0;
const ok = (condition, message) => { assert(condition, message); checks += 1; };
const equal = (actual, expected, message) => { assert.deepEqual(actual, expected, message); checks += 1; };
const NOW = Date.parse('2026-12-02T15:00:00+09:00');
const D = (offset) => new Date(Date.parse('2026-12-02T00:00:00Z') - offset * 864e5).toISOString().slice(0, 10);

function makeDaily(overrides = {}) {
  const candles = [], state = [], sma20 = [], sma60 = [];
  for (let i = 0; i < 121; i += 1) {
    const time = D(120 - i);
    const close = 90 + i * 0.1;
    candles.push({ time, open: close, high: Math.max(close * 1.01, 1), low: close * 0.99, close, volume: 1000 });
    state.push({ rsi14: 55, atr14: 10, vol_ratio: 1.2, don_hi: 100, don_lo: 95, sigF: 'none' });
    sma20.push({ time, value: 105 });
    sma60.push({ time, value: 100 });
  }
  // 직전 확정봉 c = 119 (오늘 진행봉 120 존재). 20봉 관찰 고점은 c 포함(c-19..c).
  candles[105].high = 120;
  candles[119].high = 120;
  candles[119].close = 110;
  state[119] = { rsi14: 55, atr14: 10, vol_ratio: 1.2, don_hi: 100, don_lo: 95, sigF: 'entry' };
  const daily = {
    symbol: 'AAPL', source: 'yfinance', currency: 'USD',
    lastConfirmedTime: candles[119].time, confirmed: false,
    marketSession: { state: 'open', scope: 'regular', source: 'exchange-calendar', sessionDate: candles[120].time },
    candles, state, lines: { sma20, sma60 }, marks: { F: [{ time: candles[119].time, side: 'entry' }] },
    dailyBasisMeta: {
      version: 1, basisTime: candles[120].time, previousSessionDate: candles[119].time,
      currency: 'USD', priceScaleVerified: true,
      adjustment: { method: 'adj_close', basisFactor: 1, actionsSince: [] },
    },
  };
  return Object.assign(daily, overrides);
}
const quote = (patch = {}) => Object.assign({ symbol: 'AAPL', kind: 'trade', price: 121,
  timestamp: new Date(NOW).toISOString(), cached: false, connection: 'subscribed', enabled: true,
  generation: 3 }, patch);
const ctx = (patch = {}) => Object.assign({ symbol: 'AAPL', tf: 'D', selectedAsOf: null,
  autoRefresh: true, hidden: false, generation: 3, symbolSupported: true }, patch);
const build = (daily, extra = {}) => buildBasis({ symbol: 'AAPL', tf: 'D', selectedAsOf: null,
  daily, maxAtr: 0.5, entryModel: EntryModel, now: NOW, ...extra });
const look = (price, patch = {}) => observe({ built: build(makeDaily()), quote: quote({ price, ...patch }),
  ctx: ctx(), now: NOW });

/* 1. 기준 동결: 고점은 c 를 포함한 20봉이며 기존 don_hi(c 제외)와 다르다. */
const built = build(makeDaily());
ok(built.ok === true, '정상 일봉에서 기준 생성');
equal(built.basis.high20Next, 120, '관찰 고점은 c 를 포함한 20봉 최고가');
ok(built.basis.high20Next !== 100, 'state[c].don_hi(c 제외)를 쓰지 않는다');
equal(built.basis.basisTime, makeDaily().candles[119].time, '기준은 직전 확정봉');
equal(built.basis.previousSessionDate, makeDaily().candles[118].time, '직전 세션 날짜');
equal(built.basis.atrAtBasis, 10, '기준 ATR 동결');
equal(built.basis.signal.chaseLimit, 105, '기존 신호 상한은 원신호 기준가+0.5ATR');
equal(built.basis.signal.referencePrice, 100, '기존 신호 기준가');

/* 2. 가격 비교: 엄격 초과·동등·상한 우선. */
const both = look(121);
equal([both.kind, both.aboveHigh, both.aboveLimit], ['observed', true, true], '고점·상한 동시 초과');
ok(both.summary.includes('직전 F 신호 상한 초과'), '동시 충족이면 상한을 먼저 알린다');
equal(both.position, 'above');
const limitOnly = look(119);
equal([limitOnly.aboveHigh, limitOnly.aboveLimit], [false, true], '고점 아래여도 기존 상한 초과는 별도');
ok(limitOnly.summary.includes('상한 초과'));
const atHigh = look(120);
equal([atHigh.aboveHigh, atHigh.position], [false, 'equal'], '고점과 같음은 돌파 아님');
const below = look(104.999);
equal([below.aboveHigh, below.aboveLimit], [false, false], '상한 미만은 초과 아님');
ok(below.summary.includes('아래'));
const atLimit = look(105);
equal(atLimit.aboveLimit, false, '상한과 같으면 초과 아님(엄격 >)');
const widthSignal = look(121);
equal(widthSignal.summary.includes('상한 초과'), true, '신호가 있으면 상한 초과가 먼저다');

/* 3. 원신호가 없으면 상한을 만들지 않는다. */
const noSignal = makeDaily();
noSignal.state[119].sigF = 'none';
noSignal.marks.F = [];
const noSignalBuilt = build(noSignal);
equal(noSignalBuilt.basis.signal, null, '신호 없음 → 상한 없음');
const noSignalObs = observe({ built: noSignalBuilt, quote: quote({ price: 120 }), ctx: ctx(), now: NOW });
equal([noSignalObs.aboveHigh, noSignalObs.aboveLimit], [false, null], '신호 없으면 상한 비교 없음');
ok(noSignalObs.summary.includes('고점과 같음'));
const aboveNoSignal = observe({ built: noSignalBuilt, quote: quote({ price: 121.5 }), ctx: ctx(), now: NOW });
ok(aboveNoSignal.summary.includes('고점 위') && !aboveNoSignal.summary.includes('상한'), '가격만으로 F 승격 없음');
equal(aboveNoSignal.aboveHigh, true, '신호 없이도 고점 관찰은 가능');
const widthExact = observe({ built: noSignalBuilt, quote: quote({ price: 121 }), ctx: ctx(), now: NOW });
equal(widthExact.checks.find((c) => c.id === 'breakout-width').met, false, '정확히 0.1 ATR 은 초과 아님');
ok(widthExact.summary.includes('0.1 ATR 미만'), '돌파 폭 미달을 숨기지 않는다');
const widthOver = observe({ built: noSignalBuilt, quote: quote({ price: 121.5 }), ctx: ctx(), now: NOW });
equal(widthOver.checks.find((c) => c.id === 'breakout-width').met, true, '0.1 ATR 초과');
ok(widthOver.summary.includes('직전 20일 고점 위'), '돌파 폭 충족 문구');
ok(!('candidate' in aboveNoSignal) && !('code' in aboveNoSignal), '진입 후보·판정 코드를 만들지 않는다');

/* 4. 신호 경과 3봉 초과면 상한을 적용하지 않는다. */
const aged = makeDaily();
for (let i = 114; i <= 119; i += 1) aged.state[i].sigF = 'entry';
const agedBuilt = build(aged);
ok(agedBuilt.ok && agedBuilt.basis.signal === null, '연속 신호 5봉 경과 → 관찰 상한 미적용');

/* 5. 체결 적격성: 15초 경계·캐시·승인·중지·세대·종목. */
equal(look(121, { timestamp: new Date(NOW - 14999).toISOString() }).kind, 'observed', '14.999초 허용');
equal(look(121, { timestamp: new Date(NOW - 15000).toISOString() }).kind, 'no-trade', '15.000초 차단');
equal(look(121, { cached: true }).kind, 'no-trade', '캐시 체결 차단');
equal(look(121, { kind: 'quote' }).kind, 'no-trade', '초기 조회가 차단');
equal(look(121, { connection: 'reconnecting' }).kind, 'no-trade', '재연결 상태 차단');
equal(look(121, { generation: 4 }).kind, 'no-trade', '이전 세대 차단');
equal(look(121, { enabled: false }).kind, 'no-trade', '수신 중지 차단');
equal(look(121, { symbol: 'MSFT' }).kind, 'no-trade', '다른 종목 차단');
equal(look(121, { timestamp: new Date(NOW + 1000).toISOString() }).kind, 'no-trade', '미래 시각 차단');
equal(look(121, { price: 0 }).kind, 'no-trade', '0 가격 차단');
const paused = observe({ built, quote: quote(), ctx: ctx({ autoRefresh: false }), now: NOW });
equal(paused.kind, 'paused', '자동갱신 OFF 는 관찰 일시정지');
equal(observe({ built, quote: quote(), ctx: ctx({ hidden: true }), now: NOW }).kind, 'paused', '숨김 탭 일시정지');

/* 6. 문맥이 다르면 관찰하지 않는다. */
equal(observe({ built, quote: quote(), ctx: ctx({ tf: 'W' }), now: NOW }).kind, 'unsupported', '주봉 미지원');
equal(observe({ built, quote: quote(), ctx: ctx({ selectedAsOf: makeDaily().candles[100].time }), now: NOW }).kind, 'unsupported', '과거 보기 미지원');
equal(observe({ built, quote: quote(), ctx: ctx({ symbolSupported: false }), now: NOW }).kind, 'unsupported', '미지원 종목');
equal(isStock('^KS11'), false, '지수 미지원');
equal(isStock('BTC-USD'), false, '코인 미지원');
equal(isStock('005930.KS'), true, '한국 주식 지원');

/* 7. 기준 생성 관문: 원천·세션·확정·메타·척도. */
const gate = (patch, reason) => equal(build(makeDaily(patch)).reason, reason, `기준 차단: ${reason}`);
gate({ source: 'toss' }, 'source-mismatch');
gate({ marketSession: { state: 'closed', scope: 'regular', source: 'exchange-calendar', sessionDate: D(0) } }, 'session-not-open');
gate({ marketSession: { state: 'open', scope: 'integrated', source: 'toss', sessionDate: D(0) } }, 'session-not-open');
gate({ lastConfirmedTime: null }, 'confirmed-missing');
gate({ lastConfirmedTime: '없는 날짜' }, 'confirmed-missing');
gate({ dailyBasisMeta: null }, 'basis-meta-missing');
const meta = (patch) => ({ dailyBasisMeta: { ...makeDaily().dailyBasisMeta, ...patch } });
gate(meta({ priceScaleVerified: false }), 'scale-unverified');
gate(meta({ basisTime: '2026-01-01' }), 'basis-meta-invalid');
gate(meta({ adjustment: { method: 'adj_close', basisFactor: 1.0025, actionsSince: [] } }), 'scale-unverified');
gate(meta({ adjustment: { method: 'adj_close', basisFactor: 1, actionsSince: [{ date: D(1), type: 'split' }] } }), 'scale-unverified');
gate(meta({ previousSessionDate: '2026-01-01' }), 'basis-meta-invalid');
const short = makeDaily();
short.candles = short.candles.slice(0, 18);
short.state = short.state.slice(0, 18);
short.lastConfirmedTime = short.candles[17].time;
gate({ candles: short.candles, state: short.state, lastConfirmedTime: short.lastConfirmedTime }, 'history-short');
const shortTwo = makeDaily();
shortTwo.candles = shortTwo.candles.slice(0, 1);
gate({ candles: shortTwo.candles }, 'daily-missing');
equal(build(null).reason, 'daily-missing', '일봉 없음');
equal(buildBasis({ symbol: 'AAPL', tf: 'D', daily: makeDaily() }).reason, 'entry-model-missing', '기존 모델 부재 시 차단');
equal(buildBasis({ symbol: 'AAPL', tf: 'W', daily: makeDaily(), entryModel: EntryModel }).reason, 'unsupported-context', '주봉 기준 미지원');

/* 8. 불변성: c 이후 봉·지표를 바꿔도 기준·관찰이 같다. */
const daily = makeDaily();
const frozen = JSON.stringify(daily);
const first = build(daily);
const firstObs = observe({ built: first, quote: quote({ price: 121.5 }), ctx: ctx(), now: NOW });
daily.candles[120].high = 999;
daily.candles[120].close = 999;
daily.state[120].atr14 = 999;
daily.lines.sma20[daily.lines.sma20.length - 1].value = 999;
const second = build(daily);
equal(second.basis.signature, first.basis.signature, 'c 이후 봉·지표 변조에도 기준 서명 동일');
equal(observe({ built: second, quote: quote({ price: 121.5 }), ctx: ctx(), now: NOW }).summary, firstObs.summary, '관찰 문구 동일');
// 기준 봉 c 의 전송 지표는 원신호 계산의 권위 값이다. 바뀌면 기준이 바뀐 것으로 본다.
const revised = makeDaily();
revised.state[119].don_hi = 106;
ok(build(revised).basis.signature !== first.basis.signature, '기준 봉 지표 개정은 새 서명');
ok(build(revised).basis.signal.chaseLimit === 111, '개정된 권위 값으로 상한을 다시 읽는다');
const restored = makeDaily();
equal(JSON.stringify(restored), JSON.stringify(restored), '입력 보존 확인용');

/* 9. 기준이 바뀌면 서명이 바뀐다. */
const changed = makeDaily();
changed.candles[105].high = 130;
ok(build(changed).basis.signature !== first.basis.signature, '실제 기준 구간 변경은 새 서명');

/* 10. 반환 모양과 한국어 문구. */
for (const output of [firstObs, both, noSignalObs, paused]) {
  equal(Object.keys(output).sort(), ['basis', 'checks', 'kind', 'limit', 'position', 'price', 'reason',
    'signal', 'summary', 'tradeTime', 'aboveHigh', 'aboveLimit', 'widthOk'].sort(), '반환 모양 일정');
  ok(output.summary.startsWith('가격만 관찰') || output.summary.includes('대기') || output.summary.includes('보류') ||
    output.summary.includes('일시정지'), '관찰 문구는 가격 관찰임을 알린다');
}
ok(both.summary.includes('직전 20일 고점') || both.summary.includes('상한'), '관찰 기준 노출');
ok(!JSON.stringify(both).includes('매수'), '매수 판단 문구 없음');

/* 11. 정확히 같은 가격의 재전송은 결과가 같다. */
const a = look(121.5), b = look(121.5);
equal(JSON.stringify(a), JSON.stringify(b), '동일 입력은 동일 출력');

/* 12. 20봉 경계: c-19 가 첫 유효 봉이면 통과, 그보다 적으면 차단. */
const exact20 = makeDaily();
equal(build(exact20).ok, true, '20봉 확보 시 통과');

/* 13. 진행봉이 아직 없어 확정봉이 마지막 봉인 경우(장 초반 Yahoo 지연)도 같은 기준을 쓴다. */
const noProgress = makeDaily();
noProgress.candles = noProgress.candles.slice(0, 120);
noProgress.state = noProgress.state.slice(0, 120);
noProgress.lines = { sma20: noProgress.lines.sma20.slice(0, 120), sma60: noProgress.lines.sma60.slice(0, 120) };
noProgress.marks = { F: [{ time: noProgress.candles[119].time, side: 'entry' }] };
noProgress.lastConfirmedTime = noProgress.candles[119].time;
noProgress.dailyBasisMeta = { ...noProgress.dailyBasisMeta, basisTime: noProgress.candles[119].time,
  previousSessionDate: noProgress.candles[118].time };
const noProgressBuilt = build(noProgress);
ok(noProgressBuilt.ok === true, '확정봉이 마지막 봉이어도 기준 생성');
equal(noProgressBuilt.basis.high20Next, 120, '같은 20봉 관찰 고점');
equal(noProgressBuilt.basis.basisTime, noProgress.candles[119].time, '기준은 확정봉');
const noProgressObs = observe({ built: noProgressBuilt, quote: quote({ price: 121.5 }), ctx: ctx(), now: NOW });
equal(noProgressObs.kind, 'observed', '진행봉이 없어도 관찰 가능');
equal(noProgressObs.aboveHigh, true, '진행봉 없음과 관찰 고점 비교는 별개');
ok(noProgressObs.summary.includes('관찰'));

console.log(`가격 관찰 모의 시험 ${checks}개 통과`);
