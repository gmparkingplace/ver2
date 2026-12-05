'use strict';
const assert = require('node:assert/strict');
const {
  computeTrendGeometry,
  detectPriceActionSignals,
  computeRiskReward,
  analyzeLowerTimeframeLogs,
  evaluateLiveTouch,
  classifyGaps,
  evaluateBreakoutQuality,
  avoidRoundNumber,
  computeStructuralTrailingStop,
  analyzePolarityAndEndRun,
  computeExtensionFromSma50,
  computeRelativeStrength,
  computeAdrPct,
  computePositionSizing,
} = require('../results/dashboard/chart-signal-math');

let checks = 0;
const eq = (a, b, msg) => { assert.deepEqual(a, b, msg); checks++; };

// 1. 상승/하락 평행 추세 채널 판별
const makeBars = fn => Array.from({length: 40}, (_, i) => {
  const base = fn(i);
  const wave = Math.sin(i * 0.9) * 2;
  return {time: `2026-01-${String(i + 1).padStart(2, '0')}`, open: base + wave, high: base + wave + 2, low: base + wave - 2, close: base + wave + 0.5};
});

const upTrend = computeTrendGeometry(makeBars(i => 100 + i * 1.2), 39);
eq(upTrend.kind, 'channel', '상승 채널 유형');
eq(upTrend.dir, 'up', '상승 채널 방향');

const downTrend = computeTrendGeometry(makeBars(i => 200 - i * 1.5), 39);
eq(downTrend.kind, 'channel', '하락 채널 유형');
eq(downTrend.dir, 'down', '하락 채널 방향');

// 2. 거짓 돌파(Fakeout), 휩쏘(Whipsaw), 스프링(Spring), 풀백(Pullback)
const bars = Array.from({length: 30}, (_, i) => ({
  time: `2026-02-${String(i + 1).padStart(2, '0')}`,
  open: 100, high: 101, low: 99, close: 100,
}));
const state = Array.from({length: 30}, () => ({don_hi: 105, don_lo: 95, atr14: 2}));

// 거짓 돌파 (index 22): 고가 108 > 105, 종가 103 < 105, 긴 윗꼬리
bars[22] = {time: '2026-02-23', open: 102, high: 108, low: 101.5, close: 103};
// 돌파 (index 24) 후 휩쏘 (index 25)
bars[24] = {time: '2026-02-25', open: 103, high: 107, low: 102.5, close: 106.5};
bars[25] = {time: '2026-02-26', open: 106, high: 106.2, low: 103.5, close: 104};
// 거짓 이탈 스프링 (index 27): 저가 92 < 95, 종가 96.5 > 95
bars[27] = {time: '2026-02-28', open: 96, high: 97, low: 92, close: 96.5};

const pa = detectPriceActionSignals({symbol: 'TEST', tf: 'H4', candles: bars, state, lines: {}}, 28);
eq(pa.some(s => s.i === 22 && s.kind === 'fakeout'), true, '거짓 돌파 탐지');
eq(pa.some(s => s.i === 25 && s.kind === 'whipsaw'), true, '휩쏘 탐지');
eq(pa.some(s => s.i === 27 && s.kind === 'spring'), true, '거짓 이탈(반등) 탐지');

// 미래 봉 미참조: endIdx=24에서는 index 25 휩쏘가 나오면 안 됨
const paPast = detectPriceActionSignals({symbol: 'TEST', tf: 'H4', candles: bars, state, lines: {}}, 24);
eq(paPast.some(s => s.i > 24), false, '미래 봉 미참조');

// 3. 손익비(R:R) 계산
const rrGood = computeRiskReward(100, 95, 110);
eq(rrGood.rr, 2, '2.0R 계산');
eq(rrGood.grade, 'good', '1.5R 이상 good');
eq(computeRiskReward(100, 105, 110), null, '손절이 현재가 이상이면 null');
eq(computeRiskReward(100, 95, 98), null, '목표가가 현재가 이하이면 null');

