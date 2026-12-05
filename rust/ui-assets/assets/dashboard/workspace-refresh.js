/* 화면 배치만 정리한다. 기존 제어 요소·저장 키·판단 입력은 그대로 사용한다. */
(function () {
  'use strict';
  document.addEventListener('DOMContentLoaded', () => {
    const $ = id => document.getElementById(id);
    const make = (tag, attrs = {}, text) => {
      const el = document.createElement(tag);
      for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
      if (text) el.textContent = text;
      return el;
    };
    // 설정·상세는 팝업 대신 관심목록 오른쪽 도킹 패널로 연다. 좁은 화면은 기존 모달을 유지한다.
    const workspace = document.querySelector('.workspace');
    const dock = make('aside', {id:'inspectorDock', class:'workspaceInspector', 'aria-label':'설정·상세 패널', hidden:''});
    workspace.append(dock);
    const dockFits = () => window.matchMedia('(min-width: 1181px)').matches;
    function syncDock(open, id) {
      if (open) {
        dock.hidden = false;
        workspace.dataset.inspector = 'open';
        dock.dataset.panel = id === 'settingsDialog' ? 'settings' : 'analysis';
      } else if (!document.querySelector('dialog.workspaceDialog[open]')) {
        dock.hidden = true;
        delete workspace.dataset.inspector;
        delete dock.dataset.panel;
      }
    }
    function dialog(id, title) {
      const el = make('dialog', {id, class:'workspaceDialog', 'aria-labelledby':id+'Title'});
      const head = make('header', {class:'dialogHead'});
      const h = make('h2', {id:id+'Title'}, title);
      const close = make('button', {type:'button', 'aria-label':title+' 닫기'}, '닫기');
      const body = make('div', {class:'dialogBody'});
      head.append(h, close); el.append(head, body); document.body.append(el);
      let opener;
      const docked = () => el.classList.contains('dockPanel') && el.open;
      const open = trigger => {
        if (el.open) return;
        window.ContextHelp?.close();
        for (const other of document.querySelectorAll('dialog.workspaceDialog[open]')) other.close();
        opener = trigger || document.activeElement;
        if (dockFits()) {
          el.classList.add('dockPanel');
          dock.append(el);
          syncDock(true, id);
          el.show();
          (el.querySelector('.dialogHead button') || el).focus({preventScroll:true});
        } else {
          el.classList.remove('dockPanel');
          document.body.append(el);
          el.classList.add('modalPanel');
          el.showModal();
        }
      };
      close.addEventListener('click', () => el.close());
      el.addEventListener('cancel', event => {
        if (el.querySelector('.helpContent.isOpen')) { event.preventDefault(); window.ContextHelp?.close(true); }
      });
      // 비모달 도킹에서는 브라우저가 Esc로 닫아 주지 않으므로 직접 처리한다.
      el.addEventListener('keydown', event => {
        if (event.key !== 'Escape' || !docked()) return;
        event.preventDefault(); event.stopPropagation(); el.close();
      });
      el.addEventListener('close', () => {
        window.ContextHelp?.close();
        el.classList.remove('modalPanel', 'dockPanel');
        syncDock(false);
        if (opener?.isConnected) opener.focus({preventScroll:true});
      });
      return {el, body, open};
    }
    const settings = dialog('settingsDialog', '표시 설정');
    const analysis = dialog('analysisDialog', '상세 분석');
    window.addEventListener('resize', () => {
      const panel = document.querySelector('dialog.workspaceDialog[open]');
      if (!panel) return;
      const target = panel.id === 'settingsDialog' ? settings : analysis;
      const trigger = panel.id === 'settingsDialog' ? $('openSettings') : $('openAnalysis');
      const isDock = panel.classList.contains('dockPanel');
      if (isDock === dockFits()) return;
      panel.close();
      requestAnimationFrame(() => target.open(trigger));
    });
    const actions = make('div', {class:'workspaceActions'});
    function action(id, label, target) {
      const b = make('button', {id, type:'button', 'aria-haspopup':'dialog', 'aria-controls':target.el.id}, label);
      b.addEventListener('click', () => target.open(b)); actions.append(b); return b;
    }
    action('openSettings', '표시 설정', settings);
    action('openAnalysis', '상세 보기', analysis);
    document.querySelector('.toolbarActions').append(actions);

    // 차트 주기는 차트 위로 모으고, 장황한 연결 정보는 상세 분석으로 옮긴다.
    const mainTf = document.querySelector('.topbar > .seg');
    mainTf.classList.add('mainTfBar');
    document.querySelector('.chartToolbar').prepend(mainTf);
    const intraday = document.querySelector('.intradayTfBar');
    document.querySelector('.chartToolbar').after(intraday);
    const health = make('p', {id:'dataHealth', class:'dataHealth', role:'status'});
    document.querySelector('.titleline').append(health);
    // 조회 상태를 별도 배너로 복제하지 않는다. paintNet이 종목 옆 점과
    // 기존 상태 설명을 갱신하므로 최초 조회·갱신·실패 모두 화면 높이를 바꾸지 않는다.
    // 비동기 패턴 계산이 시작되기 전부터 상태 행을 확보한다.
    const patternStatus = make('p', {id:'patternComputeStatus', class:'hint', role:'status', 'aria-live':'polite', 'aria-atomic':'true', hidden:''});
    const statusArea = make('div', {class:'workspaceStatus', 'aria-label':'조회·관찰 상태'});
    $('realtimeLine').before(statusArea);
    // 가격 관찰은 연결 상태와 다른 줄에 둔다. 지원하지 않는 문맥에서는 CSS 가 자리만 유지하고 숨긴다.
    const observationLine = make('p', {id:'priceObservationLine', class:'hint', role:'status', 'aria-live':'off', hidden:''});
    statusArea.append($('realtimeLine'), observationLine, $('pastBanner'), patternStatus);
    const change = make('span', {id:'priceChange', class:'priceChange'});
    const symbolHeading = make('div', {class:'symbolHeading'});
    symbolHeading.append(make('span', {id:'signalDot', class:'signalDot', role:'img', title:'연결 상태'}), $('symTitle'), make('span', {id:'symbolCode', class:'symbolCode'}));
    const quoteHeading = make('div', {class:'quoteHeading'});
    quoteHeading.append(make('span', {id:'symbolPrice', class:'symbolPrice', 'aria-label':'마지막 자료 가격'}), change);
    document.querySelector('.titleline').prepend(symbolHeading, quoteHeading);

    settings.body.append($('settingsPanel'), $('monitorPanel'));
    // 반투명 효과는 표시 설정에서 끌 수 있다. 끄면 기존 불투명 표면으로 돌아간다.
    const glassRow = make('label', {class:'glassPref'});
    const glassToggle = make('input', {id:'glassToggle', type:'checkbox'});
    glassRow.append(glassToggle, document.createTextNode('반투명 효과'));
    settings.body.append(glassRow);
    const readGlassPref = () => { try { return localStorage.getItem('cf_glass'); } catch (_) { return null; } };
    const applyGlass = on => {
      if (on) delete document.documentElement.dataset.glass;
      else document.documentElement.dataset.glass = 'off';
    };
    const osReduced = !!(window.matchMedia && window.matchMedia('(prefers-reduced-transparency: reduce)').matches);
    const savedGlass = readGlassPref();
    glassToggle.checked = savedGlass === 'off' ? false : savedGlass === 'on' ? true : !osReduced;
    applyGlass(glassToggle.checked);
    glassToggle.addEventListener('change', () => {
      applyGlass(glassToggle.checked);
      try { localStorage.setItem('cf_glass', glassToggle.checked ? 'on' : 'off'); } catch (_) {}
    });
    const pricePanel = $('priceIndicatorPanel');
    // 도움말과 제어를 같은 창에 둬 팝업이 닫힌 조상에 가려지지 않게 한다.
    settings.body.prepend(pricePanel);
    const readoutSection = make('section', {class:'statusbox', 'aria-label':'선택 봉과 지표 수치'});
    readoutSection.append(make('h2', {}, '봉·지표 수치'), $('selline'), $('priceIndicatorReadout'));
    const details = document.querySelector('.workspaceDetails');
    const groups = [$('groupEntry'), $('groupPatterns'), $('groupEvidence')];
    if ($('groupResearch')) groups.splice(1, 0, $('groupResearch'));
    // 기존 패턴/근거 그룹이 서로 안에 들어가 있던 중첩을 해소한다.
    const patternBody = $('groupPatterns').querySelector('.dgBody');
    const evidenceBody = $('groupEvidence').querySelector('.dgBody');
    for (const id of ['flagPanel','trianglePanel','structurePanel','structureEvidencePanel','patternPanel']) patternBody.append($(id));
    for (const id of ['chartTerms','volumeProfilePanel','priceZonesPanel','cardsHead','cards','evDetail','srcWrap']) evidenceBody.append($(id));
    $('groupEvidence').remove();
    const snapshotDialog = $('patternDialog');
    document.body.append(snapshotDialog); // 사건 팝업은 독립 최상위 창으로 유지
    for (const id of ['basisLine','netState','verdictMeta']) {
      const row = make('div', {class:'sourceStatusRow'}); row.append($(id)); evidenceBody.append(row);
    }
    evidenceBody.prepend($('obsOverlay'));
    // 가격 관찰 기준은 기존 전략 판단과 분리해 상세 창에서만 펼친다(기본 화면 높이를 바꾸지 않는다).
    const observationSection = make('section', {id:'basisObservation', class:'statusbox', 'aria-label':'가격 관찰 기준'});
    observationSection.append(
      make('h2', {}, '가격 관찰 기준'),
      make('p', {class:'basisObservationNote'}, '가격은 토스 체결, 기준·지표·기존 판단은 Yahoo 일봉이에요. 이 관찰은 기존 전략 판단과 별개이며 매수·매도 판단을 대신하지 않아요.'),
      make('div', {id:'basisObservationBody'}));
    evidenceBody.append(observationSection);
    // 관찰 오버레이는 기존 렌더러 참조를 위해 원래 노드를 보존한다.
    analysis.body.append(...groups, readoutSection, details);
    // 상세 아래의 앱 정보 외 빈 컨테이너는 화면 레이아웃에 관여하지 않는다.
    $('btnGrounds').addEventListener('click', () => {
      analysis.open(document.activeElement); $('groupEvidence').open = true;
      $('btnGrounds').scrollIntoView({block:'center'});
    });
    // 차트 키보드 Enter는 기존 근거 버튼을 통해 같은 상세 창으로 연결된다.
    const quick = make('button', {type:'button', class:'verdictDetails', 'aria-haspopup':'dialog', 'aria-controls':'analysisDialog'}, '판단 근거 ›');
    quick.addEventListener('click', () => { analysis.open(quick); $('groupEntry').open = true; dock.scrollTop = 0; });
    $('verdictPanel').append(quick);
    // 전략군은 자주 바꾸는 판단 입력이므로 상세 설정 밖에서 바로 선택한다.
    // 기존 select의 change 경로를 사용해 판단·근거·표식 갱신을 한 번에 유지한다.
    const familySelect = $('entryFamily');
    const familySwitch = make('div', {id:'strategyFamilySwitch', class:'strategyFamilySwitch', role:'group', 'aria-label':'판단 전략 선택'});
    const familyButtons = [];
    for (const [value, label] of [['legacy','추세추종'], ['low','저점 매수']]) {
      const button = make('button', {type:'button', 'data-entry-family':value, 'aria-pressed':'false', 'aria-controls':'verdictPanel entryPanel chart'}, label);
      button.addEventListener('click', () => {
        if (familySelect.value === value) return;
        familySelect.value = value;
        familySelect.dispatchEvent(new Event('change', {bubbles:true}));
      });
      familyButtons.push(button); familySwitch.append(button);
    }
    $('verdictPanel').before(familySwitch);
    familySelect.closest('label').hidden = true;
    function syncFamilySwitch() {
      const low = S.entryFamily === 'low';
      for (const button of familyButtons) button.setAttribute('aria-pressed', String(button.dataset.entryFamily === (low ? 'low' : 'legacy')));
      familySelect.value = low ? 'low' : 'legacy';
      $('verdictPanel').dataset.family = low ? 'low' : 'legacy';
      $('verdictTag').textContent = (low ? '저점 매수' : '추세추종') + ' · 차트 신호';
    }
    const renderEntry = window.renderEntryPanel;
    window.renderEntryPanel = function () {
      const result = renderEntry.apply(this, arguments); syncFamilySwitch(); return result;
    };
    syncFamilySwitch();
    $('verdictTag').title = '실제 보유와 무관한 차트 신호이며 주문을 실행하지 않습니다.';
    document.querySelector('#groupEntry > summary').textContent = '진입 판단';
    document.querySelector('#groupPatterns > summary').textContent = '패턴·구조';
    document.querySelector('#groupEvidence > summary').textContent = '가격 구간·판단 근거·자료';
    const watchTitle = make('div', {class:'watchTitle'});
    watchTitle.append(make('h2', {}, '관심종목'));
    const watchManage = make('details', {class:'watchManage'});
    watchManage.append(make('summary', {}, '관리'), document.querySelector('#watchlistPanel .wl-actions'));
    watchManage.querySelector('.wl-actions').append($('wlInfo'));
    watchTitle.append(watchManage); $('watchlistPanel').prepend(watchTitle);
    // 자주 쓰는 종목 추가는 관리 메뉴를 거치지 않고 현재 카테고리 아래에서 연다.
    const addSymbol = $('wlAddSymbol');
    addSymbol.textContent = '+ 종목 추가';
    addSymbol.setAttribute('aria-haspopup', 'dialog');
    addSymbol.setAttribute('aria-controls', 'wlSymbolDlg');
    $('wlGroupStrip').after(addSymbol);
    const manageSummary = watchManage.querySelector('summary');
    manageSummary.setAttribute('aria-label', '관심종목 관리');
    manageSummary.setAttribute('aria-expanded', 'false');
    watchManage.addEventListener('toggle', () => manageSummary.setAttribute('aria-expanded', String(watchManage.open)));
    document.addEventListener('click', event => { if (watchManage.open && !watchManage.contains(event.target)) watchManage.open = false; });
    watchManage.addEventListener('keydown', event => {
      if (event.key === 'Escape' && watchManage.open) { event.preventDefault(); event.stopPropagation(); watchManage.open = false; manageSummary.focus(); }
    });
    for (const button of watchManage.querySelectorAll('button')) button.addEventListener('click', () => { watchManage.open = false; });
    for (const id of ['wlGroupDlg','wlManageDlg']) $(id).addEventListener('close', () => { if (!$(id).open) manageSummary.focus({preventScroll:true}); });
    // 기본 화면의 용어 설명·중복 범례는 상세 창에서만 확인한다.
    for (const id of ['chartLegend','lowMarkerLegend']) evidenceBody.append($(id));
    const periodHelp = $('patternPeriodHelp');
    const periodRow = periodHelp.previousElementSibling;
    evidenceBody.append(periodRow, periodHelp, $('chartSignalHelp'));
    const signalHelp = $('chartHead').querySelector('.helpTrigger');
    const helpRow = make('div', {class:'helpRow'}, '차트 신호');
    helpRow.append(signalHelp); evidenceBody.append(helpRow);
    $('chartHead').textContent = '차트';

    const quoteContext = {};
    function updateHeader() {
      const symbol = curSym(), f = frameOf(symbol), m = LIVE_META[metaKey(S.symbol, S.tf)];
      $('symTitle').textContent = symbol?.name || symbol?.symbol || '종목 없음';
      $('symTitle').title = $('symTitle').textContent;
      $('symbolCode').textContent = symbol?.symbol || '';
      quoteContext.symbol=S.symbol; quoteContext.tf=S.tf; quoteContext.selectedAsOf=S.selectedAsOf;
      quoteContext.daily=symbol; quoteContext.selectedFrame=f; quoteContext.quote=window.__tossQuote?.();
      quoteContext.generation=window.__tossGeneration?.();
      quoteContext.autoRefresh=S.autoRef; quoteContext.hidden=document.hidden;
      quoteContext.serverMode=serverMode; quoteContext.lastError=S.lastErr;
      const model=window.QuoteDisplay.resolve(quoteContext,Date.now());
      // 실시간 구독 연결 중 마지막 체결이 있으면 15초 경과만으로 과거 확정 일봉 종가로 교차 깜빡이지 않고 마지막 실시간 가격을 유지한다.
      const q = quoteContext.quote;
      const keepRealtime = model.kind !== 'live-trade' && !S.selectedAsOf && !S.screenerReview &&
        q && q.symbol === S.symbol && q.connection === 'subscribed' && q.enabled === true &&
        Number.isFinite(q.price) && q.price > 0 && Number.isFinite(Date.parse(q.timestamp));
      const shownPrice = keepRealtime ? q.price : model.price;
      let shownPct = model.changePct;
      let shownCompTime = model.comparisonTime;
      if (keepRealtime) {
        const confirmedIdx = (symbol?.candles || []).findIndex(b => b.time === symbol?.lastConfirmedTime);
        const confirmedClose = confirmedIdx >= 0 ? symbol.candles[confirmedIdx]?.close : null;
        if (Number.isFinite(confirmedClose) && confirmedClose > 0) {
          shownPct = (q.price / confirmedClose - 1) * 100;
          shownCompTime = symbol.lastConfirmedTime;
        } else {
          shownPct = null;
          shownCompTime = null;
        }
      }
      $('symbolPrice').textContent = shownPrice ? fmtP(shownPrice) : '—';
      $('symbolPrice').title = keepRealtime ? ('토스 마지막 체결 유지 · ' + q.timestamp) : model.title;
      // 가격 줄에서 원천과 시각을 함께 읽을 수 있게 한다. 시각은 실제 체결 시각만 쓴다.
      const activeStamp = (model.kind === 'live-trade' ? model.basisTime : keepRealtime ? q.timestamp : null);
      const priceStamp = activeStamp ? (() => {
        try { return fmtClock(activeStamp); } catch (_) { return ''; }
      })() : '';
      const healthLabel = keepRealtime ? '마지막 체결 · 토스' : model.health;
      const parts = [tfWord(), f?.candles?.length ? fmtT(latestTime(f)) : '자료 없음',
        priceStamp ? `${healthLabel} · ${priceStamp}` : healthLabel];
      if (shownPrice === null && model.reason) parts.push(model.reason.replace('toss-source · ',''));
      if (S.lastErr) parts.push(S.lastErr.kind === 'stale' ? '이전 자료 · 갱신 필요' : S.lastErr.kind === 'queue-busy' ? '자료 수집 중' : S.lastErr.kind === 'rate-limited' ? '호출 한도 대기' : '조회 오류 · 이전 자료');
      else if (!serverMode) parts.push('저장 자료');
      else if (m?.cacheHit) parts.push('저장 자료 재사용');
      if (f?.confirmed === false) parts.push('진행봉 포함');
      if (S.tf === 'M' && (f?.candles?.length || 0) < 60) parts.push('월봉 60개 미만 · 전략 자료 부족');
      if (f?.dataWarnings?.length) parts.push('원천 자료 주의 · 상세 확인');
      if (INTRA_TRIAL.has(S.tf)) parts.push('분봉 패턴 시험');
      health.textContent = parts.join(' · ');
      health.title = health.textContent;
      health.dataset.warning = 'false';
      const percent=shownPct;
      change.textContent = percent != null ? `${percent > 0 ? '+' : ''}${percent.toFixed(2)}%` : '';
      change.dataset.tone = percent > 0 ? 'up' : percent < 0 ? 'down' : 'neutral';
      const comparison = (model.kind === 'live-trade' || keepRealtime) ? '직전 확정 일봉 종가 대비' :
        model.kind === 'confirmed-daily' ? '전전 거래일 종가 대비' : model.kind === 'historical' ? '선택 봉 직전 봉 대비' : '';
      change.title = comparison + (shownCompTime ? ' · '+shownCompTime : '');
    }
    const paint = window.paintBasis;
    window.paintBasis = function () { const result = paint.apply(this, arguments); updateHeader(); return result; };
    // 실시간 체결은 1초 동기화 주기마다 상단 가격을 다시 계산한다(봉 재조회 없이 표시만).
    window.__refreshHeader = updateHeader;
    updateHeader();
    document.fonts.ready.then(() => {
      const family = 'Pretendard, system-ui, sans-serif';
      chart.applyOptions({layout:{fontFamily:family}});
      window.IndicatorPanel?.chart()?.applyOptions({layout:{fontFamily:family}});
      renderMarkers();
    });
    window.WorkspaceUI = {settings, analysis};
  });
})();
