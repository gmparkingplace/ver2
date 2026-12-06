/* 차트 진입 로직 구조 시각화 + 기술적 차트 구조 요약 + 공급처 역할 배지.
 * 기존 entryEvaluation(obs)·frame 데이터를 읽기 전용으로 시각화하며 판단 규칙이나 API 계약을 바꾸지 않는다. */
(function () {
  'use strict';

  const $ = id => document.getElementById(id);
  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const finite = v => typeof v === 'number' && Number.isFinite(v);
  const fmtPrice = v => {
    if (!finite(v)) return '—';
    if (typeof fmtP === 'function') { try { return fmtP(v); } catch (_) {} }
    return v >= 100 ? v.toLocaleString('ko-KR', {maximumFractionDigits: 2}) : v.toFixed(2);
  };
  const fmtPct = (v, signed = true) => {
    if (!finite(v)) return '—';
    return `${signed && v > 0 ? '+' : ''}${v.toFixed(1)}%`;
  };
  const fmtNotional = (vol, midPrice) => {
    if (!finite(vol) || !finite(midPrice) || vol <= 0 || midPrice <= 0) return '';
    const amt = vol * midPrice;
    const isKrw = fmtPrice(1).startsWith('₩');
    if (isKrw) {
      if (amt >= 1e12) return `₩${(amt / 1e12).toFixed(1)}조`;
      if (amt >= 1e8) return `₩${Math.round(amt / 1e8).toLocaleString('ko-KR')}억`;
      if (amt >= 1e4) return `₩${Math.round(amt / 1e4).toLocaleString('ko-KR')}만`;
      return `₩${Math.round(amt).toLocaleString('ko-KR')}`;
    }
    if (amt >= 1e12) return `$${(amt / 1e12).toFixed(1)}T`;
    if (amt >= 1e9) return `$${(amt / 1e9).toFixed(1)}B`;
    if (amt >= 1e6) return `$${(amt / 1e6).toFixed(1)}M`;
    if (amt >= 1e3) return `$${(amt / 1e3).toFixed(0)}K`;
    return `$${Math.round(amt)}`;
  };
  const fmtVol = vol => {
    if (!finite(vol) || vol < 0) return '—';
    if (vol >= 1e9) return `${(vol / 1e9).toFixed(2)}B`;
    if (vol >= 1e6) return `${(vol / 1e6).toFixed(2)}M`;
    if (vol >= 1e3) return `${(vol / 1e3).toFixed(1)}K`;
    return String(Math.round(vol));
  };

  /* 공용 작은 '?' 클릭 팝업 유틸 */
  let activeInfoPop = null, activeInfoAnchor = null;
  function closeInfoPop() {
    if (activeInfoPop) { activeInfoPop.remove(); activeInfoPop = null; }
    activeInfoAnchor = null;
  }
  document.addEventListener('click', e => {
    if (activeInfoPop && !activeInfoPop.contains(e.target) && e.target !== activeInfoAnchor) closeInfoPop();
  });
  document.addEventListener('keydown', e => { if (e.key === 'Escape') closeInfoPop(); });
  function createInfoBtn(title, getLines) {
    const btn = el('button', 'miniInfoBtn', '?');
    btn.type = 'button';
    btn.setAttribute('aria-label', `${title} 설명 보기`);
    btn.title = `${title} 설명`;
    btn.onclick = e => {
      e.stopPropagation();
      if (activeInfoAnchor === btn) { closeInfoPop(); return; }
      closeInfoPop();
      const pop = el('div', 'miniInfoPopover');
      pop.setAttribute('role', 'dialog');
      pop.append(el('h4', null, title));
      const ul = el('ul');
      for (const line of (getLines() || [])) {
        if (!line) continue;
        ul.append(el('li', null, line));
      }
      pop.append(ul);
      document.body.append(pop);
      const r = btn.getBoundingClientRect();
      const pw = pop.offsetWidth || 300, ph = pop.offsetHeight || 120;
      const left = Math.max(12, Math.min(window.innerWidth - pw - 12, r.left));
      const top = r.bottom + ph + 10 < window.innerHeight ? r.bottom + 6 : Math.max(12, r.top - ph - 6);
      pop.style.left = `${left}px`;
      pop.style.top = `${top}px`;
      activeInfoPop = pop;
      activeInfoAnchor = btn;
    };
    return btn;
  }
  window.createMiniInfoBtn = createInfoBtn;

  function lineAt(frame, key, time) {
    const arr = frame?.lines?.[key];
    if (!Array.isArray(arr) || !arr.length) return null;
    for (let i = arr.length - 1; i >= 0; i--) {
      if (arr[i] && arr[i].time === time && finite(arr[i].value)) return arr[i].value;
    }
    return null;
  }

  function avgVolume20(candles, idx) {
    if (!Array.isArray(candles) || idx < 1) return null;
    const start = Math.max(0, idx - 20);
    let sum = 0, count = 0;
    for (let i = start; i < idx; i++) {
      const vol = Number(candles[i]?.volume);
      if (Number.isFinite(vol) && vol > 0) { sum += vol; count++; }
    }
    return count >= 5 ? sum / count : null;
  }

  function buildProviderBadges() {
    let strip = $('providerRoleStrip');
    if (!strip) {
      const titleline = document.querySelector('.titleline');
      if (!titleline) return null;
      strip = el('div', 'providerRoleStrip');
      strip.id = 'providerRoleStrip';
      strip.setAttribute('aria-label', '데이터 공급처 역할');
      const health = $('dataHealth');
      if (health) health.before(strip);
      else titleline.append(strip);
    }
    return strip;
  }

  function renderProviderBadges() {
    const strip = buildProviderBadges();
    if (!strip || typeof S === 'undefined') return;
    const sym = typeof curSym === 'function' ? curSym() : null;
    const frame = typeof frameOf === 'function' ? frameOf(sym) : null;
    const quote = typeof window.__tossQuote === 'function' ? window.__tossQuote() : null;
    const isIntra = typeof isIntraTF === 'function' ? isIntraTF(S.tf) : S.tf === 'H4';
    const tfName = typeof tfWord === 'function' ? tfWord() : S.tf;

    strip.replaceChildren();

    // 1) 과거봉/판단 공급처 배지
    const isCryptoSym = typeof S.symbol === 'string' && /-USD$/i.test(S.symbol);
    const src = frame?.source;
    const barLabel = isCryptoSym && src === 'yfinance' ? 'Binance' : src === 'yfinance' ? 'Yahoo' : src === 'toss' ? '토스' : (typeof serverMode !== 'undefined' && !serverMode ? '내장 자료' : '확인 중');
    const confirmed = frame?.confirmed === true;
    const barTone = src === 'yfinance' ? (confirmed ? 'ok' : 'warn') : src === 'toss' ? 'warn' : 'muted';
    const barSub = src === 'yfinance'
      ? (confirmed ? '확정봉' : '진행·지연 확인')
      : src === 'toss' ? '일정 미확정' : '저장';
    const barPill = el('span', `rolePill role-${barTone}`);
    barPill.append(el('span', 'roleDot'), el('strong', null, `${isIntra ? '분봉' : '봉'}(${tfName})`), el('span', 'roleSep', '·'), el('span', null, `${barLabel} ${barSub}`));
    barPill.title = isCryptoSym
      ? '암호화폐 과거 봉·지표·진입 판단은 Binance 공개 데이터 기준입니다(미상장 코인은 Yahoo 폴백).'
      : src === 'yfinance'
        ? '과거 봉·지표·진입 판단·스크리너는 Yahoo Finance 기준입니다(장중 지연 가능).'
        : src === 'toss'
          ? '현재 봉 공급처가 토스증권으로 설정되어 있습니다.'
          : '저장된 차트 자료를 표시 중입니다.';
    strip.append(barPill);

    // 2) 실시간 체결 공급처 배지
    const rtPill = el('span', 'rolePill');
    const rtInfo = typeof window.__tossState === 'function' ? window.__tossState() : null;
    const rtIsBinance = quote?.provider === 'binance' || rtInfo?.provider === 'binance' || isCryptoSym;
    const rtBrand = rtIsBinance ? 'Binance' : '토스';
    const rtConn = quote?.connection || (rtInfo?.symbol === S.symbol ? rtInfo.state : null);
    let rtTone = 'muted', rtText = '미연결';
    if (S.screenerReview || S.selectedAsOf) {
      rtText = '과거 시점 보기';
    } else if (quote && quote.fresh) {
      rtTone = 'live';
      const clock = typeof fmtClock === 'function' ? fmtClock(quote.timestamp) : '';
      rtText = `${rtBrand} 실시간 수신${clock ? ' · ' + clock : ''}`;
    } else if (rtConn === 'subscribed') {
      rtTone = quote ? 'live' : 'info';
      const clock = quote?.timestamp && typeof fmtClock === 'function' ? fmtClock(quote.timestamp) : '';
      rtText = clock ? `${rtBrand} 실시간 유지 · ${clock}` : `${rtBrand} 구독 연결됨 (첫 틱 대기)`;
    } else if (rtConn === 'connecting' || rtConn === 'reconnecting') {
      rtTone = 'warn';
      rtText = rtConn === 'reconnecting' ? `${rtBrand} 재연결 중` : `${rtBrand} 연결 중`;
    } else if (S.symbol && S.symbol.startsWith('^')) {
      rtText = '지수는 Yahoo 전용';
    } else {
      rtText = `${rtBrand} 실시간 대기`;
    }
    rtPill.classList.add(`role-${rtTone}`);
    rtPill.append(el('span', 'roleDot'), el('strong', null, '실시간'), el('span', 'roleSep', '·'), el('span', null, rtText));
    rtPill.title = rtIsBinance
      ? '암호화폐는 Binance 공개 WebSocket으로 현재가와 진행 중 캔들을 실시간 갱신합니다(5단계 판정은 확정봉 기준 유지).'
      : '상단 현재가는 토스 실시간 체결을 우선 표시하고, 미수신 시 Yahoo 확정 일봉 종가를 표시합니다.';
    strip.append(rtPill);

    // 연결·시세·가격관찰 상세 안내를 작은 '?' 팝업으로 집약
    strip.append(createInfoBtn('시세 · 공급처 상세', () => [
      $('dataHealth')?.textContent,
      $('realtimeLine')?.textContent,
      $('priceObservationLine')?.textContent,
      '과거 봉·확정봉 판정·스크리너는 Yahoo Finance, 실시간 현재가는 토스증권 체결을 사용합니다.',
    ]));
  }

  function ensureLogicPanel() {
    let panel = $('logicStructurePanel');
    if (panel) return panel;
    const verdict = $('verdictPanel');
    if (!verdict) return null;
    panel = el('section', 'logicStructurePanel');
    panel.id = 'logicStructurePanel';
    panel.setAttribute('aria-label', '진입 로직 구조 및 기술적 차트 분석');

    const head = el('div', 'logicHead');
    const titleWrap = el('div', 'logicTitleWrap');
    titleWrap.append(
      el('h2', 'logicTitle', '진입 로직 구조'),
      el('span', 'logicBadge', ''),
      createInfoBtn('진입 로직 · 손익비 안내', () => [
        '추세추종은 20봉 고점 돌파 + SMA20>60 + 거래량 1.2x + 추격 상한 이내를 확인합니다.',
        '저점 매수는 하단 지지선/R·H 반등 구조를 기준으로 하며 상단 매물대는 1차 목표로 분리합니다.',
        '손익비(R:R) = (1차 저항/목표가 - 현재가) ÷ (현재가 - 손절 참고가). 보통 1.5R 이상을 유리한 자리로 봅니다.',
      ])
    );
    titleWrap.children[1].id = 'logicStrategyBadge';
    const gateSummary = el('span', 'logicGateSummary', '');
    gateSummary.id = 'logicGateSummary';
    head.append(titleWrap, gateSummary);

    const gaugeWrap = el('div', 'logicGaugeWrap');
    gaugeWrap.id = 'logicGaugeWrap';

    const schabackerStrip = el('div', 'schabackerStrip');
    schabackerStrip.id = 'schabackerStrip';

    const lampBar = el('div', 'logicLampBar');
    lampBar.id = 'logicLampBar';
    lampBar.setAttribute('aria-label', '단계별 조건 점등 현황');

    const grid = el('div', 'logicCheckGrid');
    grid.id = 'logicCheckGrid';

    const mtfPanel = el('div', 'h4MtfPanel');
    mtfPanel.id = 'h4MtfPanel';
    mtfPanel.hidden = true;
    const mtfHead = el('div', 'h4MtfHead');
    const mtfLeft = el('div', 'h4MtfLeft');
    const mtfTitle = el('span', 'h4MtfTitle', '4H 하위봉 선행 로그 (15m · 1h)');
    const mtfState = el('span', 'h4MtfState', '대기');
    mtfState.id = 'h4MtfState';
    const mtfTouch = el('span', 'h4LiveTouch', '');
    mtfTouch.id = 'h4LiveTouchBadge';
    mtfTouch.hidden = true;
    mtfLeft.append(
      mtfTitle,
      mtfState,
      mtfTouch,
      createInfoBtn('4H 하위봉 선행 로그 안내', () => [
        '4시간봉(H4)은 큰 추세·지지·저항 구간을 담당하고, 15분봉·1시간봉은 마감 전 선행 돌파·스프링·이탈 경고를 먼저 포착합니다.',
        '토스 실시간 체결가가 4H 돌파선 또는 무효화선에 도달하면 상단 배지와 우하단 토스트로 즉시 알려줍니다.',
        '요청 한도 보호를 위해 4시간봉 화면을 볼 때만 1시간봉 → 15분봉 순으로 가볍게 조회합니다.',
      ])
    );
    const mtfRefresh = el('button', 'h4MtfRefresh', '하위봉 갱신');
    mtfRefresh.type = 'button';
    mtfRefresh.id = 'h4MtfRefresh';
    mtfHead.append(mtfLeft, mtfRefresh);
    const mtfList = el('ul', 'h4MtfList');
    mtfList.id = 'h4MtfList';
    mtfPanel.append(mtfHead, mtfList);

    const structDetails = el('details', 'techStructAccordion');
    structDetails.id = 'techStructAccordion';
    const structSum = el('summary', 'techStructSummary');
    structSum.append(
      el('span', 'techStructLabel', '기술적 차트 구조'),
      el('span', 'techStructPreview', '분석 중…')
    );
    structSum.lastChild.id = 'techStructPreview';
    const structBody = el('div', 'techStructBody');
    structBody.id = 'techStructBody';
    structDetails.append(structSum, structBody);

    panel.append(head, gaugeWrap, schabackerStrip, lampBar, grid, mtfPanel, structDetails);
    verdict.after(panel);
    return panel;
  }

  function renderGauge(container, {close, stop, stopLabel = '손절 참고', refPrice, chaseLimit, refLabel, livePrice, target1, measuredTarget = null}) {
    container.replaceChildren();
    const current = finite(livePrice) ? livePrice : close;
    if (!finite(current)) return;

    const points = [stop, refPrice, chaseLimit, current].filter(finite);
    if (points.length < 2) return;

    const minV = Math.min(...points);
    const maxV = Math.max(...points);
    const pad = Math.max((maxV - minV) * 0.14, current * 0.015, 1e-6);
    const lo = minV - pad;
    const hi = maxV + pad;
    const pctOf = v => Math.max(2, Math.min(98, ((v - lo) / (hi - lo)) * 100));

    const header = el('div', 'gaugeHeader');
    const distRef = finite(refPrice) ? ((current / refPrice - 1) * 100) : null;
    const distStop = finite(stop) ? ((current / stop - 1) * 100) : null;
    const zoneLabel = finite(stop) && current < stop
      ? {text: '저점 이탈 구간', tone: 'danger'}
      : finite(chaseLimit) && current > chaseLimit
        ? {text: '추격 주의 구간', tone: 'warn'}
        : finite(refPrice) && current >= refPrice
          ? {text: '진입 적정 구간', tone: 'ok'}
          : {text: '돌파·진입 대기 구간', tone: 'neutral'};

    const leftGroup = el('span', 'logicTitleWrap');
    leftGroup.append(el('span', `gaugeZonePill zone-${zoneLabel.tone}`, zoneLabel.text));
    // 손익비(R:R) & 1차 목표가 배지
    const rrInfo = window.ChartSignalMath?.computeRiskReward(current, stop, target1);
    if (rrInfo) {
      leftGroup.append(el('span', `rrPill rr-${rrInfo.grade}`, `1차 목표 ${fmtPrice(target1)} (${fmtPct(rrInfo.rewardPct)}) · 손익비 ${rrInfo.rr.toFixed(1)}R`));
    }

    header.append(
      leftGroup,
      el('span', 'gaugeMeta', [
        finite(livePrice) ? `실시간 ${fmtPrice(livePrice)}` : `기준 종가 ${fmtPrice(close)}`,
        distRef != null ? `${refLabel} 대비 ${fmtPct(distRef)}` : null,
        distStop != null ? `손절선 여유 ${fmtPct(distStop)}` : null,
      ].filter(Boolean).join(' · '))
    );

    const track = el('div', 'gaugeTrack');
    // 구간 컬러 세그먼트 (손절 아래: 빨강, 대기: 파랑/중성, 진입 적정: 초록, 추격: 주황)
    const stopP = finite(stop) ? pctOf(stop) : 0;
    const refP = finite(refPrice) ? pctOf(refPrice) : 50;
    const chaseP = finite(chaseLimit) ? pctOf(chaseLimit) : 100;

    if (finite(stop)) {
      const seg = el('div', 'gaugeSeg seg-danger');
      seg.style.left = '0%'; seg.style.width = `${stopP}%`;
      track.append(seg);
    }
    if (finite(refPrice)) {
      const start = finite(stop) ? stopP : 0;
      const seg = el('div', 'gaugeSeg seg-wait');
      seg.style.left = `${start}%`; seg.style.width = `${Math.max(0, refP - start)}%`;
      track.append(seg);
    }
    if (finite(refPrice) && finite(chaseLimit) && chaseP > refP) {
      const seg = el('div', 'gaugeSeg seg-ok');
      seg.style.left = `${refP}%`; seg.style.width = `${chaseP - refP}%`;
      track.append(seg);
    }
    if (finite(chaseLimit)) {
      const seg = el('div', 'gaugeSeg seg-warn');
      seg.style.left = `${chaseP}%`; seg.style.width = `${Math.max(0, 100 - chaseP)}%`;
      track.append(seg);
    }

    // 기준 눈금 마커
    const addTick = (val, cls, title) => {
      if (!finite(val)) return;
      const tick = el('div', `gaugeTick ${cls}`);
      tick.style.left = `${pctOf(val)}%`;
      tick.title = title;
      track.append(tick);
    };
    addTick(stop, 'tick-stop', `손절 참고 ${fmtPrice(stop)}`);
    addTick(refPrice, 'tick-ref', `${refLabel} ${fmtPrice(refPrice)}`);
    addTick(chaseLimit, 'tick-chase', `추격 상한 ${fmtPrice(chaseLimit)}`);

    // 현재가 도트
    const dot = el('div', `gaugeDot zone-${zoneLabel.tone}`);
    dot.style.left = `${pctOf(current)}%`;
    dot.title = `현재 ${fmtPrice(current)}`;
    track.append(dot);

    const labels = el('div', 'gaugeLabels');
    const addLbl = (k, v, tone) => {
      if (!finite(v)) return;
      const item = el('span', `gaugeLbl ${tone ? 'lbl-' + tone : ''}`);
      item.append(el('span', 'lblKey', k), el('strong', 'lblVal', fmtPrice(v)));
      labels.append(item);
    };
    addLbl(stopLabel, stop, 'danger');
    addLbl(refLabel, refPrice, 'ok');
    addLbl('추격 상한', chaseLimit, 'warn');
    if (finite(measuredTarget) && measuredTarget > current) {
      addLbl('측정 갭 목표', measuredTarget, 'ok');
    }

    container.append(header, track, labels);
  }

  function makeCheckCard({title, status, value, detail, progress = null, isCurrent = false, stepNum = null, waitTag = ''}) {
    const card = el('div', `logicCheckCard st-${status}${isCurrent ? ' is-current' : ''}`);
    const top = el('div', 'logicCheckTop');
    const icon = status === 'pass' ? '✓' : status === 'fail' ? '✕' : status === 'warn' ? '!' : '·';
    const left = el('span', 'logicCheckTopLeft');
    left.append(el('span', `logicIcon st-${status}`, icon), el('span', 'logicCheckName', title));
    const badgeText = waitTag
      || (isCurrent
        ? (status === 'fail' ? '여기서 보류' : status === 'warn' ? '확인 중' : '현재 대기')
        : status === 'pass' ? '점등 · 통과' : status === 'fail' ? '미충족' : status === 'warn' ? '주의' : '대기');
    const badge = el('span', `logicStepBadge st-${status}${isCurrent ? ' is-current' : ''}`, badgeText);
    top.append(left, badge);
    const val = el('div', 'logicCheckVal', value);
    const sub = el('div', 'logicCheckSub', detail);
    card.append(top, val, sub);
    if (progress !== null) {
      const bar = el('div', 'logicMiniBar');
      const fill = el('div', `logicMiniFill st-${status}`);
      fill.style.width = `${Math.max(4, Math.min(100, Math.round(progress * 100)))}%`;
      bar.append(fill);
      card.append(bar);
    }
    return card;
  }

  function collectTechnicalStructure(frame, idx, close) {
    const bar = frame.candles[idx];
    const time = bar.time;
    const sma20 = lineAt(frame, 'sma20', time);
    const sma60 = lineAt(frame, 'sma60', time);
    const sma120 = lineAt(frame, 'sma120', time);
    const sma200 = lineAt(frame, 'sma200', time);

    let maAlignment = '이평선 자료 부족';
    let maTone = 'neutral';
    if (finite(sma20) && finite(sma60)) {
      if (finite(sma120) && finite(sma200)) {
        if (sma20 > sma60 && sma60 > sma120 && sma120 > sma200) { maAlignment = '완전 정배열 (20>60>120>200)'; maTone = 'pass'; }
        else if (sma20 < sma60 && sma60 < sma120 && sma120 < sma200) { maAlignment = '완전 역배열 (20<60<120<200)'; maTone = 'fail'; }
        else if (sma20 > sma60) { maAlignment = '단기 상승 전환 (20>60)'; maTone = 'pass'; }
        else { maAlignment = '단기 하락·혼조 (20<60)'; maTone = 'warn'; }
      } else {
        maAlignment = sma20 > sma60 ? '상승 배열 (SMA20 > SMA60)' : '하락 배열 (SMA20 < SMA60)';
        maTone = sma20 > sma60 ? 'pass' : 'fail';
      }
    }

    // 지지·저항 후보 수집 (frame.levels + don_hi/don_lo)
    const levels = [];
    const rawLevels = frame.levels;
    if (rawLevels && typeof rawLevels === 'object') {
      for (const [k, v] of Object.entries(rawLevels)) {
        const num = typeof v === 'number' ? v : Number(v?.price);
        if (finite(num) && num > 0) levels.push({label: k, price: num});
      }
    }
    const st = frame.state?.[idx] || {};
    if (finite(st.don_hi)) levels.push({label: '20봉 고점', price: st.don_hi});
    if (finite(st.don_lo)) levels.push({label: '10봉 저점', price: st.don_lo});

    const supports = levels.filter(l => l.price < close).sort((a, b) => b.price - a.price);
    const resistances = levels.filter(l => l.price > close).sort((a, b) => a.price - b.price);

    // 중복 근접 레벨 제거
    const dedupe = arr => {
      const out = [];
      for (const item of arr) {
        if (out.every(x => Math.abs(x.price - item.price) / close > 0.004)) out.push(item);
        if (out.length >= 2) break;
      }
      return out;
    };
    const nearSup = dedupe(supports);
    const nearRes = dedupe(resistances);

    // 활성 패턴 요약
    const patterns = [];
    const p = frame.patterns;
    if (p && typeof p === 'object') {
      if (p.flag?.active?.length) patterns.push(`플래그 ${p.flag.active.length}건`);
      if (p.triangle?.active?.length) patterns.push(`삼각수렴 ${p.triangle.active.length}건`);
      if (p.structure?.active?.length) patterns.push(`구조 패턴 ${p.structure.active.length}건`);
      if (p.horizontal?.active?.length) patterns.push(`수평 돌파 ${p.horizontal.active.length}건`);
    }

    return {
      maAlignment, maTone,
      mas: [
        {name: 'SMA 20', v: sma20}, {name: 'SMA 60', v: sma60},
        {name: 'SMA 120', v: sma120}, {name: 'SMA 200', v: sma200},
      ],
      nearSup, nearRes, patterns,
    };
  }

  function renderLogicPanel(obs) {
    renderProviderBadges();
    const panel = ensureLogicPanel();
    if (!panel) return;
    const entry = typeof entryEvaluation === 'function' ? entryEvaluation(obs) : null;
    const frame = obs?.f;
    if (!frame || !Array.isArray(frame.candles) || !frame.candles.length || !entry) {
      panel.hidden = true;
      return;
    }
    panel.hidden = false;

    const idx = entry.index >= 0 && entry.index < frame.candles.length ? entry.index : (obs.oi ?? frame.candles.length - 1);
    const bar = frame.candles[idx];
    const close = Number(bar?.close);
    const st = frame.state?.[idx] || {};
    const time = bar?.time;
    const quote = typeof window.__tossQuote === 'function' ? window.__tossQuote() : null;
    const livePrice = (!S.selectedAsOf && !S.screenerReview && quote && quote.connection === 'subscribed' && quote.enabled === true && finite(quote.price) && quote.price > 0) ? quote.price : null;

    // 전략 배지 및 게이트 요약
    const low = entry.family === 'low';
    const stratText = low
      ? `저점 매수 · ${(entry.selected || []).join('·')}`
      : `추세추종 · ${(entry.selected || []).join('·')}${entry.selected?.length > 1 ? (entry.mode === 'any' ? ' (OR)' : ' (AND)') : ''}`;
    $('logicStrategyBadge').textContent = `${stratText} · 기준 ${typeof fmtT === 'function' ? fmtT(time) : time}`;

    const gateEl = $('logicGateSummary');
    gateEl.textContent = entry.code === 'blocked' ? '게이트 보류' : entry.code === 'candidate' ? '진입 조건 충족' : entry.code === 'chase' ? '추격 상한 초과' : entry.code === 'avoid' ? '이탈·주의' : entry.label;
    gateEl.dataset.code = entry.code;

    // 가격 위치 게이지 계산 — 전략군(추세추종 vs 저점 매수)에 따라 기준선과 구간을 명확히 분리
    const recent10 = frame.candles.slice(Math.max(0, idx - 9), idx + 1);
    const low10 = recent10.length ? Math.min(...recent10.map(b => Number(b.low)).filter(finite)) : null;
    const atr = finite(st.atr14) && st.atr14 > 0 ? st.atr14 : null;
    const maxAtr = Number.isFinite(entry.maxAtr) ? entry.maxAtr : 0.5;
    const curCode = String(frame.symbol || S.symbol || '');
    const isKrwSym = /\.(KS|KQ)$|^\^K[SQ]/i.test(curCode);
    const benchSym = isKrwSym ? '^KS11' : 'QQQ';
    const benchObj = (S.tf === 'D' && curCode && curCode !== benchSym)
      ? ((typeof LIVE_D !== 'undefined' && LIVE_D[benchSym]) || (typeof EXP !== 'undefined' && EXP.symbols?.[benchSym]) || null)
      : null;
    const benchFrame = benchObj && typeof frameOf === 'function' ? frameOf(benchObj) : benchObj;
    const benchLastTime = benchFrame?.candles?.at(-1)?.time ?? '';
    const marketCtxText = ($('marketContext')?.textContent || $('marketContextBadge')?.textContent || '');
    const marketBearish = /약세|하락|위험|경계|급락/.test(marketCtxText);

    // 종목별 분석 결과 LRU 캐시 조회 (동일 봉·OHLCV·전략 상태에서는 반복 계산 생략)
    const cacheKey = `${curCode}|${S.tf}|${idx}|${frame.candles.length}|${bar?.time ?? ''}|${bar?.high ?? ''}|${bar?.low ?? ''}|${bar?.close ?? ''}|${bar?.volume ?? ''}|${low ? 'L' : 'T'}|${entry.code}|${entry.referencePrice ?? ''}|${entry.invalidationPrice ?? ''}|${marketBearish ? 1 : 0}|${benchLastTime}`;
    let cached = getCachedAnalytics(cacheKey);
    if (!cached) {
      const struct = collectTechnicalStructure(frame, idx, close);
      let stop, refPrice, chaseLimit, refLabel, zoneBandLabel;
      if (low) {
        const supFloor = struct.nearSup[0]?.price ?? low10 ?? (finite(st.don_lo) ? st.don_lo : null);
        stop = finite(entry.invalidationPrice)
          ? entry.invalidationPrice
          : (finite(supFloor) && finite(atr) ? supFloor - 0.5 * atr : supFloor);
        refPrice = finite(entry.referencePrice) ? entry.referencePrice : supFloor;
        chaseLimit = finite(entry.chaseLimit)
          ? entry.chaseLimit
          : (finite(refPrice) && finite(atr) ? refPrice + Math.max(0.8, maxAtr) * atr : null);
        refLabel = finite(entry.referencePrice) ? '반등·돌파 기준' : '저점 지지 기준';
        zoneBandLabel = '저점 매수 구간';
      } else {
        stop = low10 != null && atr != null ? Math.max(low10, close - 2 * atr) : (low10 ?? (finite(st.don_lo) ? st.don_lo : null));
        refPrice = finite(entry.referencePrice) ? entry.referencePrice : (finite(st.don_hi) ? st.don_hi : null);
        chaseLimit = finite(entry.chaseLimit) ? entry.chaseLimit : (finite(refPrice) && finite(atr) ? refPrice + maxAtr * atr : null);
        refLabel = finite(entry.referencePrice) ? '신호 기준가' : '20봉 고점 돌파선';
        zoneBandLabel = '돌파 진입 구간';
      }
      const math = window.ChartSignalMath || {};
      const classifiedGaps = typeof math.classifyGaps === 'function' ? math.classifyGaps(frame, idx, {fmtPrice}) : [];
      const paSignals = typeof math.detectPriceActionSignals === 'function' ? math.detectPriceActionSignals(frame, idx, fmtPrice) : [];
      const trailingStop = typeof math.computeStructuralTrailingStop === 'function'
        ? math.computeStructuralTrailingStop(frame, idx, {baseStop: stop, isKrw: isKrwSym, classifiedGaps})
        : null;
      const effectiveStop = trailingStop ? trailingStop.stop : stop;
      const breakoutQuality = typeof math.evaluateBreakoutQuality === 'function'
        ? math.evaluateBreakoutQuality(frame, idx, {
            refPrice: entry.code === 'avoid' ? (low10 ?? effectiveStop) : refPrice,
            side: entry.code === 'avoid' ? 'down' : 'up',
            paSignals,
            classifiedGaps,
          })
        : null;
      const polarity = typeof math.analyzePolarityAndEndRun === 'function'
        ? math.analyzePolarityAndEndRun(frame, idx, {marketBearish})
        : {flippedSupports: [], halfRetracement: null, endRun: null};
      const ext50 = typeof math.computeExtensionFromSma50 === 'function' ? math.computeExtensionFromSma50(frame, idx) : null;
      const rs = (benchFrame && typeof math.computeRelativeStrength === 'function')
        ? math.computeRelativeStrength(frame, idx, benchFrame, 20)
        : null;
      const adrPct = typeof math.computeAdrPct === 'function' ? math.computeAdrPct(frame, idx, 20) : null;
      const trend = computeTrendGeometry(frame.candles, idx);
      cached = {
        struct, stop, effectiveStop, refPrice, chaseLimit, refLabel, zoneBandLabel,
        classifiedGaps, paSignals, trailingStop, breakoutQuality, polarity,
        ext50, rs, adrPct, trend,
      };
      setCachedAnalytics(cacheKey, cached);
    }

    const {
      struct, effectiveStop, refPrice, chaseLimit, refLabel, zoneBandLabel,
      classifiedGaps, paSignals, trailingStop, breakoutQuality, polarity,
      ext50, rs, adrPct, trend,
    } = cached;
    const stopLabel = trailingStop?.upgraded
      ? (trailingStop.roundAdjusted ? '트레일링 보호(2봉·마디회피)' : '트레일링 보호(2봉 이격)')
      : (trailingStop?.roundAdjusted ? '손절 참고(마디 회피)' : '손절 참고');
    const activeRunaway = [...classifiedGaps].reverse().find(g => g.kind === 'runaway' && g.dir === 'up' && !g.filled && finite(g.measuredTarget));
    const activeExhaustion = [...classifiedGaps].reverse().find(g => g.kind === 'exhaustion' && idx - g.i <= 5);

    const target1 = struct.nearRes[0]?.price ?? null;
    renderGauge($('logicGaugeWrap'), {
      close,
      stop: effectiveStop,
      stopLabel,
      refPrice,
      chaseLimit,
      refLabel,
      livePrice,
      target1,
      measuredTarget: activeRunaway?.measuredTarget ?? null,
    });

    // 샤바커 핵심 시그널 칩 스트립 (활성 항목이 있을 때만 간결하게 표시)
    const schStrip = $('schabackerStrip');
    const curPx = finite(livePrice) ? livePrice : close;
    const sizing = window.ChartSignalMath?.computePositionSizing ? window.ChartSignalMath.computePositionSizing(curPx, effectiveStop) : null;
    if (schStrip) {
      schStrip.replaceChildren();
      const addSchTag = (text, tone, title) => {
        const tag = el('span', `schTag tone-${tone}`, text);
        if (title) tag.title = title;
        schStrip.append(tag);
      };
      if (polarity.endRun?.active) {
        addSchTag(polarity.endRun.label, 'danger', polarity.endRun.detail);
      }
      if (activeExhaustion) {
        addSchTag('소진 갭 주의', 'danger', activeExhaustion.note);
      }
      if (breakoutQuality && breakoutQuality.grade !== 'none') {
        addSchTag(breakoutQuality.label, breakoutQuality.tone, breakoutQuality.note);
      }
      if (trailingStop?.upgraded) {
        addSchTag(
          `트레일링 상향 ${fmtPrice(trailingStop.stop)}`,
          'info',
          `${trailingStop.anchorKind === 'gap' ? '미충족 갭' : '스윙 저점'}(${fmtPrice(trailingStop.anchorPrice)}) 이후 2봉 이격 확정으로 보호선 상향${trailingStop.roundAdjusted ? ` · 마디(${fmtPrice(trailingStop.avoidedRound)}) 회피` : ''}`
        );
      }
      const recentRev = [...paSignals].reverse().find(s => (s.kind === 'reversal-bottom' || s.kind === 'reversal-top') && idx - s.i <= 3);
      if (recentRev) {
        addSchTag(recentRev.label, recentRev.tone === 'ok' ? 'ok' : 'danger', recentRev.reason);
      }
      if (polarity.flippedSupports[0]) {
        const fs = polarity.flippedSupports[0];
        addSchTag(`구 저항→지지 ${fmtPrice(fs.price)}`, 'ok', `과거 ${fs.touches}회 저항 구간이 돌파 후 지지선으로 전환됨`);
      }
      if (ext50 && ext50.grade !== 'healthy') {
        addSchTag(ext50.label, ext50.tone, ext50.note);
      }
      if (rs) {
        addSchTag(
          rs.label,
          rs.tone,
          `최근 20일 수익률 ${rs.symRetPct >= 0 ? '+' : ''}${rs.symRetPct.toFixed(1)}% vs ${benchSym} ${rs.benchRetPct >= 0 ? '+' : ''}${rs.benchRetPct.toFixed(1)}%`
        );
      }
      if (sizing) {
        const adrTxt = finite(adrPct) ? ` · ADR ${adrPct.toFixed(1)}%` : '';
        addSchTag(
          `1R 비중 ${Math.round(sizing.fullWeightPct)}% (Pilot ${Math.round(sizing.pilotWeightPct)}%)${adrTxt}`,
          'info',
          `계좌 1% 손실 고정(손절폭 -${sizing.stopPct.toFixed(1)}%) 기준 최대 비중 ${sizing.fullWeightPct.toFixed(1)}% (상한 25%), 선발대 30% = ${sizing.pilotWeightPct.toFixed(1)}%`
        );
      }
      window.__lastSchMetrics = {ext50, rs, sizing};
    }

    // 조건 체크리스트 조립 (현재 멈춰 있는 단계를 자동 강조)
    const grid = $('logicCheckGrid');
    grid.replaceChildren();
    const steps = [];

    // 1. 데이터·확정 게이트
    const gatePass = entry.code !== 'blocked';
    const gateStatus = gatePass ? (entry.provisional ? 'warn' : 'pass') : 'fail';
    const gateVal = entry.judgmentMode === 'closed-confirmed' ? '확정봉 완료'
      : entry.judgmentMode === 'live-snapshot' ? '장중 잠정'
      : entry.judgmentMode === 'historical' ? '과거 복기'
      : '판단 보류';
    steps.push({
      title: '1. 자료·장 상태', shortName: '자료',
      status: gateStatus, value: gateVal, detail: entry.modeMessage || '확인 중',
      waitTag: gateStatus === 'pass' ? '점등 · 확정' : gateStatus === 'warn' ? '확정 대기' : '자료 보류',
      progress: gatePass ? (entry.provisional ? 0.65 : 1) : 0.15,
    });

    if (low) {
      let n = 2;
      for (const r of (entry.rows || [])) {
        const stCode = r.signal === 'entry' || r.code === 'candidate' ? 'pass' : r.signal === 'exit' || r.code === 'avoid' ? 'fail' : 'wait';
        steps.push({
          title: `${n++}. ${r.name || r.id}`, shortName: r.id || `조건${n - 1}`,
          status: stCode, value: r.label || '대기', detail: r.rule || '',
          waitTag: stCode === 'pass' ? '점등 · 충족' : stCode === 'fail' ? '이탈 주의' : '조건 대기',
          progress: stCode === 'pass' ? 1 : stCode === 'fail' ? 0.2 : 0.45,
        });
      }
    } else {
      // 2. 추세 정렬 (SMA20 > SMA60)
      const sma20 = lineAt(frame, 'sma20', time);
      const sma60 = lineAt(frame, 'sma60', time);
      if (finite(sma20) && finite(sma60)) {
        const spread = (sma20 / sma60 - 1) * 100;
        const ok = sma20 > sma60;
        steps.push({
          title: '2. 추세 (SMA20>60)', shortName: '추세', status: ok ? 'pass' : 'fail',
          value: `${ok ? '상승 정렬' : '역배열'} (${fmtPct(spread)})`,
          detail: `20일 ${fmtPrice(sma20)} / 60일 ${fmtPrice(sma60)}`,
          waitTag: ok ? '점등 · 정배열' : '정배열 대기',
          progress: ok ? 1 : Math.max(0.08, Math.min(0.92, 1 + spread / 15)),
        });
      } else {
        steps.push({title: '2. 추세 (SMA20>60)', shortName: '추세', status: 'wait', value: '이력 부족', detail: '60봉 이상 필요', waitTag: '이력 대기', progress: 0.1});
      }

      // 3. 20봉 고점 돌파 (C/F 기준)
      const donHi = finite(st.don_hi) ? st.don_hi : null;
      if (donHi != null && finite(close)) {
        const diff = (close / donHi - 1) * 100;
        const ok = close > donHi;
        steps.push({
          title: '3. 돌파 (20봉 고점)', shortName: '돌파', status: ok ? 'pass' : 'wait',
          value: ok ? `돌파 (${fmtPct(diff)})` : `${fmtPct(diff)} 아래`,
          detail: `기준선 ${fmtPrice(donHi)} · 종가 ${fmtPrice(close)}`,
          waitTag: ok ? '점등 · 돌파' : '돌파 대기',
          progress: ok ? 1 : Math.max(0.08, Math.min(0.95, 1 + diff / 15)),
        });
      } else {
        steps.push({title: '3. 돌파 (20봉 고점)', shortName: '돌파', status: 'wait', value: '계산 대기', detail: '직전 20봉 필요', waitTag: '돌파 대기', progress: 0.1});
      }

      // 4. 거래량 배수 (F 전략 1.2x)
      const avgVol = avgVolume20(frame.candles, idx);
      const curVol = Number(bar?.volume);
      if (finite(avgVol) && avgVol > 0 && finite(curVol)) {
        const ratio = curVol / avgVol;
        const ok = ratio >= 1.2;
        steps.push({
          title: '4. 거래량 (1.2x)', shortName: '거래량', status: ok ? 'pass' : 'wait',
          value: `${ratio.toFixed(2)}x`,
          detail: ok ? '20일 평균 대비 증가 충족' : '20일 평균 대비 거래량 부족',
          waitTag: ok ? '점등 · 1.2x+' : '1.2x 대기',
          progress: Math.min(1, ratio / 1.2),
        });
      } else {
        steps.push({title: '4. 거래량', shortName: '거래량', status: 'wait', value: '자료 없음', detail: '20일 평균 거래량 미확인', waitTag: '거래량 대기', progress: 0.1});
      }

      // 5. 모멘텀 & 이탈 방어
      const rsi = finite(st.rsi14) ? st.rsi14 : null;
      const donLo = finite(st.don_lo) ? st.don_lo : null;
      const belowLow = donLo != null && finite(close) && close < donLo;
      const st5 = belowLow ? 'fail' : (rsi != null && rsi >= 50 ? 'pass' : 'wait');
      steps.push({
        title: '5. 이탈 방어·RSI', shortName: '이탈·RSI', status: st5,
        value: belowLow ? '10봉 저점 이탈' : (rsi != null ? `RSI ${rsi.toFixed(1)}` : '확인 중'),
        detail: donLo != null ? `10봉 저점 ${fmtPrice(donLo)} (${fmtPct((close / donLo - 1) * 100)})` : '10봉 저점 계산 중',
        waitTag: belowLow ? '저점 이탈' : st5 === 'pass' ? '점등 · 방어' : 'RSI 50+ 대기',
        progress: belowLow ? 0.1 : (rsi != null ? Math.min(1, rsi / 70) : 0.5),
      });
    }

    // 현재 멈춰 있는 첫 번째 미통과 단계를 찾아 시각적으로 강조
    const passCount = steps.filter(s => s.status === 'pass').length;
    const allLit = steps.length > 0 && passCount === steps.length;
    const firstBlockedIdx = steps.findIndex(s => s.status !== 'pass');
    const currentIdx = firstBlockedIdx >= 0 ? firstBlockedIdx : steps.length - 1;
    gateEl.textContent = allLit
      ? `${passCount}/${steps.length} 전체 점등 · 진입 준비`
      : `${passCount}/${steps.length} 점등 · ${steps[firstBlockedIdx].shortName || steps[firstBlockedIdx].title} 대기`;

    // 5단계 LED 점등 바 렌더링 (5개 불이 다 들어오면 진입 신호 점등)
    const lampBar = $('logicLampBar');
    if (lampBar) {
      lampBar.replaceChildren();
      const lampsRow = el('div', 'lampTrack');
      steps.forEach((step, i) => {
        const isLit = step.status === 'pass';
        const isCurr = i === currentIdx && firstBlockedIdx >= 0;
        const stateCls = isLit ? 'is-lit' : isCurr ? (step.status === 'fail' ? 'is-blocked' : 'is-curr') : 'is-off';
        const node = el('div', `lampNode ${stateCls}`);
        const bulb = el('span', 'lampBulb', String(i + 1));
        const meta = el('div', 'lampMeta');
        meta.append(
          el('span', 'lampName', step.shortName || `${i + 1}단계`),
          el('span', 'lampState', isLit ? '점등' : (step.waitTag || '대기'))
        );
        node.append(bulb, meta);
        lampsRow.append(node);
        if (i < steps.length - 1) {
          lampsRow.append(el('span', `lampRail${isLit ? ' is-lit' : ''}`));
        }
      });
      const ignition = el('div', `lampIgnition${allLit ? ' is-ready' : ''}`);
      ignition.append(
        el('span', 'ignitionDot'),
        el('span', 'ignitionTxt', allLit ? `진입 점등 (${passCount}/${steps.length})` : `진입 대기 (${passCount}/${steps.length})`)
      );
      lampBar.append(lampsRow, ignition);
    }

    steps.forEach((step, i) => {
      grid.append(makeCheckCard({...step, isCurrent: i === currentIdx && firstBlockedIdx >= 0, stepNum: i + 1}));
    });

    // 상세 분석 드로어(#groupEntry) 등급 통일 + 자연어 로직 해설 카드 갱신
    const lastSch = window.__lastSchMetrics || {};
    renderDetailNarrative({
      symName: $('symbolTitle')?.textContent?.trim() || frame.symbol || S.symbol || '',
      entry,
      low,
      steps,
      passCount,
      allLit,
      close,
      refPrice,
      stop: effectiveStop,
      target1,
      rrInfo: window.ChartSignalMath?.computeRiskReward ? window.ChartSignalMath.computeRiskReward(finite(livePrice) ? livePrice : close, effectiveStop, target1) : null,
      sizing: lastSch.sizing || null,
      rs: lastSch.rs || null,
      ext50: lastSch.ext50 || null,
      breakoutQuality,
      polarity,
      activeExhaustion,
    });

    // 기술적 차트 구조 요약 아코디언 (위에서 계산한 struct 재사용)
    const previewParts = [struct.maAlignment];
    if (struct.nearRes[0]) previewParts.push(`저항 ${fmtPrice(struct.nearRes[0].price)} (${fmtPct((struct.nearRes[0].price / close - 1) * 100)})`);
    if (struct.nearSup[0]) previewParts.push(`지지 ${fmtPrice(struct.nearSup[0].price)} (${fmtPct((struct.nearSup[0].price / close - 1) * 100)})`);
    if (struct.patterns.length) previewParts.push(struct.patterns.join(' · '));
    $('techStructPreview').textContent = previewParts.join(' · ');

    const body = $('techStructBody');
    body.replaceChildren();

    const maGroup = el('div', 'structCol');
    maGroup.append(el('h3', null, '이평선 위치 (현재가 대비)'));
    const maList = el('ul', 'structList');
    for (const m of struct.mas) {
      const li = el('li');
      const diff = finite(m.v) ? ((close / m.v - 1) * 100) : null;
      li.append(
        el('span', 'sKey', m.name),
        el('span', 'sVal', finite(m.v) ? `${fmtPrice(m.v)} (${fmtPct(diff)})` : '이력 부족')
      );
      maList.append(li);
    }
    maGroup.append(maList);

    const srGroup = el('div', 'structCol');
    srGroup.append(el('h3', null, '주요 지지 · 저항 거리'));
    const srList = el('ul', 'structList');
    for (const r of struct.nearRes) {
      const li = el('li', 'sRes');
      li.append(el('span', 'sKey', `저항 · ${r.label}`), el('span', 'sVal', `${fmtPrice(r.price)} (${fmtPct((r.price / close - 1) * 100)})`));
      srList.append(li);
    }
    for (const s of struct.nearSup) {
      const li = el('li', 'sSup');
      li.append(el('span', 'sKey', `지지 · ${s.label}`), el('span', 'sVal', `${fmtPrice(s.price)} (${fmtPct((s.price / close - 1) * 100)})`));
      srList.append(li);
    }
    for (const fs of (polarity.flippedSupports || [])) {
      const li = el('li', 'sSup');
      li.append(el('span', 'sKey', `구 저항→지지(${fs.touches}회)`), el('span', 'sVal', `${fmtPrice(fs.price)} (${fmtPct((fs.price / close - 1) * 100)})`));
      srList.append(li);
    }
    if (polarity.halfRetracement) {
      const hr = polarity.halfRetracement;
      const li = el('li', 'sSup');
      li.append(el('span', 'sKey', '50% 절반 되돌림'), el('span', 'sVal', `${fmtPrice(hr.price)} (${fmtPct((hr.price / close - 1) * 100)})`));
      srList.append(li);
    }
    if (!srList.childNodes.length) {
      const li = el('li'); li.textContent = '탐지된 주요 가격대 없음'; srList.append(li);
    }
    srGroup.append(srList);

    const patGroup = el('div', 'structCol');
    patGroup.append(el('h3', null, '차트 패턴 · 구조'));
    const patNote = el('p', 'structNote', struct.patterns.length
      ? `활성 구조: ${struct.patterns.join(', ')}. 차트 오버레이와 상세 패턴 탭에서 구간을 확인할 수 있습니다.`
      : '최근 3개월 내 확정된 차트 패턴(플래그·삼각수렴·구조)이 없습니다.');
    patGroup.append(patNote);

    body.append(maGroup, srGroup, patGroup);

    // 4시간봉 하위봉(15m · 1h) 선행 로그 + 실시간 기준선 터치 감지 갱신
    renderH4MtfPanel(frame.symbol || S.symbol, frame, {
      breakout: refPrice,
      invalidation: effectiveStop,
      support: struct.nearSup[0]?.price ?? null,
      resistance: struct.nearRes[0]?.price ?? null,
    });

    // 차트 내부 직관적 패턴·지지·저항 HUD + 반투명 구간 밴드 + 신호 근거 팝업 갱신 (캐시된 trend·paSignals 재사용)
    updateChartVisuals(obs, entry, struct, {close, stop: effectiveStop, refPrice, chaseLimit, livePrice, idx, bar, st, zoneBandLabel, classifiedGaps, polarity, trend, paSignals});
  }

  /* ── 종목별 계산 결과 LRU 캐시 (최대 60건, 동일 봉·지표 상태 시 O(1) 재사용) ── */
  const ANALYTICS_CACHE_MAX = 60;
  const analysisCache = new Map();
  let cacheHits = 0, cacheMisses = 0;
  function getCachedAnalytics(key) {
    if (!analysisCache.has(key)) { cacheMisses++; return null; }
    const val = analysisCache.get(key);
    analysisCache.delete(key);
    analysisCache.set(key, val);
    cacheHits++;
    return val;
  }
  function setCachedAnalytics(key, val) {
    if (analysisCache.has(key)) analysisCache.delete(key);
    else if (analysisCache.size >= ANALYTICS_CACHE_MAX) {
      const oldest = analysisCache.keys().next().value;
      if (oldest !== undefined) analysisCache.delete(oldest);
    }
    analysisCache.set(key, val);
  }
  window.__analyticsCacheStats = () => ({size: analysisCache.size, hits: cacheHits, misses: cacheMisses});

  /* ── 상세 분석 드로어 등급 통일 + 자연어 로직 해설 카드 ── */
  function renderDetailNarrative(ctx) {
    const entryPanel = $('entryPanel');
    if (!entryPanel) return;

    // 1) 메인 종합판단(#verdictLabel)과 상세(#entryLabel)의 등급 표기를 하나로 일치시킴
    const verdictTitle = ($('verdictLabel')?.textContent || '').trim() || ctx.entry?.label || '조건 대기';
    const entryLabelEl = $('entryLabel');
    if (entryLabelEl && verdictTitle && entryLabelEl.textContent.trim() !== verdictTitle) {
      entryLabelEl.textContent = verdictTitle;
    }

    // 2) 자연어 로직 해설 카드 생성/갱신
    let box = $('detailNarrativeBox');
    if (!box) {
      box = el('section', 'detailNarrativeBox');
      box.id = 'detailNarrativeBox';
      entryPanel.after(box);
    }
    box.replaceChildren();

    const passed = (ctx.steps || []).filter(s => s.status === 'pass');
    const waiting = (ctx.steps || []).filter(s => s.status !== 'pass');
    const head = el('div', 'dnHead');
    head.append(
      el('strong', 'dnTitle', `왜 지금 ‘${verdictTitle}’인가요?`),
      el('span', `dnCount${ctx.allLit ? ' is-lit' : ''}`, `${ctx.passCount}/${(ctx.steps || []).length} 점등`)
    );

    // 한 문장 핵심 결론
    let leadText = '';
    const code = ctx.entry?.code;
    if (code === 'blocked') {
      leadText = `현재 ${ctx.symName}은(는) 자료 확정 또는 장 상태 검증이 아직 끝나지 않아, 무리하게 방향을 단정하지 않고 판단 보류를 유지하는 것이 맞습니다.`;
    } else if (code === 'avoid') {
      leadText = `현재 ${ctx.symName}은(는) 이탈·경계 조건이 발생했기 때문에 신규 진입보다 기존 리스크 방어가 우선인 시점입니다.`;
    } else if (code === 'chase') {
      leadText = `현재 ${ctx.symName}은(는) 돌파 이후 추격 상한을 넘어선 구간이므로, 지금 추격 매수하기보다 눌림·재정비를 기다리는 관망이 맞습니다.`;
    } else if (code === 'candidate' || ctx.allLit) {
      leadText = `현재 ${ctx.symName}은(는) 핵심 진입 조건(${ctx.passCount}/${ctx.steps.length})이 충족되어 손절 기준을 지키며 분할 진입을 검토할 수 있는 구간입니다.`;
    } else {
      const blockers = waiting.slice(0, 2).map(s => `${s.shortName || s.title}(${s.value})`).join(' · ');
      leadText = `현재 ${ctx.symName}은(는) ${ctx.steps.length}단계 중 ${ctx.passCount}개만 충족되었고 ${blockers} 조건이 아직 채워지지 않았기 때문에, 지금 시점에서는 성급한 진입보다 ${verdictTitle}(관망)가 맞습니다.`;
    }
    const lead = el('p', 'dnLead', leadText);

    const list = el('ul', 'dnList');
    const addRow = (cls, k, v) => {
      const li = el('li', `dnRow ${cls}`);
      li.append(el('span', 'dnKey', k), el('span', 'dnVal', v));
      list.append(li);
    };

    if (passed.length) {
      addRow('dn-ok', '충족된 근거', passed.map(s => `${s.shortName || s.title}: ${s.value}`).join(' · '));
    }
    if (waiting.length) {
      addRow('dn-warn', '미충족·대기 이유', waiting.map(s => `${s.shortName || s.title}: ${s.value} (${s.detail})`).join(' / '));
    }

    // 추가 리스크·구조 맥락 (손익비, 1R 비중, 과열/RS/엔드런)
    const riskParts = [];
    if (ctx.rrInfo) {
      riskParts.push(`1차 저항(${fmtPrice(ctx.target1)})까지 손익비 ${ctx.rrInfo.rr.toFixed(1)}R${ctx.rrInfo.rr < 1.0 ? '(기대수익 대비 손절폭 큼)' : ''}`);
    }
    if (ctx.sizing) {
      riskParts.push(`손절 ${fmtPrice(ctx.stop)} 기준 1R(계좌 1% 손실) 권장 비중 ${Math.round(ctx.sizing.fullWeightPct)}%(선발대 ${Math.round(ctx.sizing.pilotWeightPct)}%)`);
    }
    if (ctx.rs) riskParts.push(ctx.rs.label);
    if (ctx.ext50 && ctx.ext50.grade !== 'healthy') riskParts.push(ctx.ext50.label);
    if (ctx.activeExhaustion) riskParts.push('소진 갭 주의');
    if (ctx.polarity?.endRun?.active) riskParts.push(ctx.polarity.endRun.label);
    if (riskParts.length) {
      addRow('dn-info', '리스크·구조 맥락', riskParts.join(' · '));
    }

    // 다음 전환 조건
    let nextRule = '';
    if (ctx.low) {
      nextRule = finite(ctx.refPrice)
        ? `하단 지지·반등 기준(${fmtPrice(ctx.refPrice)}) 부근에서 R/H 반등 구조가 확정되면 진입 후보로 전환됩니다.`
        : '하단 지지 확인과 반등 구조가 확정될 때 진입 후보로 전환됩니다.';
    } else if (finite(ctx.refPrice)) {
      nextRule = `종가가 돌파 기준선(${fmtPrice(ctx.refPrice)})을 거래량 1.2x 이상과 함께 돌파 마감하고 추세 정렬이 유지될 때 진입 후보로 전환됩니다.`;
    }
    if (nextRule) {
      addRow('dn-next', '다음 전환 기준', nextRule);
    }

    box.append(head, lead, list);
  }

  /* ── 4시간봉(H4) 하위봉(15m·1h) 선행 신호 로그 + 실시간 기준선 도달 알림 ── */
  const h4MtfStore = new Map(); // sym -> { h1, m15, fetchedAt, busy }
  let latestH4Levels = null;    // { symbol, breakout, invalidation, support, resistance }
  const liveTouchNotified = new Map(); // `${sym}:${kind}` -> timestamp

  function fmtLogTime(t) {
    if (typeof t === 'number' && Number.isFinite(t)) {
      const d = new Date(t * 1000);
      const mm = String(d.getMonth() + 1).padStart(2, '0');
      const dd = String(d.getDate()).padStart(2, '0');
      const hh = String(d.getHours()).padStart(2, '0');
      const mi = String(d.getMinutes()).padStart(2, '0');
      return `${mm}-${dd} ${hh}:${mi}`;
    }
    return String(t || '').slice(5, 16);
  }

  function paintH4MtfList(sym, levels, loading) {
    const panel = $('h4MtfPanel');
    const stateEl = $('h4MtfState');
    const listEl = $('h4MtfList');
    if (!panel || !stateEl || !listEl) return;

    const rec = h4MtfStore.get(sym) || {};
    const h1Frame = rec.h1 || (typeof intraFrame === 'function' ? intraFrame(sym, 'H1') : null);
    const m15Frame = rec.m15 || (typeof intraFrame === 'function' ? intraFrame(sym, 'M15') : null);

    if (!h1Frame && !m15Frame) {
      stateEl.textContent = loading ? '15m·1h 수집 중…' : '하위봉 대기';
      stateEl.dataset.tone = 'neutral';
      listEl.replaceChildren(el('li', 'h4MtfEmpty', loading ? '1시간봉 · 15분봉 선행 신호를 불러오는 중입니다…' : '하위봉 갱신을 눌러 15m·1h 선행 로그를 확인할 수 있습니다.'));
      return;
    }

    const res = window.ChartSignalMath?.analyzeLowerTimeframeLogs
      ? window.ChartSignalMath.analyzeLowerTimeframeLogs({
          h1Frame,
          m15Frame,
          levels,
          fmtPrice,
        })
      : {readiness: '하위봉 대기', tone: 'neutral', events: []};

    stateEl.textContent = loading ? `${res.readiness} · 갱신 중` : res.readiness;
    stateEl.dataset.tone = res.tone;

    listEl.replaceChildren();
    if (!res.events.length) {
      listEl.append(el('li', 'h4MtfEmpty', '최근 15m·1h 봉에서 4H 돌파·이탈·스프링·거래량 급증 로그가 아직 없습니다.'));
      return;
    }
    for (const ev of res.events) {
      const li = el('li', `h4MtfRow tone-${ev.tone}`);
      const tfBadge = el('span', `h4MtfTf tf-${ev.tf}`, ev.tf);
      const timeEl = el('span', 'h4MtfTime', fmtLogTime(ev.time));
      const lbl = el('span', 'h4MtfLabel', ev.label);
      const det = el('span', 'h4MtfDetail', ev.detail);
      li.append(timeEl, tfBadge, lbl, det);
      listEl.append(li);
    }
  }

  async function syncH4LowerFrames(sym, force = false) {
    if (!sym || typeof serverMode === 'undefined' || !serverMode || typeof apiGet !== 'function') return;
    const now = Date.now();
    const rec = h4MtfStore.get(sym) || {h1: null, m15: null, fetchedAt: 0, busy: false};
    if (rec.busy) return;
    if (!force && rec.fetchedAt && now - rec.fetchedAt < 60000) return;

    rec.busy = true;
    h4MtfStore.set(sym, rec);
    if (S?.symbol === sym && S?.tf === 'H4') paintH4MtfList(sym, latestH4Levels, true);

    try {
      const base = typeof API === 'string' ? API : '';
      const q = force ? '&force=1' : '';
      for (const tf of ['H1', 'M15']) {
        if (S?.symbol !== sym || S?.tf !== 'H4') break;
        try {
          const data = await apiGet(`${base}api/intraday?code=${encodeURIComponent(sym)}&tf=${tf}${q}`, 12000);
          if (data && Array.isArray(data.candles) && data.candles.length) {
            if (tf === 'H1') rec.h1 = data;
            else rec.m15 = data;
          }
        } catch (_) {}
      }
      rec.fetchedAt = Date.now();
    } finally {
      rec.busy = false;
      h4MtfStore.set(sym, rec);
      if (S?.symbol === sym && S?.tf === 'H4') paintH4MtfList(sym, latestH4Levels, false);
    }
  }

  function checkLiveH4Touch() {
    const badge = $('h4LiveTouchBadge');
    if (!badge) return;
    if (!latestH4Levels || S?.tf !== 'H4' || S?.selectedAsOf || S?.screenerReview || S?.symbol !== latestH4Levels.symbol) {
      badge.hidden = true;
      return;
    }
    const quote = typeof window.__tossQuote === 'function' ? window.__tossQuote() : null;
    const livePrice = (quote && quote.connection === 'subscribed' && quote.enabled === true && finite(quote.price) && quote.price > 0) ? quote.price : null;
    const touch = (livePrice != null && window.ChartSignalMath?.evaluateLiveTouch)
      ? window.ChartSignalMath.evaluateLiveTouch(livePrice, latestH4Levels)
      : null;
    if (!touch) {
      badge.hidden = true;
      return;
    }
    badge.hidden = false;
    badge.dataset.tone = touch.tone;
    badge.textContent = `${touch.label} (${fmtPrice(livePrice)})`;

    // 돌파선/무효화선 실제 도달 시 종목+유형당 3분 쿨다운으로 즉시 토스트 알림
    if (touch.kind === 'breakout-touch' || touch.kind === 'invalidation-touch') {
      const key = `${latestH4Levels.symbol}:${touch.kind}`;
      const last = liveTouchNotified.get(key) || 0;
      if (Date.now() - last > 180000) {
        liveTouchNotified.set(key, Date.now());
        window.AppToast?.show(
          `${latestH4Levels.symbol} · ${touch.label}`,
          `실시간 ${fmtPrice(livePrice)} (4H 기준 ${fmtPrice(touch.level)})`,
          touch.tone === 'ok' ? 'ok' : 'warn'
        );
      }
    }
  }

  function renderH4MtfPanel(sym, frame, levels) {
    const panel = $('h4MtfPanel');
    if (!panel) return;
    const activeH4 = S?.tf === 'H4' && !S?.selectedAsOf && !S?.screenerReview && !!sym;
    if (!activeH4) {
      panel.hidden = true;
      latestH4Levels = null;
      return;
    }
    panel.hidden = false;
    latestH4Levels = {symbol: sym, ...levels};

    const btn = $('h4MtfRefresh');
    if (btn && !btn.dataset.wired) {
      btn.dataset.wired = '1';
      btn.onclick = () => { if (S?.symbol && S?.tf === 'H4') syncH4LowerFrames(S.symbol, true); };
    }

    const rec = h4MtfStore.get(sym);
    const closed = frame?.marketSession?.state === 'closed' && frame?.confirmed === true;
    paintH4MtfList(sym, latestH4Levels, Boolean(rec?.busy));
    checkLiveH4Touch();

    // 최초 1회는 장 마감이어도 최근 15m·1h 기록을 보여주기 위해 조회하고, 이후에는 장 중일 때만 60초 주기로 갱신
    if (!rec?.fetchedAt || (!closed && Date.now() - rec.fetchedAt >= 60000)) {
      syncH4LowerFrames(sym, false);
    }
  }

  /* ── 차트 내부 직관적 SVG 아이콘 + 매물대 박스 + 짧은 지지/저항선 + 시그널 근거 팝업 ── */
  const SVG_NS = 'http://www.w3.org/2000/svg';
  const ICON_PATHS = {
    triangle: '<path d="M2 11.5 12 7 2 2.5v9Z" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/><circle cx="12" cy="7" r="1.2" fill="currentColor"/>',
    flag: '<path d="M3 12.5v-10m0 .5 8.5 1.8-.9 3.6L3 7" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>',
    structure: '<path d="M1.5 4.5 4.5 10.5 7 6.5 9.5 10.5 12.5 3.5" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/>',
    support: '<path d="M2 11.5h10M7 9V3m-2.5 2.5L7 3l2.5 2.5" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/>',
    resistance: '<path d="M2 2.5h10M7 5v6m-2.5-2.5L7 11l2.5-2.5" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/>',
    volumeBox: '<rect x="2" y="2.5" width="10" height="2.4" rx="0.8" fill="currentColor" fill-opacity="0.25" stroke="currentColor" stroke-width="1.1"/><rect x="2" y="6" width="7" height="2.4" rx="0.8" fill="currentColor" fill-opacity="0.25" stroke="currentColor" stroke-width="1.1"/><rect x="2" y="9.5" width="9" height="2.4" rx="0.8" fill="currentColor" fill-opacity="0.25" stroke="currentColor" stroke-width="1.1"/>',
    channelUp: '<path d="M2 9.5 11.5 3.5M2.5 12.5 12 6.5" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/><path d="M8.5 3.5h3v3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>',
    channelDown: '<path d="M2 4.5 11.5 10.5M2.5 1.5 12 7.5" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/><path d="M8.5 10.5h3v-3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>',
    channelFlat: '<path d="M2 4.5h10M2 9.5h10" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/><path d="M4 7h6" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="2 2"/>',
    whipsaw: '<path d="M1.5 9.5 4.5 3.5 7.5 10.5 10 5.5 12.5 9" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/>',
    signal: '<path d="M7.8 1.5 3 7.6h3.8L6.2 12.5 11 6.4H7.2l.6-4.9Z" fill="currentColor" fill-opacity="0.2" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>',
  };
  function makeSvgIcon(kind) {
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('viewBox', '0 0 14 14');
    svg.setAttribute('aria-hidden', 'true');
    svg.innerHTML = ICON_PATHS[kind] || ICON_PATHS.signal;
    return svg;
  }

  const HUD_PREF_KEY = 'cf_hud_prefs_v1';
  function loadHudPrefs() {
    try {
      const raw = JSON.parse(localStorage.getItem(HUD_PREF_KEY) || '{}');
      return {
        trend: raw.trend !== false,
        sr: raw.sr !== false,
        vol: raw.vol !== false,
        pa: raw.pa !== false,
        entryBand: raw.entryBand !== false,
        recentOnly: raw.recentOnly !== false,
      };
    } catch (_) { return {trend: true, sr: true, vol: true, pa: true, entryBand: true, recentOnly: true}; }
  }
  function saveHudPrefs() {
    try {
      localStorage.setItem(HUD_PREF_KEY, JSON.stringify({
        trend: showTrendOverlay, sr: showSrZones, vol: showVolumeOverlay, pa: showPriceAction, entryBand: showEntryBand, recentOnly: signalRecentOnly,
      }));
    } catch (_) {}
  }
  const initPrefs = loadHudPrefs();
  let zoneState = null;
  let zoneRaf = 0;
  let zoneWired = false;
  let showTrendOverlay = initPrefs.trend;
  let showSrZones = initPrefs.sr;
  let showVolumeOverlay = initPrefs.vol;
  let showPriceAction = initPrefs.pa;
  let showEntryBand = initPrefs.entryBand;
  let signalRecentOnly = initPrefs.recentOnly;
  let lastPriceIndChoice = 'sma';
  let dismissedPopKey = null;
  let lastSelectedAsOf = null;
  let lastPopContext = null;

  /* ── 차트 하단 레이어 개별 ON/OFF 슬림 바 ── */
  function renderSidebarLayerControls(onRedraw) {
    const chartWrap = $('chartWrap');
    if (!chartWrap || !chartWrap.parentElement) return;
    let panel = $('chartLayerPanel');
    if (!panel) {
      panel = el('section', 'chartLayerPanel');
      panel.id = 'chartLayerPanel';
      panel.setAttribute('aria-label', '차트 레이어 ON/OFF');
      chartWrap.after(panel);
    } else if (panel.previousElementSibling !== chartWrap) {
      chartWrap.after(panel);
    }
    const smaSelect = $('priceIndicatorChoice');
    if (smaSelect && smaSelect.value && smaSelect.value !== 'none') lastPriceIndChoice = smaSelect.value;
    const smaOn = !smaSelect || smaSelect.value !== 'none';

    panel.replaceChildren();
    const head = el('div', 'clpHead');
    head.append(el('h2', 'clpTitle', '차트 표시'));
    const grid = el('div', 'clpGrid');

    const items = [
      {
        label: '이평선 (SMA)',
        on: smaOn,
        toggle: () => {
          if (!smaSelect) return;
          smaSelect.value = smaSelect.value === 'none' ? (lastPriceIndChoice || 'sma') : 'none';
          smaSelect.dispatchEvent(new Event('change', {bubbles: true}));
          if (typeof onRedraw === 'function') onRedraw();
        },
      },
      {
        label: '매물대',
        on: showVolumeOverlay,
        toggle: () => { showVolumeOverlay = !showVolumeOverlay; saveHudPrefs(); if (typeof onRedraw === 'function') onRedraw(); },
      },
      {
        label: '지지·저항·갭',
        on: showSrZones,
        toggle: () => { showSrZones = !showSrZones; saveHudPrefs(); if (typeof onRedraw === 'function') onRedraw(); },
      },
      {
        label: '진입 구간',
        on: showEntryBand,
        toggle: () => { showEntryBand = !showEntryBand; saveHudPrefs(); if (typeof onRedraw === 'function') onRedraw(); },
      },
      {
        label: '추세 채널',
        on: showTrendOverlay,
        toggle: () => { showTrendOverlay = !showTrendOverlay; saveHudPrefs(); if (typeof onRedraw === 'function') onRedraw(); },
      },
      {
        label: '프라이스 액션',
        on: showPriceAction,
        toggle: () => { showPriceAction = !showPriceAction; saveHudPrefs(); if (typeof onRedraw === 'function') onRedraw(); },
      },
    ];

    for (const it of items) {
      const btn = el('button', `clpBtn${it.on ? ' is-on' : ''}`);
      btn.type = 'button';
      btn.setAttribute('aria-pressed', String(it.on));
      btn.append(el('span', 'clpDot'), el('span', 'clpLbl', it.label), el('span', 'clpState', it.on ? 'ON' : 'OFF'));
      btn.onclick = it.toggle;
      grid.append(btn);
    }
    const scopeBtn = el('button', `clpBtn clpBtnFull${signalRecentOnly ? ' is-on' : ''}`);
    scopeBtn.type = 'button';
    scopeBtn.setAttribute('aria-pressed', String(signalRecentOnly));
    scopeBtn.title = '기준 시점(또는 보고 있는 과거 구간)의 최근 3일/3봉 시그널만 표시하거나 전체 시그널을 표시합니다.';
    scopeBtn.append(
      el('span', 'clpDot'),
      el('span', 'clpLbl', '시그널 표시 범위'),
      el('span', 'clpState', signalRecentOnly ? '최근 3일' : '전체')
    );
    scopeBtn.onclick = () => {
      signalRecentOnly = !signalRecentOnly;
      saveHudPrefs();
      if (typeof onRedraw === 'function') onRedraw();
    };
    grid.append(scopeBtn);
    panel.append(head, grid);
    ensureSidebarAiChat();
  }

  /* ── 오른쪽 사이드바 하단 단일 통합 세션 AI 채팅 패널 ── */
  const CHAT_CFG_KEY = 'cf_ai_chat_cfg_v1';
  const CHAT_LOG_KEY = 'cf_ai_chat_session_v1';
  const CHAT_SID_KEY = 'cf_ai_chat_sid_v1';
  const DEFAULT_LOCAL_URL = 'http://127.0.0.1:8102/v1';
  const DEFAULT_LOCAL_MODEL = 'qwen4-35b-a3b-ud-q4_k_xl';
  function genSessionId() {
    const d = new Date();
    const p = n => String(n).padStart(2, '0');
    const rand = Math.random().toString(36).slice(2, 6);
    return `ca-${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}-${rand}`;
  }
  function loadChatSid() {
    try {
      const s = localStorage.getItem(CHAT_SID_KEY);
      if (s && /^[A-Za-z0-9_-]{4,64}$/.test(s)) return s;
    } catch (_) {}
    const fresh = genSessionId();
    try { localStorage.setItem(CHAT_SID_KEY, fresh); } catch (_) {}
    return fresh;
  }
  function saveChatSid(sid) {
    try { localStorage.setItem(CHAT_SID_KEY, sid); } catch (_) {}
  }
  function loadChatCfg() {
    try {
      const r = JSON.parse(localStorage.getItem(CHAT_CFG_KEY) || '{}');
      let baseUrl = typeof r.baseUrl === 'string' && r.baseUrl.trim() ? r.baseUrl.trim() : DEFAULT_LOCAL_URL;
      let model = typeof r.model === 'string' ? r.model.trim() : DEFAULT_LOCAL_MODEL;
      if (baseUrl === 'http://127.0.0.1:11434/v1' && !model) {
        baseUrl = DEFAULT_LOCAL_URL;
        model = DEFAULT_LOCAL_MODEL;
      }
      return {
        provider: ['local', 'codex', 'external'].includes(r.provider) ? r.provider : 'local',
        baseUrl,
        model,
        apiKey: typeof r.apiKey === 'string' ? r.apiKey : '',
        attachCtx: r.attachCtx !== false,
        thinking: r.thinking !== false,
      };
    } catch (_) {
      return {provider: 'local', baseUrl: DEFAULT_LOCAL_URL, model: DEFAULT_LOCAL_MODEL, apiKey: '', attachCtx: true, thinking: true};
    }
  }
  function saveChatCfg(cfg) {
    try { localStorage.setItem(CHAT_CFG_KEY, JSON.stringify(cfg)); } catch (_) {}
  }
  function loadChatLog() {
    try {
      const arr = JSON.parse(localStorage.getItem(CHAT_LOG_KEY) || '[]');
      return Array.isArray(arr) ? arr.slice(-40) : [];
    } catch (_) { return []; }
  }
  function saveChatLog(arr) {
    try { localStorage.setItem(CHAT_LOG_KEY, JSON.stringify(arr.slice(-40))); } catch (_) {}
  }
  let chatCfg = loadChatCfg();
  let chatLog = loadChatLog();
  let chatSessionId = loadChatSid();
  let chatSessionsList = [];
  let chatBusy = false;
  let chatCfgOpen = false;
  let chatSessionsLoaded = false;

  function renderSessionSelectDom() {
    const sel = $('cacSessionSelect');
    if (!sel) return;
    sel.replaceChildren();
    const hasCurrent = chatSessionsList.some(s => s.id === chatSessionId);
    if (!hasCurrent) {
      const opt = el('option', null, `새 대화 (${chatSessionId.slice(-9)})`);
      opt.value = chatSessionId;
      opt.selected = true;
      sel.append(opt);
    }
    for (const s of chatSessionsList) {
      const label = `${s.title || s.id}${s.count ? ' (' + Math.ceil(s.count / 2) + '턴)' : ''}`;
      const opt = el('option', null, label);
      opt.value = s.id;
      if (s.id === chatSessionId) opt.selected = true;
      sel.append(opt);
    }
  }

  async function refreshWikiSessions(autoLoadCurrent = false) {
    try {
      const resp = await fetch('/api/chat/sessions');
      const data = await resp.json().catch(() => ({}));
      if (resp.ok && data.ok && Array.isArray(data.sessions)) {
        chatSessionsList = data.sessions;
        if (autoLoadCurrent && chatSessionsList.length) {
          const hit = chatSessionsList.find(s => s.id === chatSessionId) || chatSessionsList[0];
          if (hit) {
            await selectWikiSession(hit.id);
            return;
          }
        }
        renderSessionSelectDom();
      }
    } catch (_) {}
  }

  async function selectWikiSession(sid) {
    if (!sid) return;
    chatSessionId = sid;
    saveChatSid(sid);
    renderSessionSelectDom();
    try {
      const resp = await fetch(`/api/chat/sessions?id=${encodeURIComponent(sid)}`);
      const data = await resp.json().catch(() => ({}));
      if (resp.ok && data.ok && Array.isArray(data.messages)) {
        chatLog = data.messages.slice(-40);
        saveChatLog(chatLog);
        renderChatLogDom();
      }
    } catch (_) {}
  }

  function startNewChatSession() {
    if (chatBusy) return;
    chatSessionId = genSessionId();
    saveChatSid(chatSessionId);
    chatLog = [];
    saveChatLog(chatLog);
    renderSessionSelectDom();
    renderChatLogDom();
    const input = $('cacInput');
    if (input) input.focus();
  }

  function buildLiveChartContext() {
    const ctx = lastPopContext;
    if (!ctx) return '';
    const frame = ctx.obs?.f;
    const bars = frame?.candles || [];
    const idx = finite(ctx.idx) ? ctx.idx : (bars.length - 1);
    const sym = (typeof S !== 'undefined' && S?.symbol) ? S.symbol : (frame?.symbol || '');
    const tf = typeof tfWord === 'function' ? tfWord() : (S?.tf || 'D');
    const timeStr = typeof fmtT === 'function' ? fmtT(ctx.bar?.time) : String(ctx.bar?.time ?? '');
    const st = ctx.st || {};
    const lines = [
      `종목: ${sym} (${tf}) | 기준봉: ${timeStr} | 종가: ${fmtPrice(ctx.close)}${finite(ctx.livePrice) ? ' | 실시간: ' + fmtPrice(ctx.livePrice) : ''}`,
      `시스템 판정: ${ctx.entry?.setupDecision?.label || ctx.entry?.label || '관망'} — ${ctx.entry?.setupDecision?.reason || ctx.entry?.reason || ''}`,
    ];
    // 이평선 & 보조지표
    const maParts = [];
    for (const [k, lbl] of [['sma20', 'SMA20'], ['sma60', 'SMA60'], ['sma120', 'SMA120'], ['sma200', 'SMA200']]) {
      const v = lineAt(frame, k, ctx.bar?.time);
      if (finite(v)) maParts.push(`${lbl}=${fmtPrice(v)}`);
    }
    if (maParts.length) lines.push(`이평선: ${maParts.join(', ')}`);
    const indParts = [];
    if (finite(st.rsi)) indParts.push(`RSI(14)=${st.rsi.toFixed(1)}`);
    if (finite(st.atr)) indParts.push(`ATR(14)=${fmtPrice(st.atr)}`);
    if (finite(st.vol_ratio)) indParts.push(`거래량비율=${st.vol_ratio.toFixed(2)}x`);
    if (indParts.length) lines.push(`보조지표: ${indParts.join(', ')}`);

    // 핵심 가격대
    if (finite(ctx.refPrice) && finite(ctx.chaseLimit)) {
      lines.push(`진입 적정 구간: ${fmtPrice(ctx.refPrice)} ~ ${fmtPrice(ctx.chaseLimit)}`);
    }
    if (finite(ctx.stopPrice)) lines.push(`손절 참고가: ${fmtPrice(ctx.stopPrice)}`);
    if (finite(ctx.targetPrice)) lines.push(`1차 목표가: ${fmtPrice(ctx.targetPrice)}`);
    if (ctx.struct?.nearRes?.length) {
      lines.push(`저항선: ${ctx.struct.nearRes.slice(0, 2).map(x => fmtPrice(x.price)).join(', ')}`);
    }
    if (ctx.struct?.nearSup?.length) {
      lines.push(`지지선: ${ctx.struct.nearSup.slice(0, 2).map(x => fmtPrice(x.price)).join(', ')}`);
    }
    if (zoneState?.trend?.label) lines.push(`추세 구조: ${zoneState.trend.label}`);

    // 매물대 & 갭
    const clusters = window.__chartZoneData?.clusters || [];
    if (clusters.length) {
      const cText = clusters.map(c => {
        const mid = (Number(c.low) + Number(c.high)) / 2;
        const n = fmtNotional(Number(c.volume), mid);
        return `${c.peak ? '[POC] ' : ''}${fmtPrice(c.low)}~${fmtPrice(c.high)} (${((c.share || 0) * 100).toFixed(1)}%${n ? ', ' + n : ''})`;
      }).join(' | ');
      lines.push(`매물대: ${cText}`);
    }
    const gaps = (zoneState?.classifiedGaps || []).filter(g => !g.filled).slice(-2);
    if (gaps.length) {
      lines.push(`미채움 갭: ${gaps.map(g => `${g.label || g.kind} ${fmtPrice(g.low)}~${fmtPrice(g.high)}`).join(' | ')}`);
    }
    if (ctx.ext50?.label) lines.push(`50MA 이격: ${ctx.ext50.label}`);
    if (ctx.rsInfo?.label) lines.push(`지수 대비 상대강도(RS): ${ctx.rsInfo.label}`);
    if (ctx.sizing?.label) lines.push(`포지션 사이징/변동성: ${ctx.sizing.label}`);
    if (ctx.recentPa) lines.push(`최근 프라이스 액션: ${ctx.recentPa.label} (${ctx.recentPa.reason})`);
    if (ctx.sig?.headline) lines.push(`최근 시그널: ${ctx.sig.headline}`);

    // 최근 5봉 캔들 흐름 (추론 근거용)
    if (bars.length && idx >= 0) {
      const start = Math.max(0, idx - 4);
      const recent = [];
      for (let i = start; i <= idx; i++) {
        const b = bars[i];
        if (!b) continue;
        const bt = typeof fmtT === 'function' ? fmtT(b.time) : String(b.time ?? '');
        recent.push(`${bt} O:${fmtPrice(b.open)} H:${fmtPrice(b.high)} L:${fmtPrice(b.low)} C:${fmtPrice(b.close)} V:${fmtVol(Number(b.volume))}`);
      }
      if (recent.length) lines.push(`최근 ${recent.length}봉 흐름:\n  ` + recent.join('\n  '));
    }
    return lines.join('\n');
  }

  function appendInlineRich(parent, text) {
    const parts = String(text || '').split(/(\*\*[^*]+\*\*)/g);
    for (const part of parts) {
      if (part.startsWith('**') && part.endsWith('**') && part.length > 4) {
        parent.append(el('strong', null, part.slice(2, -2)));
      } else if (part) {
        parent.append(document.createTextNode(part));
      }
    }
  }

  function renderRichBody(text) {
    const body = el('div', 'cacBody');
    const lines = String(text || '').split('\n');
    for (let i = 0; i < lines.length; i++) {
      const raw = lines[i];
      const trimmed = raw.trim();
      if (!trimmed) {
        if (i > 0 && i < lines.length - 1) body.append(el('div', 'cacSpacer'));
        continue;
      }
      if (/^---+$/.test(trimmed)) {
        body.append(el('hr', 'cacHr'));
        continue;
      }
      // Markdown 테이블 파싱 (| a | b |)
      if (trimmed.startsWith('|') && trimmed.endsWith('|') && i + 1 < lines.length && /^\|[\s:|-]+\|$/.test(lines[i + 1].trim())) {
        const parseCells = row => row.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map(c => c.trim());
        const tbl = el('table', 'cacTable');
        const thead = document.createElement('thead');
        const hr = document.createElement('tr');
        for (const h of parseCells(trimmed)) {
          const th = document.createElement('th');
          appendInlineRich(th, h);
          hr.append(th);
        }
        thead.append(hr);
        tbl.append(thead);
        const tbody = document.createElement('tbody');
        i += 2;
        while (i < lines.length && lines[i].trim().startsWith('|') && lines[i].trim().endsWith('|')) {
          const tr = document.createElement('tr');
          for (const cell of parseCells(lines[i])) {
            const td = document.createElement('td');
            appendInlineRich(td, cell);
            tr.append(td);
          }
          tbody.append(tr);
          i++;
        }
        i--;
        tbl.append(tbody);
        const wrap = el('div', 'cacTableWrap');
        wrap.append(tbl);
        body.append(wrap);
        continue;
      }
      const hMatch = trimmed.match(/^#{1,3}\s+(.*)$/);
      if (hMatch) {
        const h = el('div', 'cacHeading');
        appendInlineRich(h, hMatch[1]);
        body.append(h);
        continue;
      }
      const bMatch = trimmed.match(/^[-*•]\s+(.*)$/);
      if (bMatch) {
        const li = el('div', 'cacBullet');
        li.append(el('span', 'cacBulletDot', '•'));
        const span = el('span', null);
        appendInlineRich(span, bMatch[1]);
        li.append(span);
        body.append(li);
        continue;
      }
      const p = el('div', 'cacLine');
      appendInlineRich(p, trimmed);
      body.append(p);
    }
    return body;
  }

  function executeChartActions(actions) {
    if (!Array.isArray(actions) || !actions.length) return {labels: [], navigated: false};
    const labels = [];
    let navigated = false;
    let needRedraw = false;
    const tfIdMap = {D: 'tD', W: 'tW', M: 'tM', H4: 'tH'};
    const tfNameMap = {M5: '5분봉', M15: '15분봉', M30: '30분봉', H1: '1시간봉', H2: '2시간봉', H4: '4시간봉', D: '일봉', W: '주봉', M: '월봉'};
    const layerNameMap = {sma: '이평선', vol: '매물대', sr: '지지·저항·갭', entryBand: '진입 구간', trend: '추세 채널', pa: '프라이스 액션'};

    for (const item of actions) {
      if (!item || typeof item !== 'object') continue;
      const act = String(item.action || '');
      if (act === 'set_symbol') {
        const sym = String(item.symbol || '').trim().toUpperCase();
        if (!sym) continue;
        const sel = $('sym');
        const q = $('q');
        const lookup = $('btnLookup');
        let matched = false;
        if (sel) {
          for (const opt of sel.options) {
            if (opt.value.toUpperCase() === sym) {
              sel.value = opt.value;
              sel.dispatchEvent(new Event('change', {bubbles: true}));
              matched = true;
              break;
            }
          }
        }
        if (!matched && q && lookup) {
          q.value = sym;
          lookup.click();
        }
        labels.push(`종목 ${sym}`);
        navigated = true;
      } else if (act === 'set_tf') {
        const tf = String(item.tf || '').trim().toUpperCase();
        const btnId = tfIdMap[tf];
        const btn = btnId ? $(btnId) : document.querySelector(`button[data-intra="${tf}"]`);
        if (btn) {
          btn.click();
          labels.push(`주기 ${tfNameMap[tf] || tf}`);
          navigated = true;
        }
      } else if (act === 'set_scale') {
        const mode = String(item.mode || '').toLowerCase();
        if (mode === 'auto') {
          try { chart.priceScale('right').applyOptions({autoScale: true}); } catch (_) {}
          labels.push('축 자동맞춤');
          needRedraw = true;
        } else {
          const m = mode === 'log' ? 1 : mode === 'pct' ? 2 : 0;
          activeScaleMode = m;
          try { chart.priceScale('right').applyOptions({mode: m}); } catch (_) {}
          syncScaleButtons();
          labels.push(m === 1 ? '로그 스케일' : m === 2 ? '변화율(%) 축' : '일반 스케일');
          needRedraw = true;
        }
      } else if (act === 'set_layer') {
        const layer = String(item.layer || '');
        const on = item.on !== false;
        if (layer === 'sma') {
          const smaSel = $('priceIndicatorChoice');
          if (smaSel) {
            smaSel.value = on ? (lastPriceIndChoice || 'sma') : 'none';
            smaSel.dispatchEvent(new Event('change', {bubbles: true}));
            labels.push(`이평선 ${on ? 'ON' : 'OFF'}`);
            needRedraw = true;
          }
        } else if (layer === 'vol') {
          showVolumeOverlay = on; saveHudPrefs(); labels.push(`매물대 ${on ? 'ON' : 'OFF'}`); needRedraw = true;
        } else if (layer === 'sr') {
          showSrZones = on; saveHudPrefs(); labels.push(`지지·저항·갭 ${on ? 'ON' : 'OFF'}`); needRedraw = true;
        } else if (layer === 'entryBand') {
          showEntryBand = on; saveHudPrefs(); labels.push(`진입 구간 ${on ? 'ON' : 'OFF'}`); needRedraw = true;
        } else if (layer === 'trend') {
          showTrendOverlay = on; saveHudPrefs(); labels.push(`추세 채널 ${on ? 'ON' : 'OFF'}`); needRedraw = true;
        } else if (layer === 'pa') {
          showPriceAction = on; saveHudPrefs(); labels.push(`프라이스 액션 ${on ? 'ON' : 'OFF'}`); needRedraw = true;
        }
        if (layerNameMap[layer]) renderSidebarLayerControls(() => { if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay); });
      } else if (act === 'set_signal_scope') {
        signalRecentOnly = item.recentOnly !== false;
        saveHudPrefs();
        labels.push(`시그널 ${signalRecentOnly ? '최근 3일' : '전체'}`);
        renderSidebarLayerControls(() => { if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay); });
        needRedraw = true;
      } else if (act === 'set_strategy_mode') {
        const mode = String(item.mode || '').toLowerCase();
        const fam = $('entryFamily');
        if (fam) {
          fam.value = mode === 'low' ? 'low' : 'legacy';
          fam.dispatchEvent(new Event('change', {bubbles: true}));
          labels.push(mode === 'low' ? '저점 매수 모드' : '추세추종 모드');
        }
      } else if (act === 'open_details') {
        const open = item.open !== false;
        if (open) {
          document.querySelector('#verdictPanel .verdictDetails')?.click();
          labels.push('판단 근거 열기');
        } else {
          $('inspectorClose')?.click();
          labels.push('판단 근거 닫기');
        }
      } else if (act === 'refresh') {
        $('btnRefresh')?.click();
        labels.push('차트 새로고침');
      }
    }
    if (needRedraw && !zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay);
    return {labels, navigated};
  }

  function renderChatLogDom() {
    const logEl = $('cacLog');
    if (!logEl) return;
    logEl.replaceChildren();
    if (!chatLog.length) {
      const empty = el('div', 'cacEmpty');
      empty.append(
        el('div', 'cacEmptyTitle', 'Qwen4-35B 차트 분석가에게 바로 질문하세요'),
        el('div', 'cacEmptySub', '최근 5봉·이평선·지지/저항·매물대·리스크 지표를 교차 추론합니다. 종목을 바꿔도 하나의 세션으로 이어집니다.')
      );
      logEl.append(empty);
      return;
    }
    for (const m of chatLog) {
      const item = el('div', `cacMsg is-${m.role}`);
      if (m.meta) item.append(el('div', 'cacMeta', m.meta));
      if (m.reasoning) {
        const det = document.createElement('details');
        det.className = 'cacThink';
        const sum = document.createElement('summary');
        sum.textContent = `추론 과정 보기 (${m.reasoning.length.toLocaleString('ko-KR')}자)`;
        const tb = el('div', 'cacThinkBody', m.reasoning);
        det.append(sum, tb);
        item.append(det);
      }
      if (Array.isArray(m.executedActions) && m.executedActions.length) {
        const strip = el('div', 'cacActStrip');
        strip.append(el('span', 'cacActTag', `⚡ 자동 조작: ${m.executedActions.join(' · ')}`));
        if (m.navigated) {
          const followBtn = el('button', 'cacActFollow', '전환된 차트 분석');
          followBtn.type = 'button';
          followBtn.onclick = () => sendAiChatMessage('방금 전환한 현재 차트를 기준으로 추세·진입·손절·리스크를 심층 진단해줘.');
          strip.append(followBtn);
        }
        item.append(strip);
      }
      item.append(renderRichBody(m.content));
      logEl.append(item);
    }
    if (chatBusy) {
      const spin = el('div', 'cacMsg is-assistant is-pending');
      spin.append(el('div', 'cacBody', chatCfg.thinking ? '차트 구조를 추론하고 있습니다...' : '응답을 생성하고 있습니다...'));
      logEl.append(spin);
    }
    logEl.scrollTop = logEl.scrollHeight;
  }

  function syncChatHeaderState() {
    const provBadge = $('cacProvBadge');
    if (provBadge) {
      provBadge.textContent = chatCfg.provider === 'codex'
        ? 'Codex'
        : chatCfg.provider === 'external'
          ? 'API'
          : (chatCfg.model && chatCfg.model.toLowerCase().includes('qwen4') ? 'Qwen4-35B' : '로컬');
    }
    const ctxBtn = $('cacCtxToggle');
    if (ctxBtn) {
      const sym = (typeof S !== 'undefined' && S?.symbol) ? S.symbol : '';
      ctxBtn.classList.toggle('is-on', chatCfg.attachCtx);
      ctxBtn.textContent = chatCfg.attachCtx ? `차트 반영${sym ? ' · ' + sym : ''}` : '차트 미반영';
    }
    const thinkBtn = $('cacThinkToggle');
    if (thinkBtn) {
      thinkBtn.classList.toggle('is-on', chatCfg.thinking);
      thinkBtn.textContent = chatCfg.thinking ? '추론 ON' : '추론 OFF';
    }
  }

  async function sendAiChatMessage(text) {
    const trimmed = String(text || '').trim();
    if (!trimmed || chatBusy) return;
    const sym = (typeof S !== 'undefined' && S?.symbol) ? S.symbol : '';
    const tf = typeof tfWord === 'function' ? tfWord() : (S?.tf || '');
    const meta = [sym, tf].filter(Boolean).join(' · ');
    chatLog.push({role: 'user', content: trimmed, meta});
    saveChatLog(chatLog);
    chatBusy = true;
    renderChatLogDom();

    const sendBtn = $('cacSendBtn');
    if (sendBtn) sendBtn.disabled = true;

    try {
      const resp = await fetch('/api/chat', {
        method: 'POST',
        headers: {'Content-Type': 'application/json'},
        body: JSON.stringify({
          sessionId: chatSessionId,
          userMeta: meta,
          provider: chatCfg.provider,
          baseUrl: chatCfg.baseUrl,
          model: chatCfg.model,
          apiKey: chatCfg.provider === 'external' ? chatCfg.apiKey : '',
          thinking: chatCfg.thinking,
          chartContext: chatCfg.attachCtx ? buildLiveChartContext() : '',
          messages: chatLog.slice(-12).map(m => ({role: m.role, content: m.content})),
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok || !data.ok) {
        chatLog.push({
          role: 'error',
          content: data.error || `응답 오류 (HTTP ${resp.status}). 우측 ⚙ 설정에서 AI 공급자·주소·모델을 확인해 주세요.`,
        });
      } else {
        if (data.sessionId) {
          chatSessionId = data.sessionId;
          saveChatSid(chatSessionId);
        }
        const execRes = executeChartActions(data.actions);
        chatLog.push({
          role: 'assistant',
          content: data.reply || '(빈 응답)',
          reasoning: data.reasoning || '',
          executedActions: execRes.labels,
          navigated: execRes.navigated,
          meta: `${data.provider || chatCfg.provider}${data.model ? ' · ' + data.model : ''}`,
        });
        refreshWikiSessions(false);
      }
    } catch (err) {
      chatLog.push({
        role: 'error',
        content: `채팅 요청 실패: ${err?.message || err}`,
      });
    } finally {
      chatBusy = false;
      saveChatLog(chatLog);
      if (sendBtn) sendBtn.disabled = false;
      renderChatLogDom();
    }
  }

  function renderChatSettingsDom() {
    const box = $('cacSettings');
    if (!box) return;
    box.hidden = !chatCfgOpen;
    if (!chatCfgOpen) return;
    box.replaceChildren();

    const mkField = (labelText, inputEl) => {
      const f = el('label', 'cacField');
      f.append(el('span', 'cacFieldLbl', labelText), inputEl);
      return f;
    };

    const provSel = el('select', 'cacInput');
    for (const [val, txt] of [
      ['local', '로컬 모델 (Strata Qwen4-35B / Ollama)'],
      ['codex', 'Codex CLI (설치된 codex 실행)'],
      ['external', '외부 API (OpenAI 호환)'],
    ]) {
      const opt = el('option', null, txt);
      opt.value = val;
      if (chatCfg.provider === val) opt.selected = true;
      provSel.append(opt);
    }
    provSel.onchange = () => {
      chatCfg.provider = provSel.value;
      if (chatCfg.provider === 'local' && (!chatCfg.baseUrl || chatCfg.baseUrl.includes('api.openai.com'))) {
        chatCfg.baseUrl = DEFAULT_LOCAL_URL;
        if (!chatCfg.model) chatCfg.model = DEFAULT_LOCAL_MODEL;
      } else if (chatCfg.provider === 'external' && (!chatCfg.baseUrl || chatCfg.baseUrl.includes('127.0.0.1'))) {
        chatCfg.baseUrl = 'https://api.openai.com/v1';
      }
      saveChatCfg(chatCfg);
      syncChatHeaderState();
      renderChatSettingsDom();
    };
    box.append(mkField('AI 공급자', provSel));

    if (chatCfg.provider !== 'codex') {
      const urlIn = el('input', 'cacInput');
      urlIn.type = 'text';
      urlIn.value = chatCfg.baseUrl;
      urlIn.placeholder = chatCfg.provider === 'local' ? DEFAULT_LOCAL_URL : 'https://api.openai.com/v1';
      urlIn.onchange = () => { chatCfg.baseUrl = urlIn.value.trim(); saveChatCfg(chatCfg); };
      box.append(mkField('Base URL', urlIn));
    }

    const modelIn = el('input', 'cacInput');
    modelIn.type = 'text';
    modelIn.value = chatCfg.model;
    modelIn.placeholder = chatCfg.provider === 'local' ? DEFAULT_LOCAL_MODEL : chatCfg.provider === 'codex' ? '(비워두면 기본 모델)' : 'gpt-4o-mini';
    modelIn.onchange = () => { chatCfg.model = modelIn.value.trim(); saveChatCfg(chatCfg); };
    box.append(mkField('모델명', modelIn));

    if (chatCfg.provider === 'external') {
      const keyIn = el('input', 'cacInput');
      keyIn.type = 'password';
      keyIn.value = chatCfg.apiKey;
      keyIn.placeholder = 'API 키 (또는 서버 환경변수 CHART_CHAT_API_KEY)';
      keyIn.onchange = () => { chatCfg.apiKey = keyIn.value.trim(); saveChatCfg(chatCfg); };
      box.append(mkField('API Key', keyIn));
    }
  }

  function ensureSidebarAiChat() {
    const wl = $('watchlistPanel');
    if (!wl || !wl.parentElement) return;
    let panel = $('chartAiChatPanel');
    if (panel) {
      syncChatHeaderState();
      requestAnimationFrame(alignSidebarToLogicCard);
      return;
    }
    panel = el('section', 'chartAiChatPanel');
    panel.id = 'chartAiChatPanel';
    panel.setAttribute('aria-label', 'AI 차트 어시스턴트 채팅');

    const head = el('div', 'cacHead');
    const titleWrap = el('div', 'cacTitleWrap');
    const provBadge = el('span', 'cacProvBadge');
    provBadge.id = 'cacProvBadge';
    titleWrap.append(el('h2', 'cacTitle', 'AI 채팅'), provBadge);

    const actions = el('div', 'cacActions');
    const ctxBtn = el('button', 'cacMiniBtn');
    ctxBtn.id = 'cacCtxToggle';
    ctxBtn.type = 'button';
    ctxBtn.onclick = () => {
      chatCfg.attachCtx = !chatCfg.attachCtx;
      saveChatCfg(chatCfg);
      syncChatHeaderState();
    };
    const thinkBtn = el('button', 'cacMiniBtn');
    thinkBtn.id = 'cacThinkToggle';
    thinkBtn.type = 'button';
    thinkBtn.title = 'Qwen4 심층 추론 모드 ON/OFF';
    thinkBtn.onclick = () => {
      chatCfg.thinking = !chatCfg.thinking;
      saveChatCfg(chatCfg);
      syncChatHeaderState();
    };
    const cfgBtn = el('button', 'cacMiniBtn', '⚙');
    cfgBtn.type = 'button';
    cfgBtn.title = 'AI 공급자 · 모델 설정';
    cfgBtn.onclick = () => { chatCfgOpen = !chatCfgOpen; renderChatSettingsDom(); };

    actions.append(thinkBtn, ctxBtn, cfgBtn);
    head.append(titleWrap, actions);

    // session-wiki 통합 세션 선택 + 새 대화 바
    const sessionBar = el('div', 'cacSessionBar');
    const sessionSel = el('select', 'cacSessionSelect');
    sessionSel.id = 'cacSessionSelect';
    sessionSel.title = 'session-wiki에 저장된 대화 세션 전환';
    sessionSel.onchange = () => selectWikiSession(sessionSel.value);
    const newBtn = el('button', 'cacNewBtn', '+ 새 대화');
    newBtn.id = 'cacNewChatBtn';
    newBtn.type = 'button';
    newBtn.title = '이전 대화를 session-wiki에 보존하고 새 대화 세션 시작';
    newBtn.onclick = startNewChatSession;
    sessionBar.append(sessionSel, newBtn);

    const settings = el('div', 'cacSettings');
    settings.id = 'cacSettings';
    settings.hidden = true;

    const quick = el('div', 'cacQuick');
    for (const [lbl, q] of [
      ['차트 진단', '현재 차트의 5단계 조건과 진입/관망 근거를 핵심만 정리해줘.'],
      ['진입·손절가', '현재 차트 기준으로 진입 적정 구간, 손절가, 1차 목표가와 리스크를 정리해줘.'],
      ['매물대·지지저항', '현재 매물대(POC)와 가까운 지지·저항 구간 관점에서 주의할 자리를 알려줘.'],
    ]) {
      const qb = el('button', 'cacQuickBtn', lbl);
      qb.type = 'button';
      qb.onclick = () => sendAiChatMessage(q);
      quick.append(qb);
    }

    const log = el('div', 'cacLog');
    log.id = 'cacLog';

    const form = el('form', 'cacForm');
    const input = el('textarea', 'cacTextarea');
    input.id = 'cacInput';
    input.rows = 2;
    input.placeholder = '현재 차트에 대해 질문하세요... (Enter 전송)';
    input.onkeydown = e => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        const val = input.value;
        input.value = '';
        sendAiChatMessage(val);
      }
    };
    const sendBtn = el('button', 'cacSendBtn', '전송');
    sendBtn.id = 'cacSendBtn';
    sendBtn.type = 'submit';
    form.onsubmit = e => {
      e.preventDefault();
      const val = input.value;
      input.value = '';
      sendAiChatMessage(val);
    };
    form.append(input, sendBtn);

    panel.append(head, sessionBar, settings, quick, log, form);
    wl.after(panel);
    syncChatHeaderState();
    renderSessionSelectDom();
    renderChatLogDom();
    alignSidebarToLogicCard();
    if (!chatSessionsLoaded) {
      chatSessionsLoaded = true;
      refreshWikiSessions(true);
    }
  }

  let _alignWired = false;
  function alignSidebarToLogicCard() {
    const side = document.querySelector('.workspaceSide');
    const primary = document.querySelector('.workspacePrimary');
    const verdict = $('verdictPanel');
    const logic = $('logicStructurePanel');
    const wl = $('watchlistPanel');
    const chat = $('chartAiChatPanel');
    const chartBottomAnchor = $('chartLayerPanel') || $('chartWrap');
    if (!side || !primary || !logic || !wl) return;
    if (window.innerWidth <= 1000) {
      side.style.paddingTop = '';
      wl.style.height = '';
      if (chat) chat.style.height = '';
      return;
    }
    const topAnchor = verdict || logic;
    const offsetTop = Math.max(0, Math.round(topAnchor.getBoundingClientRect().top - primary.getBoundingClientRect().top));
    side.style.paddingTop = `${offsetTop}px`;
    const totalH = Math.round(logic.getBoundingClientRect().bottom - topAnchor.getBoundingClientRect().top);
    if (totalH >= 160) wl.style.height = `${totalH}px`;
    if (chat && chartBottomAnchor) {
      const chatTop = chat.getBoundingClientRect().top;
      const targetBottom = chartBottomAnchor.getBoundingClientRect().bottom;
      const chatH = Math.round(targetBottom - chatTop);
      if (chatH >= 360) chat.style.height = `${chatH}px`;
    }
    if (!_alignWired) {
      _alignWired = true;
      window.addEventListener('resize', () => requestAnimationFrame(alignSidebarToLogicCard), {passive: true});
      try { new ResizeObserver(() => requestAnimationFrame(alignSidebarToLogicCard)).observe(logic); } catch (_) {}
      if (verdict) { try { new ResizeObserver(() => requestAnimationFrame(alignSidebarToLogicCard)).observe(verdict); } catch (_) {} }
      if (chartBottomAnchor) { try { new ResizeObserver(() => requestAnimationFrame(alignSidebarToLogicCard)).observe(chartBottomAnchor); } catch (_) {} }
      try { new ResizeObserver(() => requestAnimationFrame(alignSidebarToLogicCard)).observe(primary); } catch (_) {}
    }
  }

  let _paCacheKey = '', _paCacheVal = [];
  function detectPriceActionSignals(frame, endIdx) {
    const bars = frame?.candles;
    if (!Array.isArray(bars) || endIdx < 21 || !window.ChartSignalMath) return [];
    const last = bars[endIdx];
    const key = `${frame.symbol || ''}|${frame.tf || ''}|${bars.length}|${endIdx}|${last?.time}|${last?.close}`;
    if (key === _paCacheKey) return _paCacheVal;
    _paCacheKey = key;
    _paCacheVal = window.ChartSignalMath.detectPriceActionSignals(frame, endIdx, fmtPrice);
    return _paCacheVal;
  }

  let _trendCacheKey = '', _trendCacheVal = null;
  function computeTrendGeometry(bars, endIdx) {
    if (!Array.isArray(bars) || endIdx < 14 || !window.ChartSignalMath) return null;
    const bEnd = bars[endIdx], bStart = bars[Math.max(0, endIdx - 68)];
    const tKey = `${bars.length}|${endIdx}|${bStart?.time}|${bEnd?.time}|${bEnd?.close}`;
    if (tKey === _trendCacheKey) return _trendCacheVal;
    _trendCacheKey = tKey;
    _trendCacheVal = window.ChartSignalMath.computeTrendGeometry(bars, endIdx);
    return _trendCacheVal;
  }

  let activeScaleMode = 0; // 0: Normal, 1: Logarithmic, 2: Percentage
  let ohlcDefaultFrame = null, ohlcDefaultIdx = -1;

  function renderOhlcHud(frame, idx) {
    const box = $('chartOhlcHud');
    if (!box) return;
    const bars = frame?.candles;
    if (!Array.isArray(bars) || !bars.length) { box.hidden = true; return; }
    const i = Math.max(0, Math.min(bars.length - 1, idx >= 0 ? idx : bars.length - 1));
    const b = bars[i];
    if (!b) { box.hidden = true; return; }
    const prev = i > 0 ? bars[i - 1] : null;
    const chgPct = prev && finite(prev.close) && prev.close > 0 ? ((b.close / prev.close - 1) * 100) : null;
    const isUp = chgPct != null ? chgPct >= 0 : (b.close >= b.open);
    const toneCls = isUp ? 'is-up' : 'is-dn';

    const sym = (typeof S !== 'undefined' && S?.symbol) ? S.symbol : (frame.symbol || '');
    const tfName = typeof tfWord === 'function' ? tfWord() : (frame.tf || '');
    const timeStr = typeof fmtT === 'function' ? fmtT(b.time) : String(b.time ?? '');

    box.hidden = false;
    box.replaceChildren();
    const row1 = el('div', 'ohlcRow1');
    row1.append(
      el('span', 'ohlcSym', `${sym}${tfName ? ' · ' + tfName : ''}`),
      el('span', 'ohlcTime', timeStr),
      el('span', 'ohlcKv', `시 ${fmtPrice(b.open)}`),
      el('span', 'ohlcKv', `고 ${fmtPrice(b.high)}`),
      el('span', 'ohlcKv', `저 ${fmtPrice(b.low)}`),
      el('span', `ohlcKv ohlcClose ${toneCls}`, `종 ${fmtPrice(b.close)}${chgPct != null ? ' (' + fmtPct(chgPct) + ')' : ''}`),
      el('span', 'ohlcKv ohlcVol', `거래량 ${fmtVol(Number(b.volume))}`)
    );

    const maSpecs = [
      {k: 'sma20', label: 'SMA20', col: '#60a5fa'},
      {k: 'sma60', label: 'SMA60', col: '#f59e0b'},
      {k: 'sma120', label: 'SMA120', col: '#c084fc'},
      {k: 'sma200', label: 'SMA200', col: '#34d399'},
    ];
    const row2 = el('div', 'ohlcRow2');
    let hasMa = false;
    for (const m of maSpecs) {
      const val = lineAt(frame, m.k, b.time);
      if (!finite(val)) continue;
      hasMa = true;
      const item = el('span', 'ohlcMa');
      const dot = el('i', 'ohlcDot');
      dot.style.background = m.col;
      item.append(dot, el('span', 'ohlcMaLbl', m.label), el('span', 'ohlcMaVal', fmtPrice(val)));
      row2.append(item);
    }
    box.append(row1);
    if (hasMa) box.append(row2);
  }

  function syncScaleButtons() {
    const bar = $('chartScaleBar');
    if (!bar) return;
    const logBtn = bar.querySelector('[data-scale="log"]');
    const pctBtn = bar.querySelector('[data-scale="pct"]');
    if (logBtn) {
      logBtn.classList.toggle('is-on', activeScaleMode === 1);
      logBtn.setAttribute('aria-pressed', String(activeScaleMode === 1));
    }
    if (pctBtn) {
      pctBtn.classList.toggle('is-on', activeScaleMode === 2);
      pctBtn.setAttribute('aria-pressed', String(activeScaleMode === 2));
    }
  }

  let chartHoverX = null, chartHoverY = null;

  function ensureChartOverlayHosts() {
    const wrap = $('chartWrap');
    const chartEl = $('chart');
    if (!wrap || !chartEl) return null;

    let svg = $('chartZoneOverlay');
    if (!svg) {
      svg = document.createElementNS(SVG_NS, 'svg');
      svg.id = 'chartZoneOverlay';
      svg.classList.add('chartZoneOverlay');
      svg.setAttribute('aria-hidden', 'true');
      chartEl.append(svg);
    }

    let ohlc = $('chartOhlcHud');
    if (!ohlc) {
      ohlc = el('div', 'chartOhlcHud');
      ohlc.id = 'chartOhlcHud';
      ohlc.setAttribute('aria-label', '선택 봉 시고저종 및 이평선 요약');
      wrap.append(ohlc);
    }

    let hud = $('chartPatternHud');
    if (!hud) {
      hud = el('div', 'chartPatternHud');
      hud.id = 'chartPatternHud';
      hud.setAttribute('aria-label', '차트 패턴 및 신호 근거');
      wrap.append(hud);
    }

    let scaleBar = $('chartScaleBar');
    if (!scaleBar) {
      scaleBar = el('div', 'chartScaleBar');
      scaleBar.id = 'chartScaleBar';
      scaleBar.setAttribute('role', 'group');
      scaleBar.setAttribute('aria-label', '가격축 스케일 전환');
      const mkScaleBtn = (key, label, title, onClick) => {
        const b = el('button', 'scalePillBtn', label);
        b.type = 'button';
        b.dataset.scale = key;
        b.title = title;
        b.onclick = onClick;
        return b;
      };
      const applyMode = mode => {
        activeScaleMode = activeScaleMode === mode ? 0 : mode;
        try { chart.priceScale('right').applyOptions({mode: activeScaleMode}); } catch (_) {}
        syncScaleButtons();
        if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay);
      };
      scaleBar.append(
        mkScaleBtn('log', 'LOG', '로그 스케일 전환 (장기 차트·급등주 비교에 유용)', () => applyMode(1)),
        mkScaleBtn('pct', '%', '변화율(%) 스케일 전환', () => applyMode(2)),
        mkScaleBtn('auto', 'AUTO', '가격축 자동 맞춤', () => {
          try { chart.priceScale('right').applyOptions({autoScale: true}); } catch (_) {}
          if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay);
        })
      );
      wrap.append(scaleBar);
      syncScaleButtons();
    }

    let pop = $('chartSignalPopover');
    if (!pop) {
      pop = el('aside', 'chartSignalPopover');
      pop.id = 'chartSignalPopover';
      pop.setAttribute('role', 'dialog');
      pop.setAttribute('aria-label', '차트 신호 근거');
      pop.hidden = true;
      wrap.append(pop);
    }

    if (!zoneWired && typeof chart !== 'undefined' && chart && typeof candles !== 'undefined' && candles) {
      zoneWired = true;
      const schedule = () => { if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay); };
      try {
        chart.timeScale().subscribeVisibleLogicalRangeChange(schedule);
        chart.timeScale().subscribeVisibleTimeRangeChange(schedule);
        chart.subscribeCrosshairMove(param => {
          if (!ohlcDefaultFrame?.candles?.length) return;
          if (!param || param.time == null) {
            renderOhlcHud(ohlcDefaultFrame, ohlcDefaultIdx);
            return;
          }
          const bars = ohlcDefaultFrame.candles;
          let hit = -1;
          for (let i = bars.length - 1; i >= 0; i--) {
            if (bars[i]?.time === param.time) { hit = i; break; }
          }
          renderOhlcHud(ohlcDefaultFrame, hit >= 0 ? hit : ohlcDefaultIdx);
        });
      } catch (_) {}
      try { new ResizeObserver(schedule).observe(chartEl); } catch (_) {}
      chartEl.addEventListener('pointermove', e => {
        const rect = chartEl.getBoundingClientRect();
        chartHoverX = e.clientX - rect.left;
        chartHoverY = e.clientY - rect.top;
        schedule();
      }, {passive: true});
      chartEl.addEventListener('pointerleave', () => {
        chartHoverX = null;
        chartHoverY = null;
        schedule();
      }, {passive: true});
      for (const ev of ['wheel', 'pointerup', 'dblclick']) {
        chartEl.addEventListener(ev, schedule, {passive: true});
      }
      document.addEventListener('keydown', e => {
        if (e.key === 'Escape' && pop && !pop.hidden) {
          pop.hidden = true;
          if (lastPopContext) dismissedPopKey = lastPopContext.key;
        }
      });
    }
    return {svg, hud, pop};
  }

  function drawZoneOverlay() {
    zoneRaf = 0;
    const svg = $('chartZoneOverlay');
    const chartEl = $('chart');
    if (!svg || !chartEl || !zoneState || typeof candles === 'undefined' || !candles || typeof chart === 'undefined' || !chart) return;
    const w = chartEl.clientWidth, h = chartEl.clientHeight;
    if (!w || !h) return;
    svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
    svg.replaceChildren();

    const rightW = (() => { try { return chart.priceScale('right').width() || 64; } catch (_) { return 64; } })();
    const plotW = Math.max(0, w - rightW);
    const plotH = Math.max(0, h - (() => { try { return chart.timeScale().height() || 26; } catch (_) { return 26; } })());
    const toY = p => { try { const y = candles.priceToCoordinate(p); return finite(y) ? y : null; } catch (_) { return null; } };
    const addNode = (tag, attrs) => {
      const n = document.createElementNS(SVG_NS, tag);
      for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
      svg.append(n);
      return n;
    };

    // 0) 상승·하락 평행 추세 채널 또는 삼각수렴선 (클립된 차트 플롯 영역 내부)
    // 공용 SVG 그라데이션 정의 (세련된 페이드 아웃 라인·매물대·진입 구간용)
    const sharedDefs = addNode('defs', {});
    const mkGrad = (id, x1, y1, x2, y2, stops) => {
      const lg = document.createElementNS(SVG_NS, 'linearGradient');
      lg.setAttribute('id', id);
      lg.setAttribute('x1', x1); lg.setAttribute('y1', y1);
      lg.setAttribute('x2', x2); lg.setAttribute('y2', y2);
      for (const [off, col, op] of stops) {
        const stp = document.createElementNS(SVG_NS, 'stop');
        stp.setAttribute('offset', off);
        stp.setAttribute('stop-color', col);
        stp.setAttribute('stop-opacity', String(op));
        lg.append(stp);
      }
      sharedDefs.append(lg);
    };
    mkGrad('srGradRes', '0%', '0%', '100%', '0%', [['0%', '#f87171', 0.28], ['20%', '#f87171', 0.80], ['80%', '#f87171', 0.80], ['100%', '#f87171', 0.28]]);
    mkGrad('srGradSup', '0%', '0%', '100%', '0%', [['0%', '#34d399', 0.28], ['20%', '#34d399', 0.80], ['80%', '#34d399', 0.80], ['100%', '#34d399', 0.28]]);
    mkGrad('vpGradPeak', '0%', '0%', '100%', '0%', [['0%', '#a78bfa', 0.28], ['72%', '#8b5cf6', 0.12], ['100%', '#8b5cf6', 0.02]]);
    mkGrad('vpGradNorm', '0%', '0%', '100%', '0%', [['0%', '#94a3b8', 0.20], ['72%', '#94a3b8', 0.08], ['100%', '#94a3b8', 0.01]]);
    mkGrad('entryBandGrad', '0%', '0%', '100%', '0%', [['0%', '#22c55e', 0.14], ['50%', '#22c55e', 0.22], ['100%', '#22c55e', 0.14]]);

    const trend = showTrendOverlay ? zoneState.trend : null;
    if (trend) {
      const toX = i => { try { const x = chart.timeScale().logicalToCoordinate(i); return finite(x) ? x : null; } catch (_) { return null; } };
      const x0 = toX(trend.x0), x1 = toX(trend.x1);
      const yu0 = toY(trend.u0), yu1 = toY(trend.u1);
      const yl0 = toY(trend.l0), yl1 = toY(trend.l1);
      if (x0 != null && x1 != null && yu0 != null && yu1 != null && yl0 != null && yl1 != null) {
        const clip = document.createElementNS(SVG_NS, 'clipPath');
        clip.setAttribute('id', 'trendPlotClip');
        const clipRect = document.createElementNS(SVG_NS, 'rect');
        clipRect.setAttribute('x', '0'); clipRect.setAttribute('y', '0');
        clipRect.setAttribute('width', String(plotW)); clipRect.setAttribute('height', String(plotH));
        clip.append(clipRect); sharedDefs.append(clip);

        const isTri = trend.kind === 'triangle';
        const isUp = trend.dir === 'up';
        const isDown = trend.dir === 'down';
        const baseHex = isTri ? '#38bdf8' : isUp ? '#34d399' : isDown ? '#f87171' : '#38bdf8';
        mkGrad('trendFillGrad', '0%', '0%', '0%', '100%', [
          ['0%', baseHex, 0.09],
          ['50%', baseHex, 0.025],
          ['100%', baseHex, 0.08],
        ]);

        const g = addNode('g', {'clip-path': 'url(#trendPlotClip)'});
        const gNode = (tag, attrs) => {
          const n = document.createElementNS(SVG_NS, tag);
          for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
          g.append(n);
          return n;
        };

        // 부드러운 그라데이션 채널/삼각 영역 채우기
        gNode('polygon', {points: `${x0},${yu0} ${x1},${yu1} ${x1},${yl1} ${x0},${yl0}`, fill: 'url(#trendFillGrad)'});
        // 정교한 1.1px 헤어라인 상·하단 경계선
        gNode('line', {x1: x0, y1: yu0, x2: x1, y2: yu1, stroke: baseHex, 'stroke-width': 1.1, opacity: 0.82, 'stroke-linecap': 'round'});
        gNode('line', {x1: x0, y1: yl0, x2: x1, y2: yl1, stroke: baseHex, 'stroke-width': 1.1, opacity: 0.82, 'stroke-linecap': 'round'});

        if (isTri && finite(trend.apexX) && finite(trend.apexY)) {
          // 삼각수렴 예상 꼭짓점까지 미세 점선 연장 + 은은한 꼭짓점 글로우
          const ax = toX(trend.apexX), ay = toY(trend.apexY);
          if (ax != null && ay != null) {
            gNode('line', {x1: x1, y1: yu1, x2: ax, y2: ay, stroke: baseHex, 'stroke-width': 0.9, 'stroke-dasharray': '3 4', opacity: 0.55});
            gNode('line', {x1: x1, y1: yl1, x2: ax, y2: ay, stroke: baseHex, 'stroke-width': 0.9, 'stroke-dasharray': '3 4', opacity: 0.55});
            gNode('circle', {cx: ax, cy: ay, r: 5, fill: baseHex, opacity: 0.16});
            gNode('circle', {cx: ax, cy: ay, r: 2.2, fill: baseHex, opacity: 0.9});
          }
        } else {
          // 평행 채널 중앙선(Midline) — 존재감만 남긴 0.8px 점선
          gNode('line', {
            x1: x0, y1: (yu0 + yl0) / 2,
            x2: x1, y2: (yu1 + yl1) / 2,
            stroke: baseHex, 'stroke-width': 0.8, 'stroke-dasharray': '2.5 5', opacity: 0.34,
          });
        }

        // 미니멀 피벗 앵커 핀 (은은한 헤일로 + 작은 코어)
        for (const pt of (trend.anchors || [])) {
          const px = toX(pt.i), py = toY(pt.p);
          if (px != null && py != null) {
            gNode('circle', {cx: px, cy: py, r: 4.5, fill: baseHex, opacity: 0.15});
            gNode('circle', {cx: px, cy: py, r: 2, fill: '#09090b', stroke: baseHex, 'stroke-width': 1.15});
          }
        }

        // 세련된 다크 글래스 라벨 캡슐 (마이크로 컬러 도트 + 얇은 보더)
        const lx = Math.max(10, Math.min(plotW - 126, (x0 + x1) / 2 - 48));
        const ly = Math.max(44, Math.min(plotH - 22, Math.min(yu0, yu1) - 20));
        const lblW = Math.min(128, trend.label.length * 9.5 + 24);
        gNode('rect', {x: lx, y: ly, width: lblW, height: 17, rx: 8.5, fill: 'rgba(9, 9, 11, 0.84)', stroke: 'rgba(255, 255, 255, 0.14)', 'stroke-width': 0.75});
        gNode('circle', {cx: lx + 8.5, cy: ly + 8.5, r: 2.4, fill: baseHex});
        const t = gNode('text', {x: lx + 15, y: ly + 11.7, fill: '#e4e4e7', 'font-size': 9.8, 'font-weight': 600});
        t.textContent = trend.label;
      }
    }

    // 1) 매물대 박스 (왼쪽 벽 그라데이션 페이드 오버레이 — window.__chartZoneData 미초기화 시 PriceZones 직접 폴백)
    let pzAll = window.__chartZoneData;
    if ((!pzAll || !pzAll.clusters?.length) && typeof PriceZones !== 'undefined' && typeof currentObs === 'function') {
      try {
        const curO = currentObs();
        if (curO?.f?.candles?.length) {
          const built = PriceZones.build(curO.f.candles, curO.oi);
          if (built) {
            pzAll = {
              close: built.close,
              gaps: built.gaps.filter(x => x.state !== 'full').slice(0, 3),
              levels: built.levels.slice(0, 4),
              clusters: built.clusters.slice().sort((a, b) => Math.abs(a.low - built.close) - Math.abs(b.low - built.close)).slice(0, 3),
            };
          }
        }
      } catch (_) {}
    }
    const smaSelect = $('priceIndicatorChoice');
    const smaOn = !smaSelect || smaSelect.value !== 'none';
    const rightSafe = smaOn ? 78 : 6; // 우측 SMA 20/60/120/200 라벨과 겹치지 않도록 안전 여백 확보
    const isHoverNear = (yTop, yBot, pad = 18) =>
      chartHoverY != null && chartHoverY >= (yTop - pad) && chartHoverY <= (yBot + pad);
    const hoverPillYs = [];
    const drawHoverBadge = (text, anchorY, dotCol, borderCol, textCol) => {
      const pillW = Math.min(248, text.length * 5.9 + 20);
      const baseX = chartHoverX != null ? chartHoverX + 16 : plotW * 0.5 - pillW / 2;
      const pillX = Math.max(12, Math.min(plotW - rightSafe - pillW - 10, baseX));
      let pillY = anchorY > 24 ? anchorY - 19 : anchorY + 5;
      while (hoverPillYs.some(py => Math.abs(py - pillY) < 18)) {
        pillY += 18;
      }
      pillY = Math.max(6, Math.min(plotH - 18, pillY));
      hoverPillYs.push(pillY);
      addNode('rect', {
        x: pillX, y: pillY, width: pillW, height: 16, rx: 8,
        fill: 'rgba(11, 13, 18, 0.92)', stroke: borderCol, 'stroke-width': 0.9,
      });
      addNode('circle', {cx: pillX + 7.5, cy: pillY + 8, r: 2.2, fill: dotCol});
      const t = addNode('text', {x: pillX + 13.5, y: pillY + 11.2, fill: textCol, 'font-size': 9.3, 'font-weight': 600});
      t.textContent = text;
    };
    const clusters = showVolumeOverlay ? (pzAll?.clusters || []) : [];
    const maxShare = Math.max(0.05, ...clusters.map(c => Number(c.share) || 0));
    const vpPlacedYs = [];
    for (const c of clusters) {
      const yTop = toY(c.high), yBot = toY(c.low);
      if (yTop == null || yBot == null) continue;
      const top = Math.max(0, Math.min(yTop, yBot));
      const bot = Math.min(plotH, Math.max(yTop, yBot));
      const bh = Math.max(10, bot - top);
      if (top >= plotH || bot <= 0) continue;
      const bw = Math.round(Math.max(175, plotW * 0.16) + ((Number(c.share) || 0) / maxShare) * Math.max(150, plotW * 0.20));
      addNode('rect', {
        x: 0, y: top, width: bw, height: bh, rx: 2,
        fill: c.peak ? 'url(#vpGradPeak)' : 'url(#vpGradNorm)',
      });
      // 상·하단 아주 얇은 헤어라인 경계 + 왼쪽 2px 엣지 바
      addNode('line', {x1: 0, y1: top, x2: bw * 0.78, y2: top, stroke: c.peak ? 'rgba(167, 139, 250, 0.32)' : 'rgba(148, 163, 184, 0.16)', 'stroke-width': 0.6});
      addNode('rect', {
        x: 0, y: top, width: 2, height: bh, rx: 1,
        fill: c.peak ? 'rgba(167, 139, 250, 0.8)' : 'rgba(148, 163, 184, 0.45)',
      });
      const midPrice = (Number(c.low) + Number(c.high)) / 2;
      const notional = fmtNotional(Number(c.volume), midPrice);
      const pctText = `매물대 ${((Number(c.share) || 0) * 100).toFixed(1)}%${notional ? ' · ' + notional : ''}`;
      const rangeText = `${fmtPrice(c.low)} ~ ${fmtPrice(c.high)}`;
      const midY = top + bh / 2;
      if (c.peak) {
        // POC (최다 매물대) 얇은 기준선 — 평소엔 선만, 마우스 호버 시 배지 표시
        const yPoc = toY(midPrice);
        if (yPoc != null && yPoc > 14 && yPoc < plotH - 14) {
          const hot = isHoverNear(yPoc, yPoc, 18);
          addNode('line', {
            x1: bw, y1: yPoc, x2: plotW, y2: yPoc,
            stroke: hot ? 'rgba(196, 181, 253, 0.95)' : 'rgba(196, 181, 253, 0.42)',
            'stroke-width': hot ? 1.3 : 0.85,
            'stroke-dasharray': '3 4',
          });
          if (hot) {
            drawHoverBadge(`POC ${fmtPrice(midPrice)} (최다 매물대)`, yPoc, '#a78bfa', 'rgba(167, 139, 250, 0.78)', '#ddd6fe');
          }
        }
      }
      if (bh >= 28) {
        vpPlacedYs.push(midY);
        const l1 = addNode('text', {
          x: 8, y: midY - 2,
          fill: c.peak ? 'rgba(221, 214, 254, 0.94)' : 'rgba(226, 232, 240, 0.84)',
          'font-size': 9.6, 'font-weight': 600,
        });
        l1.textContent = pctText;
        const l2 = addNode('text', {
          x: 8, y: midY + 10.5,
          fill: c.peak ? 'rgba(196, 181, 253, 0.86)' : 'rgba(203, 213, 225, 0.78)',
          'font-size': 9.2, 'font-weight': 500,
        });
        l2.textContent = rangeText;
      } else if (!vpPlacedYs.some(py => Math.abs(py - midY) < 17)) {
        vpPlacedYs.push(midY);
        const compactText = `${pctText} · ${rangeText}`;
        const pillW = Math.min(Math.max(120, plotW * 0.42), compactText.length * 5.6 + 16);
        const pillY = Math.max(4, Math.min(plotH - 18, midY - 8));
        addNode('rect', {
          x: 6, y: pillY, width: pillW, height: 16, rx: 4,
          fill: 'rgba(9, 9, 11, 0.78)',
          stroke: c.peak ? 'rgba(167, 139, 250, 0.36)' : 'rgba(148, 163, 184, 0.24)',
          'stroke-width': 0.65,
        });
        const lbl = addNode('text', {
          x: 12, y: pillY + 11.1,
          fill: c.peak ? '#ddd6fe' : '#e2e8f0',
          'font-size': 9.2, 'font-weight': 600,
        });
        lbl.textContent = compactText;
      }
    }
    const pz = showSrZones ? pzAll : null;

    // 2) 가장 가까운 미채움 갭 1곳만 표시 — 평소엔 은은한 밴드, 호버 시 상세 배지
    const classifiedGaps = showSrZones ? (zoneState.classifiedGaps || []).filter(g => g.kind !== 'common' && (!g.filled || g.kind === 'exhaustion')) : [];
    const rawGaps = classifiedGaps.length ? classifiedGaps : (pz?.gaps || []);
    const close = zoneState.close;
    const gapsToDraw = rawGaps.length
      ? [rawGaps.slice().sort((a, b) => Math.abs(((a.low + a.high) / 2) - close) - Math.abs(((b.low + b.high) / 2) - close))[0]]
      : [];
    const toGapX = i => {
      if (!finite(i)) return 0;
      try { const x = chart.timeScale().logicalToCoordinate(i); return finite(x) ? Math.max(0, Math.min(plotW - 80, x)) : 0; } catch (_) { return 0; }
    };
    for (const g of gapsToDraw) {
      const yTop = toY(g.high), yBot = toY(g.low);
      if (yTop == null || yBot == null) continue;
      const top = Math.max(0, Math.min(yTop, yBot));
      const bot = Math.min(plotH, Math.max(yTop, yBot));
      if (bot - top < 2 || top >= plotH || bot <= 0) continue;
      const isExh = g.kind === 'exhaustion';
      const isBrk = g.kind === 'breakaway';
      const isUp = g.dir === 'up';
      const gh = Math.max(6, bot - top);
      const hot = isHoverNear(top, top + gh, 14);
      const fillCol = isExh ? `rgba(239, 68, 68, ${hot ? 0.22 : 0.10})` : isBrk ? `rgba(34, 197, 94, ${hot ? 0.20 : 0.09})` : (isUp ? `rgba(245, 158, 11, ${hot ? 0.20 : 0.09})` : `rgba(56, 189, 248, ${hot ? 0.20 : 0.09})`);
      const strokeCol = isExh ? `rgba(248, 113, 113, ${hot ? 0.90 : 0.45})` : isBrk ? `rgba(74, 222, 128, ${hot ? 0.88 : 0.44})` : (isUp ? `rgba(251, 191, 36, ${hot ? 0.88 : 0.42})` : `rgba(56, 189, 248, ${hot ? 0.88 : 0.44})`);
      const dotCol = isExh ? '#f87171' : isBrk ? '#4ade80' : (isUp ? '#fbbf24' : '#38bdf8');
      const textCol = isExh ? '#fecaca' : isBrk ? '#bbf7d0' : (isUp ? '#fde68a' : '#bae6fd');
      const gx = toGapX(g.fromIndex ?? g.i);
      const gw = Math.max(40, plotW - gx);
      addNode('rect', {x: gx, y: top, width: gw, height: gh, fill: fillCol});
      addNode('line', {x1: gx, y1: top, x2: plotW, y2: top, stroke: strokeCol, 'stroke-width': hot ? 1.15 : 0.75, 'stroke-dasharray': isBrk ? '' : '4 3'});
      addNode('line', {x1: gx, y1: top + gh, x2: plotW, y2: top + gh, stroke: strokeCol, 'stroke-width': hot ? 1.15 : 0.75, 'stroke-dasharray': isBrk ? '' : '4 3'});
      if (hot) {
        const shortGap = g.kind === 'breakaway' ? '돌파 갭' : g.kind === 'runaway' ? '지속 갭' : g.kind === 'exhaustion' ? '소진 갭' : (isUp ? '상승 갭' : '하락 갭');
        drawHoverBadge(`${shortGap} ${fmtPrice(g.low)} ~ ${fmtPrice(g.high)}`, top, dotCol, strokeCol, textCol);
      }
    }

    // 3) 핵심선 ① 진입 적정 구간 — 평소엔 깔끔한 밴드·레일만, 마우스 호버 시 상세 배지 표시
    if (showEntryBand && finite(zoneState.refPrice) && finite(zoneState.chaseLimit)) {
      const y1 = toY(zoneState.chaseLimit);
      const y2 = toY(zoneState.refPrice);
      if (y1 != null && y2 != null) {
        const top = Math.max(0, Math.min(y1, y2));
        const bot = Math.min(plotH, Math.max(y1, y2));
        const bandH = bot - top;
        if (top < plotH && bot > 0) {
          const hot = isHoverNear(top, bot, 16);
          if (bandH > 1.5) {
            addNode('rect', {x: 0, y: top, width: plotW, height: bandH, fill: 'url(#entryBandGrad)', opacity: hot ? 1.0 : 0.72});
          }
          addNode('line', {x1: 0, y1: top, x2: plotW, y2: top, stroke: hot ? 'rgba(74, 222, 128, 0.92)' : 'rgba(74, 222, 128, 0.48)', 'stroke-width': hot ? 1.2 : 0.8, 'stroke-dasharray': '5 3'});
          addNode('line', {x1: 0, y1: bot, x2: plotW, y2: bot, stroke: hot ? 'rgba(74, 222, 128, 1.0)' : 'rgba(74, 222, 128, 0.72)', 'stroke-width': hot ? 1.5 : 1.05});
          if (hot) {
            const loP = Math.min(zoneState.refPrice, zoneState.chaseLimit);
            const hiP = Math.max(zoneState.refPrice, zoneState.chaseLimit);
            const bandTitle = `${zoneState.zoneBandLabel || '진입 구간'} ${fmtPrice(loP)} ~ ${fmtPrice(hiP)}`;
            drawHoverBadge(bandTitle, top, '#4ade80', 'rgba(74, 222, 128, 0.82)', '#bbf7d0');
          }
        }
      }
    }

    // 4) 핵심선 ②·③ 가장 가까운 1차 저항 & 1차 지지 2선만 유지 — 평소엔 선만, 호버 시 배지 표시
    const rawLevels = !showSrZones ? [] : pz?.levels?.length ? pz.levels : [
      ...(zoneState.res ? [{price: zoneState.res.price, role: '저항'}] : []),
      ...(zoneState.sup ? [{price: zoneState.sup.price, role: '지지'}] : []),
    ];
    const resCandidates = rawLevels.filter(lv => finite(lv.price) && (lv.price > close || String(lv.role || '').includes('저항')))
      .sort((a, b) => Math.abs(a.price - close) - Math.abs(b.price - close));
    const supCandidates = rawLevels.filter(lv => finite(lv.price) && lv.price <= close && !String(lv.role || '').includes('저항'))
      .sort((a, b) => Math.abs(a.price - close) - Math.abs(b.price - close));
    const srItems = [];
    if (resCandidates[0]) srItems.push({price: resCandidates[0].price, isRes: true, label: '1차 저항'});
    if (supCandidates[0]) srItems.push({price: supCandidates[0].price, isRes: false, label: '1차 지지'});
    for (const item of srItems) {
      const y = toY(item.price);
      if (y == null || y < 14 || y > plotH - 14) continue;
      const hot = isHoverNear(y, y, 20);
      const gradUrl = item.isRes ? 'url(#srGradRes)' : 'url(#srGradSup)';
      const bandFill = item.isRes ? `rgba(248, 113, 113, ${hot ? 0.16 : 0.06})` : `rgba(52, 211, 153, ${hot ? 0.16 : 0.06})`;
      const dotCol = item.isRes ? '#f87171' : '#34d399';
      const borderCol = item.isRes ? 'rgba(248, 113, 113, 0.78)' : 'rgba(52, 211, 153, 0.78)';
      const textCol = item.isRes ? '#fecaca' : '#bbf7d0';
      addNode('rect', {x: 0, y: Math.max(0, y - 4), width: plotW, height: 8, fill: bandFill});
      addNode('line', {
        x1: 0, y1: y, x2: plotW, y2: y,
        stroke: hot ? dotCol : gradUrl,
        'stroke-width': hot ? 1.45 : 0.95,
        'stroke-dasharray': '5 4',
        'stroke-linecap': 'round',
      });
      if (hot) {
        const pct = finite(close) ? ((item.price / close - 1) * 100) : null;
        const text = `${item.label} ${fmtPrice(item.price)}${pct != null ? ' (' + fmtPct(pct) + ')' : ''}`;
        drawHoverBadge(text, y, dotCol, borderCol, textCol);
      }
    }

    // 시그널 표시 기간 계산 (기본: 기준봉 또는 현재 보고 있는 과거 구간 기준 최근 3일/3봉만 표시)
    const curFrame = typeof frameOf === 'function' && typeof curSym === 'function' ? frameOf(curSym()) : null;
    const barsForMarkers = curFrame?.candles || [];
    const toEpochSec = t => {
      if (finite(t)) return t;
      if (typeof t === 'string') {
        const ms = Date.parse(t.length === 10 ? `${t}T00:00:00Z` : t);
        return Number.isFinite(ms) ? Math.floor(ms / 1000) : null;
      }
      return null;
    };
    const isInSignalWindow = barIdx => {
      if (!signalRecentOnly || !barsForMarkers.length) return true;
      let anchorIdx = (ohlcDefaultIdx >= 0 && ohlcDefaultIdx < barsForMarkers.length)
        ? ohlcDefaultIdx : (barsForMarkers.length - 1);
      try {
        const vr = chart.timeScale().getVisibleLogicalRange();
        if (vr && finite(vr.to) && vr.to < anchorIdx - 0.5) {
          anchorIdx = Math.max(0, Math.min(barsForMarkers.length - 1, Math.floor(vr.to)));
        }
      } catch (_) {}
      if (barIdx > anchorIdx) return false;
      const tf = (typeof S !== 'undefined' && S?.tf) ? String(S.tf) : String(curFrame?.tf || 'D');
      const isIntraday = /^(M\d+|H\d+|\d+[mh])$/i.test(tf);
      if (isIntraday) {
        const aSec = toEpochSec(barsForMarkers[anchorIdx]?.time);
        const bSec = toEpochSec(barsForMarkers[barIdx]?.time);
        if (aSec != null && bSec != null) return bSec >= aSec - 3 * 86400;
      }
      return barIdx >= anchorIdx - 2;
    };

    // 5) 휩쏘 · 거짓 돌파 · 일일 반전 · 스프링 · 풀백 SVG 마커 (Zinc-950 다크 글래스 필 + 0.8px 포인터)
    if (showPriceAction && Array.isArray(zoneState.priceActions) && zoneState.priceActions.length) {
      const toX = i => { try { const x = chart.timeScale().logicalToCoordinate(i); return finite(x) ? x : null; } catch (_) { return null; } };
      const placedAbove = [], placedBelow = [];
      for (let k = zoneState.priceActions.length - 1; k >= 0; k--) {
        const sig = zoneState.priceActions[k];
        if (!isInSignalWindow(sig.i)) continue;
        const x = toX(sig.i), y = toY(sig.price);
        if (x == null || y == null || x < 24 || x > plotW - 24 || y < 14 || y > plotH - 14) continue;
        const bucket = sig.pos === 'above' ? placedAbove : placedBelow;
        if (bucket.some(px => Math.abs(px - x) < 58)) continue;
        bucket.push(x);

        const col = sig.tone === 'fail' ? '#f87171' : sig.tone === 'warn' ? '#fbbf24' : sig.tone === 'ok' ? '#4ade80' : '#38bdf8';
        const borderCol = sig.tone === 'fail' ? 'rgba(248, 113, 113, 0.5)' : sig.tone === 'warn' ? 'rgba(251, 191, 36, 0.5)' : sig.tone === 'ok' ? 'rgba(74, 222, 128, 0.5)' : 'rgba(56, 189, 248, 0.5)';
        const tagW = Math.max(44, sig.label.length * 9.2 + 16);
        const tagH = 15.5;
        const yEdge = sig.pos === 'above' ? Math.max(38, y - 23) : Math.min(plotH - 22, y + 10);
        const rx = Math.max(4, Math.min(plotW - tagW - 4, x - tagW / 2));

        addNode('line', {
          x1: x, y1: sig.pos === 'above' ? y - 3 : y + 3,
          x2: x, y2: sig.pos === 'above' ? yEdge + tagH : yEdge,
          stroke: col, 'stroke-width': 0.75, 'stroke-dasharray': '2 2', opacity: 0.65,
        });
        addNode('rect', {x: rx, y: yEdge, width: tagW, height: tagH, rx: 7.75, fill: 'rgba(9, 9, 11, 0.88)', stroke: borderCol, 'stroke-width': 0.7});
        const txt = addNode('text', {x: rx + tagW / 2, y: yEdge + 10.8, fill: col, 'font-size': 9.2, 'font-weight': 600, 'text-anchor': 'middle'});
        txt.textContent = sig.label;
      }
    }

    // 6) 세련된 벡터 신호·관찰 마커 (투박한 기본 화살표·원 대체 — 기준 시점 최근 3일/3봉 필터 적용)
    const sleek = Array.isArray(window.__sleekMarkers) ? window.__sleekMarkers : [];
    if (sleek.length && barsForMarkers.length) {
      const barMap = new Map();
      for (let i = 0; i < barsForMarkers.length; i++) barMap.set(barsForMarkers[i].time, {i, bar: barsForMarkers[i]});
      const toX = i => { try { const x = chart.timeScale().logicalToCoordinate(i); return finite(x) ? x : null; } catch (_) { return null; } };
      const lblAbove = [], lblBelow = [];

      for (const m of sleek) {
        const hit = barMap.get(m.time);
        if (!hit || !isInSignalWindow(hit.i)) continue;
        const x = toX(hit.i);
        if (x == null || x < 14 || x > plotW - 14) continue;
        const isAbove = m.position === 'aboveBar';
        const anchorPrice = isAbove ? Number(hit.bar.high) : Number(hit.bar.low);
        const y = toY(anchorPrice);
        if (y == null || y < 12 || y > plotH - 12) continue;

        const col = m.color || '#a1a1aa';
        const isArrow = m.shape === 'arrowUp' || m.shape === 'arrowDown';
        const isUp = m.shape === 'arrowUp';
        const cy = isAbove ? Math.max(20, y - 14) : Math.min(plotH - 16, y + 14);

        if (isArrow) {
          // Apple Liquid Glass 원형 배지 + 상단 스페큘러 하이라이트 + 정교한 선형 화살표
          addNode('circle', {cx: x, cy, r: 9.2, fill: col, opacity: 0.14});
          addNode('circle', {cx: x, cy, r: 8.2, fill: 'rgba(18, 20, 26, 0.86)', stroke: col, 'stroke-width': 1.25});
          addNode('path', {
            d: `M${x - 5.2} ${cy - 3.6}A6.4 6.4 0 0 1 ${x + 5.2} ${cy - 3.6}`,
            fill: 'none', stroke: 'rgba(255, 255, 255, 0.42)', 'stroke-width': 1.0, 'stroke-linecap': 'round',
          });
          const d = isUp
            ? `M${x} ${cy + 3.2}V${cy - 3.2}M${x - 3} ${cy - 0.5}L${x} ${cy - 3.5}L${x + 3} ${cy - 0.5}`
            : `M${x} ${cy - 3.2}V${cy + 3.2}M${x - 3} ${cy + 0.5}L${x} ${cy + 3.5}L${x + 3} ${cy + 0.5}`;
          addNode('path', {d, fill: 'none', stroke: col, 'stroke-width': 1.55, 'stroke-linecap': 'round', 'stroke-linejoin': 'round'});
        } else {
          // 관찰 상태: 미니멀한 글래스 이중 링 도트
          addNode('circle', {cx: x, cy, r: 6.2, fill: col, opacity: 0.22});
          addNode('circle', {cx: x, cy, r: 3.3, fill: col, stroke: 'rgba(255, 255, 255, 0.45)', 'stroke-width': 0.9});
        }

        // 텍스트가 있고 주변 라벨과 겹치지 않을 때만 깔끔한 미니 캡슐 라벨 표시
        const rawText = String(m.text || '').trim();
        if (rawText) {
          const shortText = rawText
            .replace(' 조건', '')
            .replace(/^(잠정\s+)?[ABCF]\s+(진입|이탈)/, '$1$2')
            .replace('최근 10봉 최저가 아래', '10봉 저점 이탈')
            .replace('저점 부근·지지 확인 중', '저점 지지')
            .replace('기준선 접근 주시', '고점 접근');
          const bucket = isAbove ? lblAbove : lblBelow;
          const tw = Math.min(96, shortText.length * 7.8 + 12);
          if (!bucket.some(px => Math.abs(px - x) < tw + 6)) {
            bucket.push(x);
            const ly = isAbove ? Math.max(36, cy - 23) : Math.min(plotH - 18, cy + 10);
            const lx = Math.max(4, Math.min(plotW - tw - 4, x - tw / 2));
            addNode('rect', {x: lx, y: ly, width: tw, height: 15, rx: 4, fill: 'rgba(14, 14, 17, 0.88)', stroke: col, 'stroke-width': 0.75, opacity: 0.94});
            const t = addNode('text', {x: lx + tw / 2, y: ly + 10.8, fill: col, 'font-size': 9.5, 'font-weight': 600, 'text-anchor': 'middle'});
            t.textContent = shortText;
          }
        }
      }
    }
  }
  window.__sleekMarkersEnabled = true;
  window.__redrawChartZones = () => { if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay); };

  function detectBarSignal(obs, entry) {
    const activeRows = (entry.rows || []).filter(r => r.signal === 'entry' || r.signal === 'exit' || r.code === 'candidate' || r.code === 'avoid');
    const isEntry = entry.code === 'candidate' || entry.setupDecision?.code === 'candidate' || activeRows.some(r => r.signal === 'entry' || r.code === 'candidate');
    const isExit = entry.code === 'avoid' || entry.setupDecision?.code === 'avoid' || activeRows.some(r => r.signal === 'exit' || r.code === 'avoid');
    const isChase = entry.code === 'chase' || entry.setupDecision?.code === 'chase';
    const hasSignal = isEntry || isExit || isChase;
    const tone = isExit ? 'exit' : isChase ? 'chase' : isEntry ? 'entry' : 'neutral';
    const names = activeRows.map(r => `${r.id} ${r.signal === 'entry' ? '진입' : r.signal === 'exit' ? '이탈' : r.label || ''}`.trim());
    const headline = names.length
      ? names.join(' · ')
      : isEntry ? '진입 조건 충족' : isExit ? '이탈·주의 신호' : isChase ? '추격 주의' : (obs?.model?.title || entry.label || '관찰 중');
    return {hasSignal, tone, headline, activeRows};
  }

  function openSignalPopover(ctx, forceShow = true) {
    const pop = $('chartSignalPopover');
    if (!pop || !ctx) return;
    lastPopContext = ctx;
    if (!forceShow) return;

    pop.dataset.tone = ctx.sig.tone;
    pop.replaceChildren();

    const head = el('div', 'sigPopHead');
    const badges = el('div', 'sigPopBadges');
    const tfName = typeof tfWord === 'function' ? tfWord() : (S?.tf || 'D');
    badges.append(el('span', 'sigPopTf', tfName), el('span', 'sigPopTitle', ctx.sig.headline));
    const closeBtn = el('button', 'sigPopClose', '×');
    closeBtn.type = 'button';
    closeBtn.setAttribute('aria-label', '신호 근거 닫기');
    closeBtn.onclick = () => { pop.hidden = true; dismissedPopKey = ctx.key; };
    head.append(badges, closeBtn);

    const timeStr = typeof fmtT === 'function' ? fmtT(ctx.bar?.time) : String(ctx.bar?.time ?? '');
    const meta = el('div', 'sigPopMeta', `기준 ${timeStr} · 종가 ${fmtPrice(ctx.close)}${finite(ctx.livePrice) ? ' · 실시간 ' + fmtPrice(ctx.livePrice) : ''}`);
    const reason = el('p', 'sigPopReason', ctx.entry.setupDecision?.reason || ctx.entry.reason || ctx.obs?.model?.reason || '선택한 봉의 조건을 확인합니다.');

    const list = el('ul', 'sigPopList');
    const addItem = (k, v, stCls = '') => {
      const li = el('li', stCls ? `sp-${stCls}` : '');
      li.append(el('span', 'spKey', k), el('span', 'spVal', v));
      list.append(li);
    };

    // 1) 전략별 신호 근거
    for (const r of (ctx.entry.rows || [])) {
      const cls = r.signal === 'entry' || r.code === 'candidate' ? 'pass' : r.signal === 'exit' || r.code === 'avoid' ? 'fail' : '';
      const phaseText = r.signal === 'entry' ? '진입 충족' : r.signal === 'exit' ? '이탈 신호' : r.phase === 'tracking' ? `추적 ${r.signalAge}/3봉` : (r.label || '대기');
      addItem(`${r.id} · ${r.name || '전략'}`, phaseText, cls);
    }
    // 2) 주요 수치 근거
    const st = ctx.st || {};
    if (finite(st.don_hi)) {
      const d = (ctx.close / st.don_hi - 1) * 100;
      addItem('20봉 고점 돌파선', `${fmtPrice(st.don_hi)} (${fmtPct(d)})`, ctx.close > st.don_hi ? 'pass' : '');
    }
    if (finite(st.don_lo)) {
      const d = (ctx.close / st.don_lo - 1) * 100;
      addItem('10봉 저점 방어선', `${fmtPrice(st.don_lo)} (${fmtPct(d)})`, ctx.close < st.don_lo ? 'fail' : 'pass');
    }
    if (finite(ctx.chaseLimit)) {
      addItem('추격 상한선', `${fmtPrice(ctx.chaseLimit)}`, ctx.close > ctx.chaseLimit ? 'warn' : 'pass');
    }
    if (finite(st.rsi14)) {
      addItem('RSI (14)', `${st.rsi14.toFixed(1)}`, st.rsi14 >= 70 ? 'warn' : st.rsi14 <= 30 ? 'pass' : '');
    }
    if (ctx.obs?.model?.title) {
      addItem('차트 관찰 상태', ctx.obs.model.title);
    }
    if (ctx.struct.patterns.length) {
      addItem('탐지 패턴', ctx.struct.patterns.join(' · '));
    }
    if (ctx.recentPa) {
      const cls = ctx.recentPa.tone === 'fail' ? 'fail' : ctx.recentPa.tone === 'warn' ? 'warn' : 'pass';
      addItem(`프라이스 액션 · ${ctx.recentPa.label}`, ctx.recentPa.reason, cls);
    }

    pop.append(head, meta, reason, list);
    pop.hidden = false;
  }

  const VERDICT_ORB_SVGS = {
    buy: '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 14.5 15.5 5.5M9.5 5.5h6v6"/></svg>',
    hold: '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M10 3.2 15.5 5.4v4.7c0 3.6-2.3 5.9-5.5 6.9-3.2-1-5.5-3.3-5.5-6.9V5.4L10 3.2Z"/><path d="m7.5 10.2 1.7 1.7 3.4-3.5"/></svg>',
    warn: '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M10 3.5 16.8 15.5H3.2L10 3.5Z"/><path d="M10 8.2v3.3M10 13.8h.01"/></svg>',
    sell: '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 5.5 15.5 14.5M15.5 8.5v6h-6"/></svg>',
    wait: '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="10" cy="10" r="6.5"/><path d="M10 6.8v3.6l2.4 1.5"/></svg>',
  };

  function syncVerdictGlassOrb(entry, sig) {
    const vp = $('verdictPanel');
    if (!vp) return;
    const top = vp.querySelector('.verdictTop');
    if (!top) return;
    let orb = $('verdictGlassOrb');
    if (!orb) {
      const stack = el('div', 'verdictTextStack');
      while (top.firstChild) stack.append(top.firstChild);
      orb = el('span', 'verdictGlassOrb');
      orb.id = 'verdictGlassOrb';
      orb.setAttribute('aria-hidden', 'true');
      top.append(orb, stack);
    }
    const tone = String(vp.dataset.tone || '').toLowerCase();
    const verdict = String(vp.dataset.verdict || '').toLowerCase();
    const code = String(entry?.setupDecision?.code || entry?.code || '').toLowerCase();
    let vstate = 'wait';
    if (tone === 'buy' || tone === 'entry' || verdict === 'buy' || code === 'candidate') vstate = 'buy';
    else if (tone === 'sell' || tone === 'exit' || verdict === 'sell' || code === 'avoid') vstate = 'sell';
    else if (tone === 'warn' || tone === 'caution' || verdict === 'caution' || code === 'chase') vstate = 'warn';
    else if (tone === 'hold' || verdict === 'hold') vstate = 'hold';
    else if (sig?.tone === 'entry') vstate = 'buy';
    else if (sig?.tone === 'exit') vstate = 'sell';
    else if (sig?.tone === 'chase') vstate = 'warn';
    orb.dataset.vstate = vstate;
    orb.innerHTML = VERDICT_ORB_SVGS[vstate] || VERDICT_ORB_SVGS.wait;
  }

  function updateChartVisuals(obs, entry, struct, info) {
    const hosts = ensureChartOverlayHosts();
    if (!hosts) return;
    const {hud, pop} = hosts;
    const frame = obs?.f;
    const sig = detectBarSignal(obs, entry);
    const key = `${S?.symbol || ''}|${S?.tf || ''}|${info.bar?.time ?? ''}|${sig.headline}`;
    const ctx = {obs, entry, struct, sig, key, ...info};
    lastPopContext = ctx;

    // 0) 종합판단 카드 Apple Liquid Glass 엠블럼 & 상태 컬러 동기화
    syncVerdictGlassOrb(entry, sig);

    // 1) 좌상단 인라인 OHLCV + SMA HUD 갱신
    ohlcDefaultFrame = frame;
    ohlcDefaultIdx = info.idx;
    renderOhlcHud(frame, info.idx);

    // 2) 차트 존 + 추세 채널/삼각선 + 휩쏘·거짓돌파·풀백 SVG 상태 업데이트 (캐시된 결과 우선 재사용)
    const trend = info.trend !== undefined ? info.trend : computeTrendGeometry(frame?.candles, info.idx);
    const priceActions = Array.isArray(info.paSignals) ? info.paSignals : detectPriceActionSignals(frame, info.idx);
    const recentPa = priceActions.length && info.idx - priceActions[priceActions.length - 1].i <= 2
      ? priceActions[priceActions.length - 1] : null;
    if (recentPa && !sig.hasSignal) {
      sig.hasSignal = true;
      sig.tone = recentPa.tone === 'fail' ? 'exit' : recentPa.tone === 'warn' ? 'chase' : 'entry';
      sig.headline = recentPa.label;
    }
    ctx.recentPa = recentPa;

    zoneState = {
      close: info.close,
      refPrice: info.refPrice,
      chaseLimit: info.chaseLimit,
      zoneBandLabel: info.zoneBandLabel,
      res: struct.nearRes[0] || null,
      sup: struct.nearSup[0] || null,
      trend,
      priceActions,
      classifiedGaps: info.classifiedGaps || [],
      polarity: info.polarity || null,
    };
    if (!zoneRaf) zoneRaf = requestAnimationFrame(drawZoneOverlay);

    // 2) 차트 상단 직관적 패턴·지지·저항·신호 HUD 칩 생성
    hud.replaceChildren();
    const mkChip = (iconKind, text, cls, onClick) => {
      const btn = el('button', `hudChip ${cls}`);
      btn.type = 'button';
      btn.append(makeSvgIcon(iconKind), el('span', null, text));
      btn.onclick = onClick;
      return btn;
    };

    const togglePop = () => {
      if (!pop.hidden) { pop.hidden = true; dismissedPopKey = key; }
      else { dismissedPopKey = null; openSignalPopover(ctx, true); }
    };

    // 신호 근거 토글 칩 (항상 접근 가능, 시그널 있으면 강조 — 레이어 ON/OFF는 우측 사이드 '차트 표시' 패널로 통합)
    const sigChipCls = `chip-signal${sig.hasSignal ? ' sig-' + sig.tone : ''}`;
    hud.append(mkChip('signal', sig.hasSignal ? `신호 · ${sig.headline}` : '신호 근거', sigChipCls, togglePop));

    // 탐지된 서버 패턴(플래그·삼각수렴·구조) 개별 ON/OFF 토글 버튼 (감지된 경우에만 노출)
    const overlayToggle = $('flagOverlayToggle');
    const areaSelect = $('patternAreaFamily');
    const overlayOn = overlayToggle?.getAttribute('aria-pressed') === 'true';
    const activeFamily = areaSelect?.value || 'auto';

    const togglePatternFamily = (family) => {
      if (!window.FlagPanel) { togglePop(); return; }
      const currentlyActive = overlayToggle?.getAttribute('aria-pressed') === 'true' && (areaSelect?.value === family);
      if (currentlyActive) {
        overlayToggle?.click();
      } else {
        window.FlagPanel.showArea(family);
      }
      updateChartVisuals(obs, entry, struct, info);
    };

    const flagSel = window.FlagPanel?.selected?.() || null;
    const triSel = window.TrianglePanel?.selected?.() || null;
    const structSel = window.StructurePanel?.selected?.() || null;
    const p = frame?.patterns || {};
    const hasFlag = !!(flagSel || p.flag?.active?.length);
    const hasTri = !!(triSel || p.triangle?.active?.length);
    const hasStruct = !!(structSel || p.structure?.active?.length);

    if (hasFlag) {
      const on = overlayOn && (activeFamily === 'flag' || (activeFamily === 'auto' && flagSel));
      const b = mkChip('flag', `플래그 ${on ? 'ON' : 'OFF'}`, on ? 'chip-flag' : '', () => togglePatternFamily('flag'));
      b.title = '클릭하면 차트 위 플래그 패턴 영역을 켜거나 끕니다.';
      hud.append(b);
    }
    if (hasTri) {
      const on = overlayOn && (activeFamily === 'triangle' || (activeFamily === 'auto' && !flagSel && triSel));
      const b = mkChip('triangle', `삼각수렴 ${on ? 'ON' : 'OFF'}`, on ? 'chip-tri' : '', () => togglePatternFamily('triangle'));
      b.title = '클릭하면 차트 위 삼각수렴 패턴 영역을 켜거나 끕니다.';
      hud.append(b);
    }
    if (hasStruct) {
      const on = overlayOn && (activeFamily === 'structure' || (activeFamily === 'auto' && !flagSel && !triSel && structSel));
      const b = mkChip('structure', `구조 패턴 ${on ? 'ON' : 'OFF'}`, on ? 'chip-struct' : '', () => togglePatternFamily('structure'));
      b.title = '클릭하면 차트 위 구조 패턴(더블탑·바텀·헤드앤숄더) 영역을 켜거나 끕니다.';
      hud.append(b);
    }

    // 오른쪽 사이드바 차트 레이어 ON/OFF 패널 동기화
    renderSidebarLayerControls(() => updateChartVisuals(obs, entry, struct, info));

    // 3) 자동 팝업 트리거:
    //    - 사용자가 차트에서 과거/특정 봉을 클릭했을 때
    //    - 또는 4시간봉(및 분봉)에서 활성 시그널이 떴을 때 (사용자가 닫지 않았다면)
    const curSelected = S?.selectedAsOf ?? null;
    const clickedNewBar = curSelected != null && curSelected !== lastSelectedAsOf;
    lastSelectedAsOf = curSelected;
    const isIntra = typeof isIntraTF === 'function' ? isIntraTF(S?.tf) : S?.tf === 'H4';

    if (clickedNewBar) {
      dismissedPopKey = null;
      openSignalPopover(ctx, true);
    } else if (isIntra && sig.hasSignal && dismissedPopKey !== key) {
      openSignalPopover(ctx, true);
    } else if (!pop.hidden) {
      // 이미 열려 있으면 최신 데이터로 갱신
      openSignalPopover(ctx, true);
    }
  }

  document.addEventListener('DOMContentLoaded', () => {
    const origEntry = window.renderEntryPanel;
    if (typeof origEntry === 'function') {
      window.renderEntryPanel = function (obs) {
        const res = origEntry.apply(this, arguments);
        try { renderLogicPanel(obs || (typeof currentObs === 'function' ? currentObs() : null)); } catch (_) {}
        return res;
      };
    }
    const origHeader = window.__refreshHeader;
    if (typeof origHeader === 'function') {
      window.__refreshHeader = function () {
        const res = origHeader.apply(this, arguments);
        try { renderProviderBadges(); checkLiveH4Touch(); } catch (_) {}
        return res;
      };
    }
    if (window.FlagPanel && typeof window.FlagPanel.update === 'function') {
      const origFlagUpdate = window.FlagPanel.update;
      let syncing = false;
      window.FlagPanel.update = function () {
        const res = origFlagUpdate.apply(this, arguments);
        if (!syncing) {
          syncing = true;
          try {
            const obs = typeof currentObs === 'function' ? currentObs() : null;
            if (obs) renderLogicPanel(obs);
          } catch (_) {}
          syncing = false;
        }
        return res;
      };
    }
    try {
      const obs = typeof currentObs === 'function' ? currentObs() : null;
      renderLogicPanel(obs);
    } catch (_) {}
  });
})();
