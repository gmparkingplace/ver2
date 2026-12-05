/* 순수 차트 구조·프라이스 액션·손익비 계산 모듈 (DOM·전역 상태 비의존, 브라우저·Node 공용). */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.ChartSignalMath = factory();
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  const finite = v => typeof v === 'number' && Number.isFinite(v);

  function fitLine(pts) {
    const n = pts.length;
    if (n < 2) return null;
    let sx = 0, sy = 0, sxx = 0, sxy = 0;
    for (const pt of pts) {
      sx += pt.i; sy += pt.p; sxx += pt.i * pt.i; sxy += pt.i * pt.p;
    }
    const denom = n * sxx - sx * sx;
    if (Math.abs(denom) < 1e-9) return null;
    const m = (n * sxy - sx * sy) / denom;
    const b = (sy - m * sx) / n;
    return {m, b, at: x => m * x + b};
  }

  /* 최근 최대 68봉 스윙 피벗 + 종가 선형회귀로 평행 추세 채널 또는 삼각수렴선 계산 (endIdx 이전만 사용) */
  function computeTrendGeometry(bars, endIdx) {
    if (!Array.isArray(bars) || endIdx < 14 || endIdx >= bars.length) return null;
    const start = Math.max(0, endIdx - 68);
    const len = endIdx - start + 1;
    if (len < 15) return null;

    const highs = [], lows = [];
    const win = 3;
    for (let i = start + win; i <= endIdx - win; i++) {
      const h = Number(bars[i]?.high), l = Number(bars[i]?.low);
      if (!finite(h) || !finite(l)) continue;
      let isH = true, isL = true;
      for (let k = -win; k <= win; k++) {
        if (k === 0) continue;
        if (Number(bars[i + k]?.high) > h) isH = false;
        if (Number(bars[i + k]?.low) < l) isL = false;
      }
      if (isH) highs.push({i, p: h});
      if (isL) lows.push({i, p: l});
    }

    const fallbackExtrema = (isHigh) => {
      const mid = start + Math.floor(len / 2);
      const pick = (a, b) => {
        let best = null;
        for (let i = a; i <= b; i++) {
          const v = Number(isHigh ? bars[i]?.high : bars[i]?.low);
          if (!finite(v)) continue;
          if (!best || (isHigh ? v > best.p : v < best.p)) best = {i, p: v};
        }
        return best;
      };
      const p1 = pick(start, mid - 1), p2 = pick(mid, endIdx);
      return p1 && p2 && p2.i > p1.i ? [p1, p2] : [];
    };

    const hiPts = highs.length >= 2 ? highs.slice(-4) : fallbackExtrema(true);
    const loPts = lows.length >= 2 ? lows.slice(-4) : fallbackExtrema(false);
    if (hiPts.length < 2 || loPts.length < 2) return null;

    const uFit = fitLine(hiPts);
    const lFit = fitLine(loPts);
    if (!uFit || !lFit) return null;

    const x0 = Math.min(hiPts[0].i, loPts[0].i);
    const x1 = endIdx;
    if (x1 - x0 < 8) return null;

    const avgPrice = Math.max(1e-6, Number(bars[endIdx]?.close) || 1);
    const u0 = uFit.at(x0), u1 = uFit.at(x1);
    const l0 = lFit.at(x0), l1 = lFit.at(x1);
    const w0 = u0 - l0, w1 = u1 - l1;
    if (w0 <= 0) return null;

    const slopeDiff = lFit.m - uFit.m;
    const apexX = Math.abs(slopeDiff) > 1e-9 ? (uFit.b - lFit.b) / slopeDiff : null;
    const converging = w1 > 0 && w1 < w0 * 0.78 && apexX != null && apexX > x1 && apexX <= x1 + 55;

    if (converging) {
      const mHiNorm = (uFit.m * (x1 - x0)) / avgPrice;
      const mLoNorm = (lFit.m * (x1 - x0)) / avgPrice;
      let label = '대칭 삼각수렴';
      if (Math.abs(mHiNorm) < 0.03 && mLoNorm > 0.025) label = '상승 삼각수렴';
      else if (Math.abs(mLoNorm) < 0.03 && mHiNorm < -0.025) label = '하락 삼각수렴';
      return {
        kind: 'triangle',
        tone: 'tri',
        icon: 'triangle',
        label,
        x0, x1, u0, u1, l0, l1,
        apexX, apexY: uFit.at(apexX),
        anchors: [...hiPts.slice(-2), ...loPts.slice(-2)],
      };
    }

    const fitCloseSlope = (fromI, toI) => {
      const pts = [];
      for (let i = fromI; i <= toI; i++) {
        const c = Number(bars[i]?.close);
        if (finite(c)) pts.push({i, p: c});
      }
      const f = fitLine(pts);
      return f ? f.m : (uFit.m + lFit.m) / 2;
    };

    let chX0 = x0;
    let slope = fitCloseSlope(chX0, x1);
    let pctMove = (slope * (x1 - chX0)) / avgPrice;
    let dir = pctMove > 0.03 ? 'up' : pctMove < -0.03 ? 'down' : 'flat';

    // 하락 채널은 구간 내 최고점(피크)부터, 상승 채널은 최저점(바닥)부터 시작해 이전 반대 파동이 섞이는 왜곡을 방지
    if (dir === 'down') {
      let peakI = chX0, peakH = -Infinity;
      for (let i = chX0; i <= x1 - 5; i++) {
        const h = Number(bars[i]?.high);
        if (finite(h) && h > peakH) { peakH = h; peakI = i; }
      }
      if (peakI > chX0 && x1 - peakI >= 8) {
        chX0 = peakI;
        slope = fitCloseSlope(chX0, x1);
        pctMove = (slope * (x1 - chX0)) / avgPrice;
        dir = pctMove > 0.03 ? 'up' : pctMove < -0.03 ? 'down' : 'flat';
      }
    } else if (dir === 'up') {
      let troughI = chX0, troughL = Infinity;
      for (let i = chX0; i <= x1 - 5; i++) {
        const l = Number(bars[i]?.low);
        if (finite(l) && l < troughL) { troughL = l; troughI = i; }
      }
      if (troughI > chX0 && x1 - troughI >= 8) {
        chX0 = troughI;
        slope = fitCloseSlope(chX0, x1);
        pctMove = (slope * (x1 - chX0)) / avgPrice;
        dir = pctMove > 0.03 ? 'up' : pctMove < -0.03 ? 'down' : 'flat';
      }
    }

    let bHigh = -Infinity, bLow = Infinity, minBarLow = Infinity;
    for (let i = chX0; i <= x1; i++) {
      const h = Number(bars[i]?.high), l = Number(bars[i]?.low);
      if (finite(h)) bHigh = Math.max(bHigh, h - slope * i);
      if (finite(l)) {
        bLow = Math.min(bLow, l - slope * i);
        if (l < minBarLow) minBarLow = l;
      }
    }
    if (!finite(bHigh) || !finite(bLow) || bHigh <= bLow) return null;

    let cu0 = slope * chX0 + bHigh, cu1 = slope * x1 + bHigh;
    let cl0 = slope * chX0 + bLow, cl1 = slope * x1 + bLow;
    // 하단 경계선이 0 이하(음수 가격)나 실제 저점 대비 과도하게 아래로 뚫고 나가지 않도록 보정
    const floorGuard = finite(minBarLow) && minBarLow > 0 ? minBarLow * 0.72 : 0.01;
    if (cl0 < floorGuard || cl1 < floorGuard) {
      const shift = floorGuard - Math.min(cl0, cl1);
      cl0 = Math.max(floorGuard, cl0 + shift);
      cl1 = Math.max(floorGuard, cl1 + shift);
      if (cl0 >= cu0 || cl1 >= cu1) return null;
    }

    return {
      kind: 'channel',
      dir,
      tone: dir === 'up' ? 'sup' : dir === 'down' ? 'res' : 'tri',
      icon: dir === 'up' ? 'channelUp' : dir === 'down' ? 'channelDown' : 'channelFlat',
      label: dir === 'up' ? '상승 추세 채널' : dir === 'down' ? '하락 추세 채널' : '횡보 박스 채널',
      x0: chX0, x1,
      u0: cu0, u1: cu1, l0: cl0, l1: cl1,
      anchors: [...hiPts.slice(-2), ...loPts.slice(-2)].filter(pt => pt.i >= chX0),
    };
  }

  /* 휩쏘 · 거짓 돌파 · 거짓 이탈(반등) · 풀백 지지 탐지기 (endIdx 이전만 사용) */
  function detectPriceActionSignals(frame, endIdx, fmtPrice = String) {
    const bars = frame?.candles;
    const states = frame?.state;
    if (!Array.isArray(bars) || !Array.isArray(states) || endIdx < 21 || endIdx >= bars.length) return [];

    const sma20Map = new Map();
    const sma60Map = new Map();
    for (const pt of (frame.lines?.sma20 || [])) if (pt && finite(pt.value)) sma20Map.set(pt.time, pt.value);
    for (const pt of (frame.lines?.sma60 || [])) if (pt && finite(pt.value)) sma60Map.set(pt.time, pt.value);

    const start = Math.max(20, endIdx - 55);
    const out = [];
    let lastBreakout = null;

    for (let i = start; i <= endIdx; i++) {
      const b = bars[i], st = states[i] || {};
      const hi = Number(b?.high), lo = Number(b?.low), cl = Number(b?.close), op = Number(b?.open);
      if (!finite(hi) || !finite(lo) || !finite(cl) || !finite(op)) continue;
      const range = Math.max(1e-6, hi - lo);
      const donHi = finite(st.don_hi) ? st.don_hi : null;
      const donLo = finite(st.don_lo) ? st.don_lo : null;
      const atr = finite(st.atr14) && st.atr14 > 0 ? st.atr14 : range;
      const s20 = sma20Map.get(b.time) ?? null;
      const s60 = sma60Map.get(b.time) ?? null;

      // 샤바커 제2강: 일일 반전(One-Day Reversal / Climax) — 신저/신고가 + 거래량 급증 + 반대쪽 끝 마감
      const vol = finite(b?.volume) && b.volume > 0 ? Number(b.volume) : 0;
      let volRatio = finite(st.vol_ratio) && st.vol_ratio > 0 ? Number(st.vol_ratio) : null;
      if (volRatio == null && vol > 0) {
        let vSum = 0, vCnt = 0;
        for (let k = Math.max(0, i - 20); k < i; k++) {
          const kv = Number(bars[k]?.volume);
          if (finite(kv) && kv > 0) { vSum += kv; vCnt++; }
        }
        if (vCnt >= 5) volRatio = vol / (vSum / vCnt);
      }
      if (volRatio != null && range >= atr * 0.9) {
        let prev10Lo = Infinity, prev60Hi = -Infinity;
        for (let k = Math.max(0, i - 10); k < i; k++) {
          const kl = Number(bars[k]?.low);
          if (finite(kl) && kl < prev10Lo) prev10Lo = kl;
        }
        for (let k = Math.max(0, i - 60); k < i; k++) {
          const kh = Number(bars[k]?.high);
          if (finite(kh) && kh > prev60Hi) prev60Hi = kh;
        }
        if (lo < prev10Lo && volRatio >= 1.8 && (cl - lo) / range >= 0.75) {
          out.push({
            i, time: b.time, kind: 'reversal-bottom', pos: 'below', price: lo,
            label: '일일 반전(바닥)', tone: 'ok',
            reason: `10봉 신저가(${fmtPrice(lo)}) + 거래량 ${volRatio.toFixed(1)}x 급증 후 당일 상단(${fmtPrice(cl)}) 마감 · 전환 임박 경고`,
          });
          continue;
        }
        const p20Cl = Number(bars[Math.max(0, i - 20)]?.close);
        const extendedRun = finite(p20Cl) ? (hi - p20Cl) >= atr * 3.0 : true;
        const rsiHot = !finite(st.rsi14) || Number(st.rsi14) >= 65;
        if (hi > prev60Hi && extendedRun && rsiHot && volRatio >= 2.0 && range >= atr && (hi - cl) / range >= 0.75) {
          out.push({
            i, time: b.time, kind: 'reversal-top', pos: 'above', price: hi,
            label: '일일 반전(천장)', tone: 'fail',
            reason: `60봉 신고가(${fmtPrice(hi)}) · 과열 급등 끝 거래량 ${volRatio.toFixed(1)}x 급증 후 하단(${fmtPrice(cl)}) 마감 · 천장 전환 경고`,
          });
          continue;
        }
      }

      if (donHi != null && hi > donHi && cl < donHi && (hi - Math.max(op, cl)) / range >= 0.35) {
        out.push({
          i, time: b.time, kind: 'fakeout', pos: 'above', price: hi,
          label: '거짓 돌파', tone: 'warn',
          reason: `장중 고가 ${fmtPrice(hi)}로 20봉 고점(${fmtPrice(donHi)})을 넘었으나 종가 ${fmtPrice(cl)}로 되밀려 마감`,
        });
        continue;
      }

      if (lastBreakout && i - lastBreakout.i >= 1 && i - lastBreakout.i <= 3 && cl < lastBreakout.level) {
        out.push({
          i, time: b.time, kind: 'whipsaw', pos: 'above', price: hi,
          label: '휩쏘', tone: 'fail',
          reason: `${i - lastBreakout.i}봉 전 돌파(${fmtPrice(lastBreakout.level)}) 직후 종가 ${fmtPrice(cl)}로 기준선 아래 복귀`,
        });
        lastBreakout = null;
        continue;
      }

      if (donLo != null && lo < donLo && cl > donLo && (Math.min(op, cl) - lo) / range >= 0.35) {
        out.push({
          i, time: b.time, kind: 'spring', pos: 'below', price: lo,
          label: '거짓 이탈(반등)', tone: 'ok',
          reason: `장중 저가 ${fmtPrice(lo)}로 10봉 저점(${fmtPrice(donLo)})을 이탈했으나 종가 ${fmtPrice(cl)}로 회복`,
        });
        continue;
      }

      if (donHi != null && cl > donHi) {
        lastBreakout = {i, level: donHi};
        continue;
      }

      const refSupport = (lastBreakout && i - lastBreakout.i >= 2 && i - lastBreakout.i <= 8)
        ? {price: lastBreakout.level, name: '돌파 기준선'}
        : (finite(s20) && finite(s60) && s20 > s60)
          ? {price: s20, name: 'SMA20'}
          : null;
      if (refSupport && lo <= refSupport.price + atr * 0.35 && lo >= refSupport.price - atr * 0.65 && cl > refSupport.price && cl >= op) {
        if (!out.some(x => x.kind === 'pullback' && i - x.i <= 3)) {
          out.push({
            i, time: b.time, kind: 'pullback', pos: 'below', price: lo,
            label: '풀백 지지', tone: 'info',
            reason: `${refSupport.name}(${fmtPrice(refSupport.price)}) 부근까지 눌림 후 종가 ${fmtPrice(cl)}로 지지 마감`,
          });
        }
      }
    }
    return out;
  }

  function computeRiskReward(current, stop, target1) {
    if (!finite(current) || !finite(stop) || !finite(target1)) return null;
    if (target1 <= current || stop >= current) return null;
    const rewardPct = (target1 / current - 1) * 100;
    const risk = current - stop;
    const rr = (target1 - current) / risk;
    if (!Number.isFinite(rr) || rr <= 0 || rr >= 50) return null;
    return {rr, rewardPct, grade: rr >= 1.5 ? 'good' : rr >= 1.0 ? 'mid' : 'low'};
  }

  /**
   * 4시간봉(H4) 진행 중 앞선 하위봉(H1, M15)의 확정/최근 봉에서 선행 신호 로그를 추출한다.
   * 모든 판단은 각 봉의 과거·현재 값만 참조하며 미래 봉을 참조하지 않는다.
   */
  function analyzeLowerTimeframeLogs(input) {
    const opts = input || {};
    const levels = opts.levels || {};
    const fmt = typeof opts.fmtPrice === 'function' ? opts.fmtPrice : (v => String(v));
    const breakout = finite(levels.breakout) ? levels.breakout : (finite(levels.resistance) ? levels.resistance : null);
    const invalidation = finite(levels.invalidation) ? levels.invalidation : (finite(levels.support) ? levels.support : null);
    const support = finite(levels.support) ? levels.support : invalidation;

    const events = [];
    const scanFrame = (tfLabel, frame, lookback) => {
      const bars = frame && Array.isArray(frame.candles) ? frame.candles : [];
      if (bars.length < 3) return;
      const endIdx = bars.length - 1;
      const startIdx = Math.max(1, bars.length - lookback);
      const vols = bars.map(b => (finite(b.volume) && b.volume > 0 ? b.volume : 0));

      for (let i = startIdx; i <= endIdx; i++) {
        const b = bars[i];
        const prev = bars[i - 1];
        const op = Number(b.open), hi = Number(b.high), lo = Number(b.low), cl = Number(b.close);
        const prevCl = Number(prev.close);
        if (!finite(op) || !finite(hi) || !finite(lo) || !finite(cl) || !finite(prevCl)) continue;
        const range = hi - lo;
        const vSlice = vols.slice(Math.max(0, i - 20), i).filter(v => v > 0);
        const avgVol = vSlice.length >= 3 ? vSlice.reduce((a, x) => a + x, 0) / vSlice.length : 0;
        const volRatio = avgVol > 0 && vols[i] > 0 ? vols[i] / avgVol : null;
        const volTag = volRatio != null && volRatio >= 1.35 ? ` · 거래량 ${volRatio.toFixed(1)}x` : '';
        const tVal = typeof b.time === 'number' ? b.time : (Date.parse(String(b.time || '')) / 1000 || i);

        // 1) 4H 돌파선 선행 돌파
        if (breakout != null && prevCl <= breakout && cl > breakout) {
          events.push({
            tf: tfLabel, time: b.time, sortKey: tVal, kind: 'pre-breakout', tone: 'ok',
            label: '4H 돌파선 선행 돌파',
            detail: `종가 ${fmt(cl)} > 4H 기준 ${fmt(breakout)}${volTag}`,
            price: cl, volRatio,
          });
          continue;
        }
        // 2) 4H 돌파선 윗꼬리 거짓돌파 / 휩쏘 주의
        if (breakout != null && hi > breakout && cl < breakout && range > 0 && (hi - Math.max(op, cl)) / range >= 0.35) {
          events.push({
            tf: tfLabel, time: b.time, sortKey: tVal, kind: 'fakeout', tone: 'warn',
            label: '4H 돌파선 윗꼬리 저항',
            detail: `고가 ${fmt(hi)} 터치 후 종가 ${fmt(cl)}로 복귀${volTag}`,
            price: cl, volRatio,
          });
          continue;
        }
        // 3) 4H 무효화/저점 선행 이탈 경고
        if (invalidation != null && prevCl >= invalidation && cl < invalidation) {
          events.push({
            tf: tfLabel, time: b.time, sortKey: tVal, kind: 'early-exit', tone: 'danger',
            label: '4H 기준선 선행 이탈',
            detail: `종가 ${fmt(cl)} < 4H 기준 ${fmt(invalidation)}${volTag}`,
            price: cl, volRatio,
          });
          continue;
        }
        // 4) 4H 지지선 스프링(저점 이탈 후 회복)
        if (support != null && lo < support && cl > support && range > 0 && (Math.min(op, cl) - lo) / range >= 0.35) {
          events.push({
            tf: tfLabel, time: b.time, sortKey: tVal, kind: 'spring', tone: 'ok',
            label: '4H 지지선 스프링 회복',
            detail: `저가 ${fmt(lo)} 이탈 후 종가 ${fmt(cl)} 회복${volTag}`,
            price: cl, volRatio,
          });
          continue;
        }
        // 5) 최근 3봉 내 거래량 급증 (1.8x 이상)
        if (i >= endIdx - 2 && volRatio != null && volRatio >= 1.8) {
          const bullish = cl >= op;
          events.push({
            tf: tfLabel, time: b.time, sortKey: tVal, kind: 'vol-surge', tone: bullish ? 'info' : 'warn',
            label: bullish ? '하위봉 매수 거래량 급증' : '하위봉 매도 거래량 급증',
            detail: `종가 ${fmt(cl)} · 평균 대비 ${volRatio.toFixed(1)}x`,
            price: cl, volRatio,
          });
        }
      }

      // 최신 봉이 4H 돌파선 위에서 안착 유지 중이고 별도 선행 돌파 로그가 바로 직전에 없으면 안착 상태 추가
      const last = bars[endIdx];
      if (breakout != null && last && finite(last.close) && last.close > breakout) {
        const hasRecentBreak = events.some(e => e.tf === tfLabel && e.kind === 'pre-breakout' && e.time === last.time);
        if (!hasRecentBreak) {
          const tVal = typeof last.time === 'number' ? last.time : (Date.parse(String(last.time || '')) / 1000 || endIdx);
          events.push({
            tf: tfLabel, time: last.time, sortKey: tVal + 0.1, kind: 'hold-above', tone: 'ok',
            label: '4H 돌파선 위 안착 유지',
            detail: `최근 ${tfLabel} 종가 ${fmt(last.close)} (기준 ${fmt(breakout)} 상회)`,
            price: last.close, volRatio: null,
          });
        }
      }
    };

    scanFrame('1h', opts.h1Frame, 10);
    scanFrame('15m', opts.m15Frame, 16);

    events.sort((a, b) => (b.sortKey - a.sortKey) || (a.tf === '1h' ? -1 : 1));
    const trimmed = events.slice(0, 8);

    const top = trimmed[0];
    let readiness = '하위봉 특이 신호 대기';
    let tone = 'neutral';
    if (top) {
      if (top.kind === 'pre-breakout' || top.kind === 'hold-above') {
        readiness = '4H 선행 돌파 포착';
        tone = 'ok';
      } else if (top.kind === 'early-exit') {
        readiness = '4H 선행 이탈 주의';
        tone = 'danger';
      } else if (top.kind === 'spring') {
        readiness = '4H 지지 스프링 포착';
        tone = 'ok';
      } else if (top.kind === 'fakeout') {
        readiness = '4H 윗꼬리·휩쏘 주의';
        tone = 'warn';
      } else if (top.kind === 'vol-surge') {
        readiness = top.tone === 'info' ? '하위봉 거래량 유입' : '하위봉 매도 압력';
        tone = top.tone === 'info' ? 'info' : 'warn';
      }
    }

    return {readiness, tone, events: trimmed};
  }

  /**
   * 실시간 체결가(livePrice)가 4H 돌파선 또는 무효화선을 터치했는지 즉시 판별한다.
   */
  function evaluateLiveTouch(livePrice, levels) {
    if (!finite(livePrice) || !levels) return null;
    const breakout = finite(levels.breakout) ? levels.breakout : null;
    const invalidation = finite(levels.invalidation) ? levels.invalidation : null;
    if (breakout != null && livePrice >= breakout) {
      return {kind: 'breakout-touch', tone: 'ok', level: breakout, label: '4H 돌파선 실시간 도달'};
    }
    if (invalidation != null && livePrice <= invalidation) {
      return {kind: 'invalidation-touch', tone: 'danger', level: invalidation, label: '4H 무효화선 실시간 도달'};
    }
    if (breakout != null && livePrice >= breakout * 0.992) {
      return {kind: 'breakout-near', tone: 'info', level: breakout, label: '4H 돌파선 직전 접근'};
    }
    return null;
  }

  /**
   * 샤바커 제7강·제10강: 갭 4분류(일반 / 돌파 / 지속·측정 / 소진) + 지속 갭 Half-Mast 목표가 추정.
   * 모든 계산은 endIdx 이전 봉만 참조한다.
   */
  function classifyGaps(frame, endIdx, opts = {}) {
    const bars = frame?.candles;
    const states = frame?.state || [];
    if (!Array.isArray(bars) || endIdx < 5 || endIdx >= bars.length) return [];
    const fmt = typeof opts.fmtPrice === 'function' ? opts.fmtPrice : String;
    const start = Math.max(1, endIdx - (opts.lookback || 45));
    const out = [];

    for (let i = start; i <= endIdx; i++) {
      const prev = bars[i - 1], cur = bars[i];
      const pHi = Number(prev?.high), pLo = Number(prev?.low), pCl = Number(prev?.close);
      const cHi = Number(cur?.high), cLo = Number(cur?.low), cCl = Number(cur?.close), cOp = Number(cur?.open);
      if (!finite(pHi) || !finite(pLo) || !finite(pCl) || !finite(cHi) || !finite(cLo) || !finite(cCl) || !finite(cOp)) continue;

      const dir = cLo > pHi ? 'up' : (cHi < pLo ? 'down' : null);
      if (!dir) continue;
      const gapLow = dir === 'up' ? pHi : cHi;
      const gapHigh = dir === 'up' ? cLo : pLo;
      const gapSize = gapHigh - gapLow;
      const st = states[i] || {};
      const atr = finite(st.atr14) && st.atr14 > 0 ? Number(st.atr14) : Math.max(1e-6, cHi - cLo);
      if (gapSize < Math.max(atr * 0.15, pCl * 0.004)) continue;

      // 거래량 비율 (과거 20봉 평균 대비)
      let volRatio = finite(st.vol_ratio) && st.vol_ratio > 0 ? Number(st.vol_ratio) : null;
      const vol = finite(cur.volume) && cur.volume > 0 ? Number(cur.volume) : 0;
      if (volRatio == null && vol > 0) {
        let sum = 0, cnt = 0;
        for (let k = Math.max(0, i - 20); k < i; k++) {
          const kv = Number(bars[k]?.volume);
          if (finite(kv) && kv > 0) { sum += kv; cnt++; }
        }
        if (cnt >= 5) volRatio = vol / (sum / cnt);
      }

      // 갭 이후 endIdx까지 메워졌는지 확인
      let filled = false;
      let filledBars = null;
      for (let j = i + 1; j <= endIdx; j++) {
        const jl = Number(bars[j]?.low), jh = Number(bars[j]?.high);
        if (dir === 'up' && finite(jl) && jl <= gapLow) { filled = true; filledBars = j - i; break; }
        if (dir === 'down' && finite(jh) && jh >= gapHigh) { filled = true; filledBars = j - i; break; }
      }

      // 직전 15봉 추세 진행 폭 & 직전 10봉 범위
      const p15Idx = Math.max(0, i - 15);
      const p15Cl = Number(bars[p15Idx]?.close);
      const priorMoveAtr = finite(p15Cl) ? ((dir === 'up' ? pCl - p15Cl : p15Cl - pCl) / atr) : 0;
      const donHi = finite(states[i - 1]?.don_hi) ? Number(states[i - 1].don_hi) : (finite(st.don_hi) ? Number(st.don_hi) : null);
      const donLo = finite(states[i - 1]?.don_lo) ? Number(states[i - 1].don_lo) : (finite(st.don_lo) ? Number(st.don_lo) : null);
      const barRange = Math.max(1e-6, cHi - cLo);
      const reversedDay = dir === 'up' ? ((cHi - cCl) / barRange >= 0.65) : ((cCl - cLo) / barRange >= 0.65);

      let kind = 'common';
      let label = dir === 'up' ? '일반 상승 갭' : '일반 하락 갭';
      let tone = 'neutral';
      let measuredTarget = null;
      let note = '밀집 구간 내부 갭 — 곧 메워질 가능성 높음';

      const isExhaustion = priorMoveAtr >= 3.2 &&
        (gapSize >= 0.65 * atr || (volRatio != null && volRatio >= 2.0)) &&
        (reversedDay || (filled && filledBars != null && filledBars <= 2));
      const breaksLevel = (dir === 'up' && donHi != null && pCl <= donHi && cCl > donHi) ||
        (dir === 'down' && donLo != null && pCl >= donLo && cCl < donLo);

      if (isExhaustion) {
        kind = 'exhaustion';
        label = '소진 갭 주의';
        tone = 'danger';
        note = `급등/급락 끝자락 넓은 갭(${fmt(gapLow)}~${fmt(gapHigh)}) · 추세 소진 및 반전 경계`;
      } else if (breaksLevel && priorMoveAtr < 2.2 && ((volRatio != null && volRatio >= 1.25) || gapSize >= 0.45 * atr)) {
        kind = 'breakaway';
        label = dir === 'up' ? '돌파 갭' : '하향 돌파 갭';
        tone = dir === 'up' ? 'ok' : 'danger';
        note = dir === 'up'
          ? `저항(${fmt(donHi)})을 갭으로 돌파 · 되돌림 기대 낮음, ${fmt(gapLow)} 지지 승격`
          : `지지(${fmt(donLo)})를 갭으로 이탈 · 하방 가속 주의`;
      } else if (!filled && priorMoveAtr >= 1.8) {
        kind = 'runaway';
        label = dir === 'up' ? '지속(측정) 갭' : '하락 지속 갭';
        tone = dir === 'up' ? 'info' : 'warn';
        // Half-mast 측정 목표가: 직전 15봉 스윙 기점에서 갭 중앙까지 폭을 동일하게 투영
        let origin = p15Cl;
        for (let k = p15Idx; k < i; k++) {
          const v = dir === 'up' ? Number(bars[k]?.low) : Number(bars[k]?.high);
          if (finite(v)) origin = dir === 'up' ? Math.min(origin, v) : Math.max(origin, v);
        }
        const mid = (gapLow + gapHigh) / 2;
        if (finite(origin)) {
          measuredTarget = dir === 'up' ? mid + (mid - origin) : mid - (origin - mid);
        }
        note = measuredTarget != null
          ? `추세 중간점(Half-mast) 갭 · 추정 목표 ${fmt(measuredTarget)}`
          : `추세 진행 중 미충족 갭 (${fmt(gapLow)}~${fmt(gapHigh)})`;
      }

      out.push({
        i, time: cur.time, dir, kind, label, tone,
        low: gapLow, high: gapHigh, gapSize, filled, filledBars,
        volRatio, measuredTarget, note,
      });
    }
    return out;
  }

  /**
   * 샤바커 제3강·제8강·제10강: 돌파 품질 등급 + 거래량 비대칭 + 거짓 움직임 1회 소화 + 되돌림 안내.
   */
  function evaluateBreakoutQuality(frame, idx, opts = {}) {
    const bars = frame?.candles;
    const states = frame?.state || [];
    if (!Array.isArray(bars) || idx < 1 || idx >= bars.length) return null;
    const refPrice = finite(opts.refPrice) ? Number(opts.refPrice) : null;
    if (refPrice == null || refPrice <= 0) return null;
    const side = opts.side === 'down' ? 'down' : 'up';
    const b = bars[idx], st = states[idx] || {};
    const cl = Number(b?.close);
    if (!finite(cl)) return null;
    const atr = finite(st.atr14) && st.atr14 > 0 ? Number(st.atr14) : Math.max(1e-6, Number(b.high) - Number(b.low));
    const volRatio = finite(st.vol_ratio) && st.vol_ratio > 0 ? Number(st.vol_ratio) : null;
    const margin = Math.min(refPrice * 0.015, Math.max(0.25 * atr, refPrice * 0.003));
    const paSignals = Array.isArray(opts.paSignals) ? opts.paSignals : [];
    const classifiedGaps = Array.isArray(opts.classifiedGaps) ? opts.classifiedGaps : [];

    const clearedFalseMove = paSignals.some(s =>
      (s.kind === 'fakeout' || s.kind === 'spring' || s.kind === 'whipsaw') &&
      s.i < idx && idx - s.i <= 15
    );
    const hasBreakawayGap = classifiedGaps.some(g =>
      g.kind === 'breakaway' && g.dir === side && idx >= g.i && idx - g.i <= 2
    );

    if (side === 'down') {
      if (cl >= refPrice) return {grade: 'none', label: '이탈 미발생', tone: 'neutral', clearedFalseMove, hasBreakawayGap, note: ''};
      const strongVol = volRatio != null && volRatio >= 1.2;
      return {
        grade: strongVol ? 'breakdown-strong' : 'breakdown',
        label: strongVol ? '강한 하향 이탈' : '유효 하향 이탈(거래량 면제)',
        tone: 'danger',
        clearedFalseMove,
        hasBreakawayGap,
        note: strongVol
          ? '수평 지지선 하향 이탈 + 거래량 동반'
          : '수평 지지선 하향 이탈은 당일 거래량 증가 없이도 유효(샤바커 비대칭 규칙)',
      };
    }

    if (cl <= refPrice) {
      return {grade: 'none', label: '돌파 대기', tone: 'neutral', clearedFalseMove, hasBreakawayGap, note: ''};
    }
    const strongMargin = cl >= refPrice + margin;
    const volOk = volRatio == null ? true : volRatio >= 1.2;

    if (hasBreakawayGap) {
      return {
        grade: 'breakaway',
        label: '돌파 갭 확정',
        tone: 'ok',
        clearedFalseMove,
        hasBreakawayGap: true,
        note: '돌파 갭 동반 — 되돌림 기대 낮음(즉시 추세 가속 가능)',
      };
    }
    if (!volOk) {
      return {
        grade: 'low-vol',
        label: '거래량 미확인 · 속임수 주의',
        tone: 'warn',
        clearedFalseMove,
        hasBreakawayGap: false,
        note: '상향 돌파는 거래량 1.2x 이상 동반 시 신뢰(적은 거래량은 속임수 주의)',
      };
    }
    if (!strongMargin) {
      return {
        grade: 'shallow',
        label: '얕은 돌파 · 안착 확인',
        tone: 'warn',
        clearedFalseMove,
        hasBreakawayGap: false,
        note: '종가 돌파 여유 폭 부족 — 다음 봉 안착 여부 확인 권장',
      };
    }
    return {
      grade: 'confirmed',
      label: clearedFalseMove ? '확정 돌파 · 거짓 움직임 해소' : '확정 돌파',
      tone: 'ok',
      clearedFalseMove,
      hasBreakawayGap: false,
      note: clearedFalseMove
        ? '직전 거짓 움직임 1회 소화 후 본래 방향 확정 돌파 · 되돌림 분할 진입 고려'
        : '유효 종가 돌파 — 일반 돌파 후 약 2/3 확률로 기준선 되돌림(Throwback) 발생',
    };
  }

  /**
   * 심리적 라운드 넘버(마디 가격) 부근에 손절이 걸리지 않도록 살짝 아래로 보정한다. (샤바커 제10강 4537행)
   */
  function avoidRoundNumber(price, isKrw = false) {
    if (!finite(price) || price <= 0) return {price, adjusted: false};
    const step = isKrw
      ? (price >= 50000 ? 10000 : price >= 15000 ? 5000 : 1000)
      : (price >= 200 ? 100 : price >= 60 ? 50 : price >= 15 ? 10 : price >= 5 ? 5 : 1);
    const nearest = Math.round(price / step) * step;
    if (nearest > 0 && Math.abs(price - nearest) / nearest <= 0.006) {
      const nudged = nearest * 0.993;
      if (nudged < price) return {price: nudged, adjusted: true, avoided: nearest};
    }
    return {price, adjusted: false, avoided: null};
  }

  /**
   * 샤바커 제10강: 구조 기반 트레일링 스톱 (‘이틀 떨어짐(2-Day Away)’ + 단조 상향 + 라운드 넘버 회피).
   */
  function computeStructuralTrailingStop(frame, idx, opts = {}) {
    const bars = frame?.candles;
    const states = frame?.state || [];
    if (!Array.isArray(bars) || idx < 4 || idx >= bars.length) return null;
    const baseStop = finite(opts.baseStop) ? Number(opts.baseStop) : null;
    const isKrw = Boolean(opts.isKrw);
    const lookback = opts.lookback || 35;
    const stNow = states[idx] || {};
    const curClose = Number(bars[idx]?.close);
    const curAtr = finite(stNow.atr14) && stNow.atr14 > 0 ? Number(stNow.atr14) : (curClose * 0.02);

    let stop = baseStop;
    let upgraded = false;
    let anchorTime = null;
    let anchorKind = null;
    let anchorPrice = null;

    const start = Math.max(1, idx - lookback);
    const hasTwoDaysAway = (fromIdx, ceilPrice) => {
      for (let j = fromIdx + 1; j <= idx - 1; j++) {
        const l1 = Number(bars[j]?.low), l2 = Number(bars[j + 1]?.low);
        if (finite(l1) && finite(l2) && l1 > ceilPrice && l2 > ceilPrice) return true;
      }
      return false;
    };

    // 1) 확정 스윙 저점 기반 상향
    for (let k = start; k <= idx - 2; k++) {
      const lo = Number(bars[k]?.low), hi = Number(bars[k]?.high);
      const pLo = Number(bars[k - 1]?.low), nLo = Number(bars[k + 1]?.low);
      if (!finite(lo) || !finite(hi) || !finite(pLo) || !finite(nLo)) continue;
      if (lo <= pLo && lo <= nLo && hasTwoDaysAway(k, hi)) {
        const kAtr = finite(states[k]?.atr14) && states[k].atr14 > 0 ? Number(states[k].atr14) : curAtr;
        const margin = Math.max(1.8 * kAtr, lo * 0.045);
        const cand = lo - margin;
        if (cand < curClose && (stop == null || cand > stop)) {
          stop = cand;
          upgraded = baseStop != null && cand > baseStop + 1e-6;
          anchorTime = bars[k].time;
          anchorKind = 'swing-low';
          anchorPrice = lo;
        }
      }
    }

    // 2) 미충족 돌파/지속 상승 갭 기반 상향 (제10강 4547행)
    const gaps = Array.isArray(opts.classifiedGaps) ? opts.classifiedGaps : classifyGaps(frame, idx, {lookback});
    for (const g of gaps) {
      if (g.dir === 'up' && !g.filled && (g.kind === 'breakaway' || g.kind === 'runaway')) {
        if (hasTwoDaysAway(g.i, g.high)) {
          const margin = Math.max(1.5 * curAtr, g.low * 0.04);
          const cand = g.low - margin;
          if (cand < curClose && (stop == null || cand > stop)) {
            stop = cand;
            upgraded = baseStop != null && cand > baseStop + 1e-6;
            anchorTime = g.time;
            anchorKind = 'gap';
            anchorPrice = g.low;
          }
        }
      }
    }

    if (stop == null || !finite(stop)) return null;
    const rounded = avoidRoundNumber(stop, isKrw);
    return {
      stop: rounded.price,
      rawStop: stop,
      upgraded,
      roundAdjusted: rounded.adjusted,
      avoidedRound: rounded.avoided,
      anchorTime,
      anchorKind,
      anchorPrice,
    };
  }

  /**
   * 샤바커 제9강·제10강: 저항→지지 역할 전환(Polarity) + 50% 절반 되돌림 + 시장 역행 엔드런(End Run) 경보.
   */
  function analyzePolarityAndEndRun(frame, idx, opts = {}) {
    const bars = frame?.candles;
    const states = frame?.state || [];
    if (!Array.isArray(bars) || idx < 15 || idx >= bars.length) {
      return {flippedSupports: [], halfRetracement: null, endRun: null};
    }
    const cl = Number(bars[idx]?.close);
    const atr = finite(states[idx]?.atr14) && states[idx].atr14 > 0 ? Number(states[idx].atr14) : (cl * 0.02);

    // 1) 과거 2회 이상 저항 받았던 고점 클러스터가 현재가 아래로 내려와 지지 전환된 구간
    const swingHighs = [];
    const start = Math.max(1, idx - 60);
    for (let i = start; i <= idx - 5; i++) {
      const h = Number(bars[i]?.high), ph = Number(bars[i - 1]?.high), nh = Number(bars[i + 1]?.high);
      if (finite(h) && finite(ph) && finite(nh) && h >= ph && h >= nh && h < cl) {
        swingHighs.push({i, price: h});
      }
    }
    const clusters = [];
    for (const sh of swingHighs) {
      const hit = clusters.find(c => Math.abs(c.price - sh.price) <= Math.max(0.6 * atr, sh.price * 0.015));
      if (hit) {
        hit.touches++;
        hit.price = (hit.price * (hit.touches - 1) + sh.price) / hit.touches;
      } else {
        clusters.push({price: sh.price, touches: 1});
      }
    }
    const flippedSupports = clusters
      .filter(c => c.touches >= 2 && c.price < cl * 0.995)
      .sort((a, b) => b.price - a.price)
      .slice(0, 2);

    // 2) 최근 중간 추세(40봉) 50% 절반 되돌림
    let swLo = Infinity, swHi = -Infinity, swLoI = -1, swHiI = -1;
    for (let i = Math.max(0, idx - 40); i <= idx; i++) {
      const l = Number(bars[i]?.low), h = Number(bars[i]?.high);
      if (finite(l) && l < swLo) { swLo = l; swLoI = i; }
      if (finite(h) && h > swHi) { swHi = h; swHiI = i; }
    }
    let halfRetracement = null;
    if (swLoI < swHiI && swHi > swLo * 1.06) {
      const mid = (swLo + swHi) / 2;
      if (cl >= mid * 0.98) {
        halfRetracement = {price: mid, low: swLo, high: swHi};
      }
    }

    // 3) 엔드런(End Run) 경보: 최근 5봉 내 유효 상향 돌파 후 시장 약세와 함께 기준선 아래로 급락 복귀
    let endRun = null;
    if (opts.marketBearish === true) {
      for (let k = Math.max(1, idx - 5); k < idx; k++) {
        const prevDonHi = finite(states[k - 1]?.don_hi) ? Number(states[k - 1].don_hi) : (finite(states[k]?.don_hi) ? Number(states[k].don_hi) : null);
        const kCl = Number(bars[k]?.close);
        if (prevDonHi != null && finite(kCl) && kCl > prevDonHi && cl < prevDonHi * 0.99) {
          endRun = {
            active: true,
            breakoutIndex: k,
            breakoutLevel: prevDonHi,
            label: '엔드런 경고 · 시장 역행 실패',
            detail: `${idx - k}봉 전 돌파(${prevDonHi.toFixed(2)}) 후 시장 약세와 동반 실패 — 즉시 손실 축소 경계`,
          };
          break;
        }
      }
    }

    return {flippedSupports, halfRetracement, endRun};
  }

  /**
   * 실증 검증 규칙 1: 50봉 이동평균(SMA50) 대비 ATR 이격과열 배수 계산 (미래 봉 미참조).
   * 백테스트 검증: <= 5.0 ATR 필터 적용 시 14종목 MDD 18.2% -> 14.9%, PF 2.56 -> 2.63.
   */
  function computeExtensionFromSma50(frame, idx) {
    const bars = frame?.candles;
    const states = frame?.state || [];
    if (!Array.isArray(bars) || idx < 49 || idx >= bars.length) return null;
    const cl = Number(bars[idx]?.close);
    const st = states[idx] || {};
    const atr = finite(st.atr14) && st.atr14 > 0 ? Number(st.atr14) : null;
    if (!finite(cl) || !atr) return null;
    let sum = 0;
    for (let k = idx - 49; k <= idx; k++) {
      const v = Number(bars[k]?.close);
      if (!finite(v)) return null;
      sum += v;
    }
    const sma50 = sum / 50;
    const extAtr = (cl - sma50) / atr;
    const grade = extAtr > 5.0 ? 'overheated' : extAtr > 3.5 ? 'warm' : 'healthy';
    const tone = grade === 'overheated' ? 'danger' : grade === 'warm' ? 'warn' : 'ok';
    const label = grade === 'overheated'
      ? `50MA 이격과열 (${extAtr.toFixed(1)} ATR)`
      : grade === 'warm'
        ? `이격 확대 (${extAtr.toFixed(1)} ATR)`
        : `이격 적정 (${extAtr.toFixed(1)} ATR)`;
    const note = grade === 'overheated'
      ? '50일선 대비 ATR 5배 초과 — 신규 추격 진입 주의(과열 소화 대기 권장)'
      : grade === 'warm'
        ? '50일선 대비 ATR 3.5~5배 — 추격 비중 축소 또는 분할 접근 권장'
        : '50일선 대비 정상 이격 구간';
    return {sma50, extAtr, grade, tone, label, note};
  }

  /**
   * 실증 검증 규칙 2: 기준 지수(QQQ / ^KS11 등) 대비 최근 20봉 상대강도(RS) 계산 (미래 봉 미참조).
   * 백테스트 검증: RS > 0 리더 선별 시 14종목 승률 42.6% -> 46.1%, 평균수익 +3.16% -> +3.99%, PF 2.56 -> 2.84.
   */
  function computeRelativeStrength(frame, idx, benchFrame, lookback = 20) {
    const bars = frame?.candles;
    const bBars = benchFrame?.candles;
    if (!Array.isArray(bars) || !Array.isArray(bBars) || idx < lookback || idx >= bars.length || bBars.length <= lookback) return null;
    const cur = bars[idx], prev = bars[idx - lookback];
    const cNow = Number(cur?.close), cPrev = Number(prev?.close);
    if (!finite(cNow) || !finite(cPrev) || cPrev <= 0) return null;

    const toKey = t => typeof t === 'number' ? t : Date.parse(String(t || ''));
    const findAtOrBefore = (targetKey) => {
      let lo = 0, hi = bBars.length - 1, ans = -1;
      while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        if (toKey(bBars[mid].time) <= targetKey) { ans = mid; lo = mid + 1; }
        else hi = mid - 1;
      }
      return ans;
    };
    const bIdx = findAtOrBefore(toKey(cur.time));
    const bPrevIdx = findAtOrBefore(toKey(prev.time));
    if (bIdx < 0 || bPrevIdx < 0 || bIdx <= bPrevIdx) return null;
    const bNow = Number(bBars[bIdx]?.close), bPrev = Number(bBars[bPrevIdx]?.close);
    if (!finite(bNow) || !finite(bPrev) || bPrev <= 0) return null;

    const symRet = (cNow / cPrev - 1) * 100;
    const benchRet = (bNow / bPrev - 1) * 100;
    const rsPct = symRet - benchRet;
    const isLeader = rsPct > 0;
    return {
      symRetPct: symRet,
      benchRetPct: benchRet,
      rsPct,
      isLeader,
      tone: rsPct >= 3 ? 'ok' : isLeader ? 'info' : 'warn',
      label: `${isLeader ? '지수 우위' : '지수 열위'} RS ${rsPct >= 0 ? '+' : ''}${rsPct.toFixed(1)}%p`,
    };
  }

  /**
   * 실증 검증 규칙 3: 1R 고정(계좌 1% 손실) 포지션 사이징 및 20봉 평균 일변동폭(ADR%).
   * 백테스트 검증: 1R 사이징 적용 시 14종목 MDD 14.3% -> 10.8%, 고변동성 5종목 MDD 15.4% -> 9.7%.
   */
  function computeAdrPct(frame, idx, period = 20) {
    const bars = frame?.candles;
    if (!Array.isArray(bars) || idx < 5 || idx >= bars.length) return null;
    const start = Math.max(0, idx - period + 1);
    let sum = 0, cnt = 0;
    for (let k = start; k <= idx; k++) {
      const hi = Number(bars[k]?.high), lo = Number(bars[k]?.low);
      if (finite(hi) && finite(lo) && lo > 0 && hi >= lo) {
        sum += ((hi - lo) / lo) * 100;
        cnt++;
      }
    }
    return cnt >= 5 ? sum / cnt : null;
  }

  function computePositionSizing(currentPrice, stopPrice, opts = {}) {
    if (!finite(currentPrice) || !finite(stopPrice) || currentPrice <= 0 || stopPrice >= currentPrice) return null;
    const riskPct = finite(opts.riskPct) && opts.riskPct > 0 ? opts.riskPct : 1.0;
    const maxWeightPct = finite(opts.maxWeightPct) && opts.maxWeightPct > 0 ? opts.maxWeightPct : 25.0;
    const pilotRatio = finite(opts.pilotRatio) && opts.pilotRatio > 0 ? opts.pilotRatio : 0.3;
    const stopPct = ((currentPrice - stopPrice) / currentPrice) * 100;
    if (stopPct < 0.2) return null;
    const fullWeightPct = Math.min(maxWeightPct, (riskPct / stopPct) * 100);
    const pilotWeightPct = fullWeightPct * pilotRatio;
    return {riskPct, stopPct, fullWeightPct, pilotWeightPct};
  }

  return {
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
  };
});
