/* 경량 인터랙션 키트: cmdk 커맨드 팔레트(Ctrl+K), sonner 토스트, vaul 드로어 백드롭,
 * 가격 변동 플래시, TradingView 블랙-징크(#09090b) 캔버스 배경 동기화. */
(function () {
  'use strict';

  const $ = id => document.getElementById(id);
  const el = (tag, cls, text) => {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined) n.textContent = text;
    return n;
  };

  /* ── 1. Sonner 스타일 우하단 스택 토스트 ── */
  let toastHost = null;
  function showToast(title, desc = '', tone = 'info', ttl = 3200) {
    if (!toastHost) {
      toastHost = el('div', 'sonnerStack');
      toastHost.setAttribute('aria-live', 'polite');
      document.body.append(toastHost);
    }
    while (toastHost.children.length >= 3) toastHost.firstChild.remove();
    const item = el('div', `sonnerToast tone-${tone}`);
    item.append(el('div', 'sonnerTitle', title));
    if (desc) item.append(el('div', 'sonnerDesc', desc));
    const dismiss = () => { if (item.isConnected) item.remove(); };
    item.onclick = dismiss;
    toastHost.append(item);
    setTimeout(dismiss, ttl);
  }
  window.AppToast = Object.freeze({show: showToast});

  /* ── 2. Vaul 스타일 드로어 백드롭 (바깥 클릭 닫기) ── */
  function wireDrawerBackdrop() {
    const workspace = document.querySelector('.workspace');
    if (!workspace) return;
    const backdrop = el('div', 'drawerBackdrop');
    backdrop.setAttribute('aria-hidden', 'true');
    backdrop.onclick = () => {
      for (const d of document.querySelectorAll('dialog.workspaceDialog[open]')) d.close();
    };
    document.body.append(backdrop);
    const sync = () => {
      const open = workspace.dataset.inspector === 'open';
      backdrop.classList.toggle('is-open', open);
    };
    new MutationObserver(sync).observe(workspace, {attributes: true, attributeFilter: ['data-inspector']});
    sync();
  }

  /* ── 3. Magic UI 스타일 상단 가격 변동 플래시 ── */
  function wirePriceFlash() {
    let lastText = '', lastVal = NaN, flashTimer = 0;
    const priceEl = $('symbolPrice');
    if (!priceEl) return;
    const parseNum = txt => Number(String(txt || '').replace(/[^0-9.-]/g, ''));
    const check = () => {
      const txt = priceEl.textContent || '';
      if (txt === lastText) return;
      const val = parseNum(txt);
      if (Number.isFinite(val) && Number.isFinite(lastVal) && val !== lastVal && lastText) {
        priceEl.classList.remove('price-flash-up', 'price-flash-down');
        void priceEl.offsetWidth;
        priceEl.classList.add(val > lastVal ? 'price-flash-up' : 'price-flash-down');
        clearTimeout(flashTimer);
        flashTimer = setTimeout(() => priceEl.classList.remove('price-flash-up', 'price-flash-down'), 520);
      }
      lastText = txt;
      lastVal = val;
    };
    new MutationObserver(check).observe(priceEl, {childList: true, characterData: true, subtree: true});
  }

  /* ── 4. TradingView 차트·보조 차트 배경을 완전한 블랙-징크(#09090b)로 통일 ── */
  function applyZincChartTheme() {
    const opts = {
      layout: {background: {color: '#09090b'}, textColor: '#a1a1aa'},
      grid: {vertLines: {color: 'rgba(255, 255, 255, 0.045)'}, horzLines: {color: 'rgba(255, 255, 255, 0.045)'}},
      rightPriceScale: {borderColor: 'rgba(255, 255, 255, 0.09)'},
      timeScale: {borderColor: 'rgba(255, 255, 255, 0.09)'},
    };
    try { if (typeof chart !== 'undefined' && chart?.applyOptions) chart.applyOptions(opts); } catch (_) {}
    try { window.IndicatorPanel?.chart()?.applyOptions?.(opts); } catch (_) {}
  }

  /* ── 5. cmdk 스타일 빠른 커맨드 팔레트 (Ctrl+K) ── */
  function wireCmdk() {
    const overlay = el('div', 'cmdkOverlay');
    overlay.id = 'cmdkOverlay';
    overlay.hidden = true;
    overlay.setAttribute('role', 'dialog');
    overlay.setAttribute('aria-modal', 'true');
    overlay.setAttribute('aria-label', '빠른 실행 및 종목 검색');

    const dlg = el('div', 'cmdkDialog');
    const wrap = el('div', 'cmdkInputWrap');
    const input = el('input', 'cmdkInput');
    input.type = 'search';
    input.placeholder = '종목 코드(예: NVDA, 005930) 또는 명령 검색…';
    wrap.append(input);
    const list = el('div', 'cmdkList');
    const footer = el('div', 'cmdkFooter');
    footer.append(el('span', null, '↑↓ 이동 · Enter 실행'), el('span', null, 'Esc 닫기'));
    dlg.append(wrap, list, footer);
    overlay.append(dlg);
    document.body.append(overlay);

    let items = [], activeIdx = 0;

    function buildCommands(q) {
      const query = q.trim().toLowerCase();
      const out = [];
      const add = (group, label, hint, run) => {
        if (!query || label.toLowerCase().includes(query) || hint.toLowerCase().includes(query)) {
          out.push({group, label, hint, run});
        }
      };

      // 직접 종목 코드 입력 시 최상단에 즉시 조회 액션 제공
      const rawCode = q.trim().toUpperCase();
      if (/^(?:\^?[A-Z][A-Z0-9.-]{0,9}|\d{6}(?:\.K[QS])?)$/.test(rawCode)) {
        out.push({
          group: '종목 바로 조회',
          label: `${rawCode} 차트 열기`,
          hint: 'Enter',
          run: () => {
            const inp = $('symSearch');
            if (inp) { inp.value = rawCode; $('btnLookup')?.click(); }
            showToast(`${rawCode} 조회 중`, '차트와 진입 로직을 불러옵니다.');
          },
        });
      }

      // 빠른 기능 이동
      add('빠른 이동', '오늘의 미국 자동 추천 열기', '무료 Yahoo 스크리너', () => {
        $('openScreener')?.click();
        const sc = $('scScope');
        if (sc) { sc.value = 'discover'; sc.dispatchEvent(new Event('change')); }
      });
      add('빠른 이동', '미국 섹터·업종 탐색', '11개 섹터 ETF', () => $('openSector')?.click());
      add('빠른 이동', '표시 설정 열기', '지표·전략 세부 설정', () => $('openSettings')?.click());
      add('빠른 이동', '상세 보기 열기', '판단 근거·패턴·가격 구간', () => $('openAnalysis')?.click());
      add('빠른 이동', '시세 새로고침', '최신 자료 요청', () => { $('btnRefresh')?.click(); showToast('시세 새로고침', '최신 자료를 확인합니다.'); });

      // 전략 & 주기
      add('전략 · 주기', '추세추종 전략으로 전환', 'F/A/B 돌파', () => {
        document.querySelector('[data-entry-family="legacy"]')?.click();
        showToast('전략 전환', '추세추종 전략을 적용했습니다.', 'ok');
      });
      add('전략 · 주기', '저점 매수 전략으로 전환', 'R/H 반등·돌파', () => {
        document.querySelector('[data-entry-family="low"]')?.click();
        showToast('전략 전환', '저점 매수 전략을 적용했습니다.', 'ok');
      });
      for (const [tf, name] of [['H4', '4시간봉'], ['D', '일봉'], ['W', '주봉'], ['M', '월봉']]) {
        add('전략 · 주기', `${name}으로 전환`, tf, () => {
          document.querySelector(`.mainTfBar button[data-tf="${tf}"], .topbar button[data-tf="${tf}"]`)?.click();
        });
      }

      // 관심종목 빠른 이동
      const groups = window.Watchlist?.state?.groups || [];
      const seen = new Set();
      for (const g of groups) {
        for (const s of (g.symbols || [])) {
          if (!s?.symbol || seen.has(s.symbol)) continue;
          seen.add(s.symbol);
          add('관심종목', `${s.name || s.symbol} (${s.symbol})`, g.name || '관심종목', () => {
            const inp = $('symSearch');
            if (inp) { inp.value = s.symbol; $('btnLookup')?.click(); }
          });
        }
      }
      return out.slice(0, 14);
    }

    function renderList() {
      items = buildCommands(input.value);
      activeIdx = Math.min(activeIdx, Math.max(0, items.length - 1));
      list.replaceChildren();
      let lastGroup = '';
      items.forEach((it, idx) => {
        if (it.group !== lastGroup) {
          lastGroup = it.group;
          list.append(el('div', 'cmdkGroupTitle', lastGroup));
        }
        const btn = el('button', 'cmdkItem');
        btn.type = 'button';
        btn.setAttribute('aria-selected', String(idx === activeIdx));
        btn.append(el('span', null, it.label), el('span', 'cmdkItemHint', it.hint));
        btn.onmouseenter = () => { activeIdx = idx; updateSelection(); };
        btn.onclick = () => { close(); it.run(); };
        list.append(btn);
      });
      if (!items.length) list.append(el('div', 'cmdkGroupTitle', '일치하는 명령이나 종목이 없습니다.'));
    }

    function updateSelection() {
      const nodes = list.querySelectorAll('.cmdkItem');
      nodes.forEach((n, i) => n.setAttribute('aria-selected', String(i === activeIdx)));
      nodes[activeIdx]?.scrollIntoView({block: 'nearest'});
    }

    function open() {
      overlay.hidden = false;
      input.value = '';
      activeIdx = 0;
      renderList();
      requestAnimationFrame(() => input.focus());
    }
    function close() { overlay.hidden = true; }

    overlay.onclick = e => { if (e.target === overlay) close(); };
    input.oninput = () => { activeIdx = 0; renderList(); };
    input.onkeydown = e => {
      if (e.key === 'Escape') { e.preventDefault(); close(); }
      else if (e.key === 'ArrowDown') { e.preventDefault(); if (items.length) { activeIdx = (activeIdx + 1) % items.length; updateSelection(); } }
      else if (e.key === 'ArrowUp') { e.preventDefault(); if (items.length) { activeIdx = (activeIdx - 1 + items.length) % items.length; updateSelection(); } }
      else if (e.key === 'Enter' && items[activeIdx]) { e.preventDefault(); const fn = items[activeIdx].run; close(); fn(); }
    };

    document.addEventListener('keydown', e => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (overlay.hidden) open(); else close();
      }
    });

    // 상단 툴바에 컴팩트한 Ctrl+K 버튼 추가
    const actions = document.querySelector('.workspaceActions');
    if (actions && !$('openCmdk')) {
      const trig = el('button', 'cmdkTrigger');
      trig.type = 'button';
      trig.id = 'openCmdk';
      trig.title = '빠른 검색 및 명령 팔레트 (Ctrl+K)';
      trig.append(el('span', null, '빠른 실행'), el('kbd', null, 'Ctrl+K'));
      trig.onclick = open;
      actions.prepend(trig);
    }
  }

  document.addEventListener('DOMContentLoaded', () => {
    wireDrawerBackdrop();
    wirePriceFlash();
    wireCmdk();
    applyZincChartTheme();
    setTimeout(applyZincChartTheme, 250);
  });
})();