// 4. 4H 하위봉(15m·1h) 선행 로그 분석
const m15Bars = [
  {time: 1700000000, open: 98, high: 99, low: 97, close: 98.5, volume: 100},
  {time: 1700000900, open: 98.5, high: 99.2, low: 98, close: 99, volume: 110},
  {time: 1700001800, open: 99, high: 99.5, low: 98.5, close: 99.2, volume: 105},
  {time: 1700002700, open: 99.2, high: 101.5, low: 99, close: 101, volume: 220}, // pre-breakout above 100
];
const h1Bars = [
  {time: 1699993200, open: 96, high: 97, low: 95, close: 96.5, volume: 400},
  {time: 1699996800, open: 96.5, high: 98, low: 93, close: 97.2, volume: 420}, // spring below 95
  {time: 1700000400, open: 97.2, high: 99.5, low: 97, close: 99, volume: 410},
];
const mtfRes = analyzeLowerTimeframeLogs({
  h1Frame: {candles: h1Bars},
  m15Frame: {candles: m15Bars},
  levels: {breakout: 100, invalidation: 95, support: 95},
});
eq(mtfRes.readiness, '4H 선행 돌파 포착', '15m 선행 돌파 상태');
eq(mtfRes.tone, 'ok', '선행 돌파 톤 ok');
eq(mtfRes.events.some(e => e.tf === '15m' && e.kind === 'pre-breakout'), true, '15m pre-breakout 로그 포함');
eq(mtfRes.events.some(e => e.tf === '1h' && e.kind === 'spring'), true, '1h spring 로그 포함');

// 5. 실시간 체결가 4H 기준선 도달 판별
eq(evaluateLiveTouch(100.5, {breakout: 100, invalidation: 95})?.kind, 'breakout-touch', '돌파선 도달');
eq(evaluateLiveTouch(94.8, {breakout: 100, invalidation: 95})?.kind, 'invalidation-touch', '무효화선 도달');
eq(evaluateLiveTouch(99.5, {breakout: 100, invalidation: 95})?.kind, 'breakout-near', '돌파선 직전 접근');
eq(evaluateLiveTouch(97.0, {breakout: 100, invalidation: 95}), null, '중간 구간은 null');

// 6. 샤바커 제2강: 일일 반전(One-Day Reversal) 바닥/천장 탐지
const revBars = [];
const revState = [];
for (let i = 0; i < 30; i++) {
  revBars.push({time: `2026-03-${String(i + 1).padStart(2, '0')}`, open: 100, high: 101, low: 99, close: 100, volume: 1000});
  revState.push({don_hi: 105, don_lo: 95, atr14: 2, vol_ratio: 1.0});
}
// 바닥 일일 반전: 신저가(94) + 거래량 2.2x + 당일 상단 마감(100.8)
revBars[24] = {time: '2026-03-25', open: 99, high: 101, low: 94, close: 100.8, volume: 2200};
revState[24] = {don_hi: 105, don_lo: 95, atr14: 2, vol_ratio: 2.2};
// 천장 일일 반전: 신고가(108) + 거래량 2.5x + 당일 하단 마감(100.2)
revBars[27] = {time: '2026-03-28', open: 102, high: 108, low: 100, close: 100.2, volume: 2500};
revState[27] = {don_hi: 105, don_lo: 95, atr14: 2, vol_ratio: 2.5};
const revPA = detectPriceActionSignals({candles: revBars, state: revState, lines: {}}, 29);
eq(revPA.some(s => s.i === 24 && s.kind === 'reversal-bottom'), true, '일일 반전(바닥) 탐지');
eq(revPA.some(s => s.i === 27 && s.kind === 'reversal-top'), true, '일일 반전(천장) 탐지');
// 미래 봉 미참조 확인
const revPast = detectPriceActionSignals({candles: revBars, state: revState, lines: {}}, 25);
eq(revPast.some(s => s.i === 27), false, '일일 반전 미래 봉 미참조');

// 7. 샤바커 제7강·제10강: 갭 4분류(돌파/지속/소진) + Half-Mast 측정 목표가
const gapBars = [];
const gapState = [];
for (let i = 0; i < 30; i++) {
  const base = 100;
  gapBars.push({time: `2026-04-${String(i + 1).padStart(2, '0')}`, open: base, high: base + 1, low: base - 1, close: base, volume: 1000});
  gapState.push({don_hi: 102, don_lo: 98, atr14: 2, vol_ratio: 1.0});
}
// index 15: 돌파 갭 (102 저항을 103.5~106으로 갭 돌파 + 거래량 1.8x)
gapBars[15] = {time: '2026-04-16', open: 104, high: 106, low: 103.5, close: 105.5, volume: 1800};
gapState[15] = {don_hi: 102, don_lo: 98, atr14: 2, vol_ratio: 1.8};
for (let i = 16; i <= 20; i++) {
  const b = 105 + (i - 15) * 1.2;
  gapBars[i] = {time: `2026-04-${String(i + 1).padStart(2, '0')}`, open: b, high: b + 1, low: b - 0.5, close: b + 0.8, volume: 1100};
  gapState[i] = {don_hi: 115, don_lo: 100, atr14: 2, vol_ratio: 1.1};
}
// index 21: 지속(측정) 갭 (이미 추세 진행 중 미충족 상승 갭)
gapBars[21] = {time: '2026-04-22', open: 114, high: 116, low: 113.5, close: 115.5, volume: 1400};
gapState[21] = {don_hi: 120, don_lo: 100, atr14: 2, vol_ratio: 1.4};
for (let i = 22; i < 30; i++) {
  gapBars[i] = {time: `2026-04-${String(i + 1).padStart(2, '0')}`, open: 116, high: 117, low: 115.5, close: 116.5, volume: 1000};
  gapState[i] = {don_hi: 120, don_lo: 105, atr14: 2, vol_ratio: 1.0};
}
const gaps = classifyGaps({candles: gapBars, state: gapState}, 25);
eq(gaps.some(g => g.i === 15 && g.kind === 'breakaway'), true, '돌파 갭 분류');
const runawayGap = gaps.find(g => g.i === 21 && g.kind === 'runaway');
eq(Boolean(runawayGap && runawayGap.measuredTarget > 120), true, '지속(측정) 갭 Half-Mast 목표가 계산');

// 8. 샤바커 돌파 품질(여유 폭·거래량 비대칭·거짓 움직임 해소)
const bqBreakaway = evaluateBreakoutQuality({candles: gapBars, state: gapState}, 15, {refPrice: 102, side: 'up', classifiedGaps: gaps});
eq(bqBreakaway.grade, 'breakaway', '돌파 갭 동반 시 breakaway 등급');
const bqDown = evaluateBreakoutQuality({
  candles: [{open: 100, high: 101, low: 99, close: 100}, {open: 99, high: 99.5, low: 96, close: 96.5}],
  state: [{atr14: 2, vol_ratio: 0.7}, {atr14: 2, vol_ratio: 0.7}],
}, 1, {refPrice: 98, side: 'down'});
eq(bqDown.grade, 'breakdown', '수평 지지선 하향 이탈은 거래량 미달이어도 유효(비대칭 규칙)');

// 9. 샤바커 제10강: 이틀 떨어짐(2-Day Away) 트레일링 스톱 + 라운드 넘버 회피
const rn = avoidRoundNumber(50.1, false);
eq(rn.adjusted, true, '라운드 넘버 $50 부근 보정');
eq(rn.price < 50, true, '라운드 넘버 아래로 배치');

const tsBars = [];
const tsState = [];
for (let i = 0; i < 15; i++) {
  tsBars.push({time: `2026-05-${String(i + 1).padStart(2, '0')}`, open: 100 + i, high: 102 + i, low: 99 + i, close: 101 + i, volume: 1000});
  tsState.push({atr14: 1.5, vol_ratio: 1.0});
}
// index 6에 스윙 저점(low=102, high=105), index 7~8이 low > 105 (이틀 떨어짐 충족)
tsBars[5] = {time: '2026-05-06', open: 105, high: 106, low: 104, close: 104.5, volume: 1000};
tsBars[6] = {time: '2026-05-07', open: 103, high: 105, low: 102, close: 104, volume: 1000};
tsBars[7] = {time: '2026-05-08', open: 106, high: 108, low: 105.5, close: 107.5, volume: 1000};
tsBars[8] = {time: '2026-05-09', open: 107.5, high: 109, low: 106, close: 108.5, volume: 1000};
const tsUp = computeStructuralTrailingStop({candles: tsBars, state: tsState}, 10, {baseStop: 95, isKrw: false});
eq(tsUp.upgraded, true, '이틀 떨어짐 충족 시 트레일링 스톱 상향');
eq(tsUp.stop > 95, true, '단조 상향 확인');

// 10. 샤바커 제9강·제10강: 역할 전환(Polarity) + 50% 되돌림 + 엔드런 경보
const polBars = [];
const polState = [];
for (let i = 0; i < 35; i++) {
  polBars.push({time: `2026-06-${String(i + 1).padStart(2, '0')}`, open: 100, high: 101, low: 99, close: 100, volume: 1000});
  polState.push({don_hi: 105, don_lo: 95, atr14: 2, vol_ratio: 1.0});
}
// 2회 저항(104.8, 105.0) 후 상승 돌파하여 현재가 112
polBars[8] = {time: '2026-06-09', open: 102, high: 104.8, low: 101, close: 103, volume: 1000};
polBars[16] = {time: '2026-06-17', open: 102, high: 105.0, low: 101, close: 103, volume: 1000};
polBars[29] = {time: '2026-06-30', open: 110, high: 114, low: 109, close: 112, volume: 1000};
const polRes = analyzePolarityAndEndRun({candles: polBars, state: polState}, 29, {marketBearish: false});
eq(polRes.flippedSupports.length >= 1, true, '구 저항→지지 역할 전환 탐지');
eq(Boolean(polRes.halfRetracement), true, '50% 절반 되돌림 탐지');

// 엔드런: index 31에서 돌파(106 > 105) 후 index 33에서 시장 약세 + 102로 급락 복귀
polBars[31] = {time: '2026-07-02', open: 104, high: 107, low: 103.5, close: 106.5, volume: 1500};
polBars[33] = {time: '2026-07-04', open: 104, high: 104.5, low: 101, close: 102, volume: 1600};
const erRes = analyzePolarityAndEndRun({candles: polBars, state: polState}, 33, {marketBearish: true});
eq(Boolean(erRes.endRun && erRes.endRun.active), true, '시장 역행 엔드런 경보 탐지');

// 11. 실증 검증 규칙: 50MA ATR 이격과열 + 상대강도(RS) + 1R 포지션 사이징/ADR%
const extBars = [];
const extState = [];
for (let i = 0; i < 55; i++) {
  extBars.push({time: `2026-07-${String((i % 28) + 1).padStart(2, '0')}`, open: 100, high: 102, low: 98, close: 100, volume: 1000});
  extState.push({atr14: 2});
}
extBars[54] = {time: '2026-08-30', open: 110, high: 113, low: 109, close: 112, volume: 1200}; // sma50≈100.24, ext≈5.88 ATR -> overheated
const extRes = computeExtensionFromSma50({candles: extBars, state: extState}, 54);
eq(extRes.grade, 'overheated', '50MA 대비 5 ATR 초과 과열 판정');

const rsSym = {candles: Array.from({length: 25}, (_, i) => ({time: 1700000000 + i * 86400, close: 100 + i * 1.0}))};
const rsBench = {candles: Array.from({length: 25}, (_, i) => ({time: 1700000000 + i * 86400, close: 100 + i * 0.3}))};
const rsRes = computeRelativeStrength(rsSym, 24, rsBench, 20);
eq(rsRes.isLeader, true, '지수 대비 초과수익 리더 판정');
eq(rsRes.rsPct > 10, true, 'RS 초과수익률 계산');

const adr = computeAdrPct({candles: extBars}, 50, 20);
eq(adr > 3.5 && adr < 4.5, true, '20봉 평균 일변동폭(ADR%) 계산');

const sz = computePositionSizing(100, 95, {riskPct: 1.0, maxWeightPct: 25, pilotRatio: 0.3});
eq(Math.round(sz.fullWeightPct), 20, '손절폭 5%일 때 1R(1%) 권장 비중 20%');
eq(Math.round(sz.pilotWeightPct), 6, 'Pilot(30%) 권장 비중 6%');

// 12. 급등 후 급락(SATL 주봉 유형): 하락 채널은 최고점(피크)부터 시작하고 하단선이 음수로 내려가지 않아야 함
const satlLike = [];
for (let i = 0; i < 45; i++) {
  let c;
  if (i <= 12) c = 3.0 + i * 0.75;          // 3 -> 12 급등
  else c = 12.0 - (i - 12) * 0.28 + Math.sin(i * 0.9) * 0.8; // 12 -> 2.8 하락
  satlLike.push({time: i, open: c, high: c + 0.5, low: Math.max(0.5, c - 0.5), close: c});
}
const satlTrend = computeTrendGeometry(satlLike, satlLike.length - 1);
eq(satlTrend && satlTrend.kind === 'channel' && satlTrend.dir === 'down', true, '급등 후 하락 구간에서 하락 채널 판별');
eq(satlTrend.x0 >= 10, true, '하락 채널 시작점이 급등 전 바닥이 아닌 피크 부근에 고정');
eq(satlTrend.l0 > 0 && satlTrend.l1 > 0, true, '하락 채널 하단 경계선은 양수 가격 유지');

console.log(`차트 구조·프라이스 액션 수학 시험 ${checks}개 통과`);
