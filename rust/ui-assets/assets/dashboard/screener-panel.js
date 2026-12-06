/* 수동 확정 일봉 검색. 결과와 목록 위치는 이 탭의 메모리에만 유지한다. */
(() => {
  'use strict';
  const LIMIT = 20;
  const $ = id => document.getElementById(id);
  const option = (value, label) => new Option(label, value);
  const make = (tag, text, cls) => {
    const node = document.createElement(tag);
    if (text) node.textContent = text;
    if (cls) node.className = cls;
    return node;
  };
  const kindLabel = {stock:'개별 소형주',etf:'소형주 ETF',watch:'관심종목'};
  const viewLabel = {match:'조건 충족',pending:'판단 보류',miss:'조건 불충족',all:'전체'};
  const dataIssue = {
    missing:'저장된 일봉이 없어요.', stale:'저장 일봉이 최근 마감일보다 오래됐어요.',
    unconfirmed:'기대일의 확정 일봉 또는 마감 후 재조회가 확인되지 않았어요.',
    calendar:'거래일을 확인할 수 없어요. 종목 판정을 보류합니다.',
    unsupported:'이 검색은 차트의 Yahoo 일봉 설정에서만 지원해요.',
    'calendar-gap':'저장 일봉에 필요한 거래일이 빠져 있어요.',
    'cache-error':'저장 자료를 읽거나 검증하지 못했어요.',
  };
  const prepareStatuses = new Set(['missing','stale','unconfirmed','cache-error','calendar-gap']);
  const candleErrors = new Set(['candles-invalid','candles-unsorted']);
  const validCode = /^(?:\^?[A-Z][A-Z0-9]*(?:[.-][A-Z0-9]+)*|[0-9]{6}(?:\.K[QS])?)$/;
  // 서버가 확정일을 확인했어도 화면의 봉 검증에서 거절하면 재조회할 수 있다.
  const rejectedCandles = row => row.dataStatus === 'ready' && candleErrors.has(row.reasonCode);
  const canPrepare = row => row.status === 'pending' && !row.reviewFrame &&
    !!row.symbol && row.symbol.length <= 24 && validCode.test(row.symbol) &&
    (prepareStatuses.has(row.dataStatus) || rejectedCandles(row));
  const priceText = (symbol, price) => {
    if (!Number.isFinite(price)) return '—';
    const won = /\.(KS|KQ)$/.test(symbol) || ['^KS11','^KQ11'].includes(symbol);
    const digits = won ? 2 : price < 10 ? 4 : 2;
    return (won ? '' : '$') + price.toLocaleString('ko-KR',{maximumFractionDigits:digits}) + (won ? '원' : '');
  };
  const stampText = iso => Number.isFinite(Date.parse(iso)) ? fmtClock(iso) : '—';
  const settingsKey = cfg => JSON.stringify(cfg.family === 'low'
    ? ['low',[...cfg.lowSelected].sort(),cfg.maxAtr]
    : ['legacy',[...cfg.selected].sort(),cfg.mode,cfg.maxAtr]);
  const ruleText = cfg => {
    const low = cfg.family === 'low';
    const selected = low ? cfg.lowSelected.map(k => window.LowEntryModel?.names[k] || k) : cfg.selected;
    const relation = low || cfg.mode === 'any' ? '중 하나' : '모두';
    return `${low ? '저점 매수' : '추세추종'} ${selected.join('·') || '선택 없음'}${selected.length > 1 ? ' ' + relation : ''} · 추격 폭 ${cfg.maxAtr} ATR`;
  };

  let result = null, operation = null, focusSymbol = null, focusAction = null;
  let view = 'match', sortKey = 'volumeRatio', direction = 'desc';
  let notice = '', savedTop = 0, savedLeft = 0, prepareInFlight = false;
  let sector = null, ordinary = null, backToSector = null;
  let exploring = false, explorerOrdinary = null, explorerHistory = [], reviewOrigin = null;
  let returnFocus = null, closingForChart = false, ordinaryScope='watch';
  const isExplorerList = () => exploring && !sector;
  function cancelOperation() {
    const task=operation;operation=null;task?.controller.abort();if(sector)sector.loading=false;prepareInFlight=false;setBusy(false);
  }
  function scene() {
    return {fields:fieldIds.map(id=>[$(id).value,$(id).checked]),sector:sector?{...sector}:null,result,view,sortKey,direction,notice,focusSymbol,focusAction,savedTop,savedLeft,exploring,ordinaryScope,explorerOrdinary:exploring?explorerOrdinary:null,explorerHistory:explorerHistory.slice(),explorer:window.SectorExplorer.capture()};
  }
  function restoreScene(saved) {
    cancelOperation();
    ({sector,result,view,sortKey,direction,notice,focusSymbol,focusAction,savedTop,savedLeft,exploring,explorerOrdinary,ordinaryScope}=saved);
    // 다시 검색하거나 단일 일봉을 받아도 차트를 열었던 원래 장면의 요약은 바꾸지 않는다.
    if(sector)sector={...sector};
    explorerHistory=saved.explorerHistory?.slice()||[];
    window.SectorExplorer.restore(saved.explorer);
    for(let i=0;i<fieldIds.length;i++){const field=$(fieldIds[i]);field.value=saved.fields[i][0];if(field.type==='checkbox')field.checked=saved.fields[i][1];}
    updateTarget(saved.fields[2][0]);render();
  }
  const dialog = () => $('screenerDialog');
  const groupList = () => window.Watchlist?.state?.groups || [];
  function codeOf(value) {
    const code = String(value || '').trim().toUpperCase();
    return /^\d{6}$/.test(code) ? code + '.KS' : code;
  }
  let discoveredCache = {preset: '', assets: []};
  function readAssets(pageValue = $('scPage').value) {
    const groups = groupList();
    const scope = sector ? 'sector' : $('scScope').value;
    const group = scope === 'watch' ? groups.find(g => g.id === $('scGroup').value) : null;
    const preset = $('scDiscoverPreset')?.value || 'day_gainers';
    const raw = sector ? sector.payload?.assets || []
      : scope === 'discover' ? (discoveredCache.preset === preset ? discoveredCache.assets : [])
      : scope === 'us' ? ScreenerUniverse.assets
      : group?.symbols || [];
    const excluded = scope === 'us' ? new Set(groups.flatMap(g => g.symbols.map(s => codeOf(s.symbol)))) : new Set();
    const kind = $('scKind').value;
    const seen = new Set();
    const all = [];
    for (const asset of raw) {
      const symbol = codeOf(asset.symbol);
      if (!symbol || seen.has(symbol) || excluded.has(symbol) ||
          scope === 'us' && kind !== 'all' && asset.kind !== kind) continue;
      seen.add(symbol);
      all.push({symbol,name:String(asset.name || symbol),kind:asset.kind || 'watch',group:asset.group || null});
    }
    const total=sector?.nodeId ? sector.payload?.page?.total ?? window.SectorExplorer.node(sector.nodeId)?.memberCount ?? all.length : all.length;
    const pages = Math.max(1,Math.ceil(total/LIMIT));
    const page = Math.min(Math.max(0,Number(pageValue) || 0),pages-1);
    return {scope,group,sector:sector?.nodeId||sector?.symbol||null,etfSymbol:sector?.symbol||null,nodeName:sector?.nodeId?sector.name:null,
      page,pages,total,assets:sector?.nodeId?all:all.slice(page*LIMIT,(page+1)*LIMIT)};
  }
  function updateTarget(pageValue = $('scPage').value) {
    const isUs = !sector && $('scScope').value === 'us';
    const isDiscover = !sector && !exploring && $('scScope').value === 'discover';
    const priorGroup = $('scGroup').value || window.Watchlist?.state?.activeGroupId;
    const groups = groupList();
    $('scGroup').replaceChildren(...groups.map(g => option(g.id,g.name)));
    if (groups.some(g => g.id === priorGroup)) $('scGroup').value = priorGroup;
    $('scScopeField').hidden = !!sector && !exploring;
    $('scGroupField').hidden = !!sector || isUs || isDiscover || exploring;
    if ($('scDiscoverField')) $('scDiscoverField').hidden = !isDiscover;
    $('seCatalog').hidden = !isExplorerList();
    $('seNavigation').hidden = !exploring;
    $('seWatch').hidden = !exploring;
    paintNewData();
    $('seEtf').hidden = !sector?.nodeId;
    $('scForm').querySelector('[aria-label="검색 조건"]').hidden=isExplorerList();
    $('scOptions').hidden=isExplorerList();
    $('scForm').querySelector('#scOptions + .screenerNote').hidden=isExplorerList();
    $('scResultsTitle').closest('section').hidden=isExplorerList();
    if (exploring) $('scScope').value='sectorExplorer';
    if (isExplorerList()) {window.SectorExplorer.showList(id=>openNode(id));$('seBack').textContent='원래 스크리너로';}
    $('scKindField').hidden = !isUs;
    $('scListInfo').hidden = !isUs;
    $('scSectorSummary').hidden = !sector;
    $('scBackSector').hidden = !sector || exploring;
    $('scTitle').textContent = sector ? `${sector.name} ${sector.symbol||''} · 종목 스크리너` : exploring?'미국 섹터·업종':'종목 스크리너';
    if (sector?.nodeId) {$('seBack').textContent='이전 목록';window.SectorExplorer.renderDetail(sector,id=>openNode(id),openEtfChart,prepareEtf);}
    else if (sector) window.SectorPanel.renderDetail(sector.symbol,sector.payload,sector.loading,sector.needsRefresh);
    if (isExplorerList()) $('seBreadcrumb').replaceChildren();
    for(const control of $('seEtfActions').querySelectorAll('button'))control.disabled=!!operation||prepareInFlight||sector?.loading||!sector?.payload;
    const target = readAssets(pageValue);
    $('scPage').replaceChildren(...Array.from({length:target.pages},(_,i) =>
      option(i,target.total ? `${i*LIMIT+1}–${Math.min((i+1)*LIMIT,target.total)} / ${target.total}종목` : '0종목')));
    $('scPage').value = String(target.page);
    $('scPageField').hidden = isExplorerList() || target.pages <= 1;
    $('scOptions').textContent = (sector ? `등록 소형주 ${target.total}종목` : isUs ? `고정 발굴 목록 · 관심종목 제외 후 ${target.total}종목` : `선택 그룹 ${target.total}종목`) +
      ` · 차트 전략: ${ruleText(ScreenerModel.settings(S))}`;
    return target;
  }
  function readFilters() {
    return {trend:$('scTrend').checked, volumeMin:$('scVolume').checked ? $('scVolumeMin').valueAsNumber : null, strategy:$('scStrategy').value};
  }
  const formKey = (target, filters) => JSON.stringify([target.scope,target.sector,target.group?.id ?? null,target.page,target.assets.map(x=>x.symbol),filters]);
  const currentSettings = () => ScreenerModel.settings(S);
  function staleSettings() {
    return !!result && result.settingsKey !== settingsKey(currentSettings());
  }
  function renderStatus() {
    const n = $('scNotice');
    let message = notice;
    if (!message && staleSettings()) message = '검색 후 차트 전략 설정이 바뀌었어요. 새 설정으로 검색하면 다시 비교할 수 있어요.';
    if (!message && result && result.formKey !== formKey(readAssets(),readFilters())) message = '검색 조건이 바뀌었어요. 아래 표는 이전 검색 결과입니다.';
    n.hidden = !message;
    n.textContent = message;
  }
  function setBusy(active) {
    $('scSearch').textContent = active && ['search','sector'].includes(operation?.kind) ? '검색 중…' : '검색';
    $('scSearch').disabled = active;
    $('scTableWrap').setAttribute('aria-busy',String(active));
    for (const control of $('scForm').querySelectorAll('input,select')) control.disabled = active || control.id === 'scVolumeMin' && !$('scVolume').checked;
    for (const control of $('scRows').querySelectorAll('[data-sc-action="prepare"]')) control.disabled = active || prepareInFlight;
    for(const control of $('seEtfActions').querySelectorAll('button'))control.disabled=active||prepareInFlight||!sector?.payload;
    renderBatchPrepareBar();
  }
  function render() {
    renderStatus();
    const buttons = $('scViews').querySelectorAll('[data-sc-view]');
    $('scViews').hidden = !result?.rows.length;
    $('scRows').replaceChildren();
    $('scTableWrap').hidden = true;
    $('scEmpty').hidden = false;
    for (const th of $('scTableWrap').querySelectorAll('[data-sc-col]')) {
      if (th.dataset.scCol === sortKey) th.setAttribute('aria-sort',direction === 'asc' ? 'ascending' : 'descending');
      else th.removeAttribute('aria-sort');
    }
    if (!result) {
      $('scStatus').textContent = '';
      $('scEmpty').textContent = sector ? sector.loading ? '이 섹터의 저장 일봉을 확인하고 있어요.' :
        '저장 일봉을 보려면 검색을 눌러 주세요.' : '대상과 조건을 선택하고 검색을 눌러 주세요.';
      return;
    }
    const count = {match:0,miss:0,pending:0,all:result.rows.length};
    for (const row of result.rows) count[row.status]++;
    for (const b of buttons) {
      const value = b.dataset.scView;
      b.textContent = `${viewLabel[value]} ${count[value]}`;
      b.setAttribute('aria-pressed',String(view === value));
    }
    const checked = count.match + count.miss;
    const targetLabel = result.target.scope === 'sector' ? `${[result.target.etfSymbol, result.target.nodeName].filter(Boolean).join(' ') || result.target.sector} 등록 소형주` :
      result.target.scope === 'discover' ? ($('scDiscoverPreset')?.selectedOptions?.[0]?.textContent || '추천 종목') :
      result.target.scope === 'us' ? '미국 발굴 목록' : result.target.group?.name || '내 관심종목';
    $('scStatus').textContent = `${targetLabel} · 전체 등록 ${result.target.total}종목 · 현재 페이지 ${count.all}종목 · 판정 ${checked} · 충족 ${count.match} · 불충족 ${count.miss} · 보류 ${count.pending} · 검색 ${stampText(result.at)}`;
    const rows = ScreenerModel.sort(result.rows.filter(row => view === 'all' || row.status === view),sortKey,direction);
    if (!rows.length) {
      $('scEmpty').textContent = count.all ? (view === 'match'
        ? `조건을 충족한 종목이 없어요.${count.pending ? ' 자료가 없는 종목은 판단 보류에서 확인하세요.' : ''}`
        : `${viewLabel[view]}에 해당하는 종목이 없어요.`) : result.empty;
      if(count.all&&sector){const all=make('button',`등록 ${result.target.total}개 · 전체 보기`);all.type='button';all.onclick=()=>{view='all';render();};$('scEmpty').append(document.createTextNode(' '),all);}
      return;
    }
    $('scEmpty').hidden = true;
    const fragment = document.createDocumentFragment();
    for (const row of rows) {
      const tr = make('tr');
      tr.dataset.symbol = row.symbol;
      tr.dataset.status = row.status;
      tr.dataset.strategy = row.strategyCode || '';
      const sym = make('th',row.symbol);
      sym.scope = 'row';
      sym.append(make('small',[row.name,kindLabel[row.kind] || kindLabel.watch,row.group].filter(Boolean).join(' · ')));
      const price = make('td',priceText(row.symbol,row.close),'scNumber');
      const ratio = make('td',Number.isFinite(row.volumeRatio) ? row.volumeRatio.toLocaleString('ko-KR',{maximumFractionDigits:4})+'배' : '—','scNumber');
      const basis = make('td',row.basis || '—','scDate');
      if (row.expectedDate && row.expectedDate !== row.basis) basis.append(make('small','기대일 '+row.expectedDate));
      if (row.source === 'yfinance') basis.append(make('small','Yahoo Finance'));
      if (row.fetchedAt) basis.append(make('small','수집 '+stampText(row.fetchedAt)));
      const why = make('td');
      why.append(make('strong',viewLabel[row.status],'scState'));
      for (const note of row.reasons.length ? row.reasons : [row.reason]) if (note) why.append(make('small',note));
      if (row.strategyLabel && !row.conditions?.strategy?.active) why.append(make('small','전략 · '+row.strategyLabel));
      const action = make('td',null,'scAction');
      if (row.reviewFrame || canPrepare(row)) {
        const mode = row.reviewFrame ? 'chart' : 'prepare';
        const label = mode === 'chart' ? '차트 보기' : rejectedCandles(row) ? '일봉 다시 받기' : '일봉 받기';
        const button = make('button',label);
        button.type = 'button';
        button.dataset.scAction = mode;
        button.setAttribute('aria-label',row.symbol+' '+button.textContent);
        button.disabled = mode === 'chart' ? staleSettings() : prepareInFlight || !!operation;
        button.onclick = () => mode === 'chart' ? openChart(row) : prepare(row);
        action.append(button);
      }
      if (window.Watchlist?.addSymbol && row.symbol && result?.target?.scope !== 'watch') {
        const watched = groupList().some(g => (g.symbols || []).some(s => codeOf(s.symbol) === codeOf(row.symbol)));
        const wb = make('button', watched ? '✓ 관심' : '+ 관심', `scWatchAdd${watched ? ' is-added' : ''}`);
        wb.type = 'button';
        wb.disabled = watched;
        wb.title = watched ? '이미 관심종목에 등록되어 있어요.' : `${row.symbol}을(를) 현재 관심종목 그룹에 추가`;
        wb.onclick = () => {
          try {
            window.Watchlist.addSymbol(row.symbol, row.name || row.symbol);
            wb.textContent = '✓ 관심';
            wb.classList.add('is-added');
            wb.disabled = true;
            window.AppToast?.show('관심종목 추가', `${row.name || row.symbol} (${row.symbol})`, 'ok');
          } catch (_) {}
        };
        action.append(wb);
      }
      if (!action.childNodes.length) action.textContent = '—';
      tr.append(sym,price,ratio,basis,why,action);
      fragment.append(tr);
    }
    $('scRows').append(fragment);
    $('scTableWrap').hidden = false;
    renderBatchPrepareBar();
  }
  let scBatchStatus = '';
  function pendingScreenerRows() {
    return (result?.rows || []).filter(r => canPrepare(r));
  }
  function renderBatchPrepareBar() {
    const title = $('scResultsTitle');
    if (!title) return;
    let bar = $('scBatchBar');
    if (!bar) {
      bar = make('div', null, 'batchPrepareBar');
      bar.id = 'scBatchBar';
      const btn = make('button', '보류 종목 일괄 일봉 받기');
      btn.type = 'button';
      btn.id = 'scBatchPrepare';
      btn.onclick = () => operation?.kind === 'batch-prepare' ? cancelOperation() : runBatchPrepare();
      const st = make('span', '', 'batchPrepareStatus');
      st.id = 'scBatchStatus';
      bar.append(btn, st);
      title.after(bar);
    }
    const pending = pendingScreenerRows();
    const btn = $('scBatchPrepare'), st = $('scBatchStatus');
    const running = operation?.kind === 'batch-prepare';
    if (running) {
      bar.hidden = false;
      btn.textContent = '일괄 받기 취소';
      btn.disabled = false;
      st.textContent = scBatchStatus || '보류 종목 일봉 준비 중…';
    } else {
      bar.hidden = !pending.length && !scBatchStatus;
      btn.textContent = `보류 종목 일괄 일봉 받기 (${pending.length}개)`;
      btn.disabled = !pending.length || !!operation || prepareInFlight;
      st.textContent = scBatchStatus || (pending.length ? '저장 일봉이 없거나 오래된 종목을 순차로 받습니다.' : '');
    }
  }
  async function runBatchPrepare() {
    const list = pendingScreenerRows();
    if (!list.length || operation || prepareInFlight) return;
    const task = begin('batch-prepare');
    prepareInFlight = true;
    let ok = 0, fail = 0;
    try {
      for (let i = 0; i < list.length; i++) {
        if (!isCurrent(task)) break;
        const sym = list[i].symbol;
        scBatchStatus = `수집 중 ${i + 1}/${list.length} (${sym})…`;
        renderBatchPrepareBar();
        try {
          await window.SectorExplorer.request('/api/screener/prepare', {method: 'POST', body: {symbol: sym}, signal: task.controller.signal, timeout: 45000});
          ok++;
        } catch (err) {
          if (!isCurrent(task)) break;
          fail++;
          if (err.status === 429) { scBatchStatus = `요청 제한(429)으로 중단됨 (${ok}개 완료)`; break; }
        }
      }
    } finally {
      if (operation === task) {
        prepareInFlight = false;
        finish(task);
        setBusy(false);
        if (!scBatchStatus.includes('429')) scBatchStatus = `완료: ${ok}개 수신${fail ? ` · ${fail}개 실패` : ''}`;
        renderBatchPrepareBar();
        if (ok > 0) search();
      }
    }
  }
  function setResult(at,target,filters,settings,rows,empty = '') {
    result = {at,target,filters,settings,settingsKey:settingsKey(settings),formKey:formKey(target,filters),rows,empty};
    view = target.scope==='sector' ? 'all' : rows.some(x=>x.status==='match') ? 'match' : rows.some(x=>x.status==='pending') ? 'pending' : 'miss';
    render();
  }
  function derive(asset,raw,filters,settings,at) {
    const row = raw || {symbol:asset.symbol,status:'missing',frame:null};
    const record = ScreenerModel.evaluate({asset,row,filters,settings,evaluateEntry:evaluateEntryContext,now:Date.parse(at)});
    const explanation = dataIssue[row.status];
    if (explanation) {
      record.reason = explanation;
      record.reasons = [explanation];
    } else if (row.status === 'invalid') {
      record.reason = '지원하는 종목 코드 형식이 아니에요.';
      record.reasons = [record.reason];
    }
    if (record.reviewFrame) {
      // 검색 이후 원천이 바뀌어도 차트에는 여기서 고른 자료만 넣는다.
      Object.assign(record.reviewFrame,{name:asset.name,tf:'D',confirmed:true,snapshotEligible:false,sourceDate:record.basis,
        marketAsOf:record.basis,dailyBasisMeta:row.frame?.dailyBasisMeta?.basisTime === record.basis ? row.frame.dailyBasisMeta : undefined});
    }
    return {...record,dataStatus:row.status,group:asset.group || null};
  }
  function begin(kind) {
    const task = {kind,controller:new AbortController()};
    operation = task;
    notice = '';
    setBusy(true);
    return task;
  }
  const isCurrent = task => operation === task && dialog().open;
  function finish(task) {
    if (operation !== task) return;
    operation = null;
    setBusy(false);
    if (dialog().open) renderStatus();
  }
  function sectorRow(row,asOf) {
    return row?.status==='ready'&&(!asOf||row.expectedDate!==asOf)
      ? {...row,status:'unconfirmed',expectedDate:asOf,frame:null} : row;
  }
  function applySector(payload,filters,settings) {
    sector.payload=payload;
    if(sector.nodeId){sector.name=payload.node.name;sector.symbol=payload.node.etfSymbol;sector.pathNodes=payload.path.map(window.SectorExplorer.node);}
    sector.needsRefresh=false;
    sector.loading=false;
    const target=updateTarget();
    const saved=new Map(payload.rows.map(row=>[row.symbol,row]));
    const rows=target.assets.map(asset=>derive(asset,sectorRow(saved.get(asset.symbol),payload.asOf),filters,settings,payload.checkedAt));
    setResult(payload.checkedAt,target,filters,settings,rows,sector.nodeId ? `${sector.symbol?sector.symbol+'는 '+sector.name+' 업종을 관찰하는 ETF입니다. ':''}이 분류에 등록한 개별 종목은 아직 없습니다.` : '이 섹터에 등록된 소형주가 없어요.');
    if(sector.nodeId){result.catalogRevision=payload.catalogRevision;result.snapshotRevision=payload.snapshotRevision;result.nodeId=sector.nodeId;sector.overviewRevision=window.SectorExplorer.overview?.snapshotRevision;paintNewData();}
  }
  async function searchSector() {
    const current = sector;
    if (!current || operation) return;
    if (!serverMode) {notice='앱 서버에 연결해야 섹터의 저장 일봉을 확인할 수 있어요.';renderStatus();return;}
    const filters=readFilters(), settings=currentSettings();
    const task=begin('sector');
    let applied=false;
    current.loading=true;
    updateTarget();
    if (!result) render();
    else { $('scNotice').hidden=false; $('scNotice').textContent='섹터의 저장 일봉을 다시 확인하고 있어요.'; }
    try {
      const payload=current.nodeId ? await window.SectorExplorer.detail(current.nodeId,Number($('scPage').value)||0,task.controller.signal) : await window.SectorPanel.detail(current.symbol,task.controller.signal);
      if (!isCurrent(task)||sector!==current) return;
      applySector(payload,filters,settings);
      applied=true;
    } catch (error) {
      if (!isCurrent(task)||sector!==current) return;
      notice=error.status===404?(current.nodeId?'노드를 찾지 못했어요. 목록 개정과 앱 버전을 확인해 주세요.':'섹터 자료를 읽으려면 앱을 완전히 닫았다가 다시 실행해 주세요.'):error.status===429?'계산기 또는 저장 자료 확인이 혼잡해요. 서버 재시도 시각 이후 검색을 눌러 주세요.':
        '섹터 저장 자료를 확인하지 못했어요. 잠시 뒤 검색을 다시 눌러 주세요.';
      if (result) notice+=` 이전 검색 결과(${stampText(result.at)})는 그대로 표시합니다.`;
    } finally {
      current.loading=false;
      if (!applied&&isCurrent(task)&&sector===current) {updateTarget(); if (!result) render();}
      finish(task);
    }
  }
  async function search(event) {
    event?.preventDefault?.();
    if (operation || !$('scForm').reportValidity()) return;
    if (sector) return searchSector();
    if (exploring) return window.SectorExplorer.refresh();
    const scope = $('scScope').value;
    const filters = readFilters(), settings = currentSettings();
    if (!serverMode) {notice = '로컬 서버에 연결돼야 저장 일봉을 검색할 수 있어요. 앱을 다시 열어 주세요.';renderStatus();return;}
    const task = begin('search');
    focusSymbol = null;
    focusAction = null;
    try {
      if (scope === 'discover') {
        const preset = $('scDiscoverPreset')?.value || 'day_gainers';
        $('scNotice').hidden = false;
        $('scNotice').textContent = 'Yahoo 무료 스크리너에서 오늘의 미국 추천 후보를 가져오고 있어요…';
        const disc = await apiGet('/api/screener/discover?preset=' + encodeURIComponent(preset) + '&count=20', 12000, task.controller.signal);
        if (!isCurrent(task)) return;
        const list = Array.isArray(disc?.assets) ? disc.assets : [];
        discoveredCache = {preset, assets: list};
      }
      const target = readAssets();
      if (!target.assets.length) {
        notice = '';
        setResult(null,target,filters,settings,[],target.scope === 'discover'
          ? '조건에 맞는 미국 추천 후보를 찾지 못했어요. 다른 추천 기준을 선택해 보세요.'
          : target.scope === 'us'
            ? '관심종목을 제외하면 이 유형에 해당하는 발굴 대상이 없어요.'
            : '이 그룹에 등록된 관심종목이 없어요.');
        return;
      }
      $('scNotice').hidden = false;
      $('scNotice').textContent = `저장 일봉을 확인하고 있어요. · ${target.assets.length}종목`;
      const codes = target.assets.map(a=>a.symbol).filter(code => code.length <= 24 && validCode.test(code));
      const response = codes.length ? await apiGet('/api/screener/frames?codes='+encodeURIComponent(codes.join(',')),18000,task.controller.signal)
        : {rows:[],checkedAt:new Date().toISOString()};
      if (!isCurrent(task)) return;
      if (!Array.isArray(response?.rows) || !Number.isFinite(Date.parse(response.checkedAt))) throw new Error('invalid-screener-response');
      const received = new Map(response.rows.map(r=>[r.symbol,r]));
      const rows = target.assets.map(asset => derive(asset,received.get(asset.symbol) || {
        symbol:asset.symbol,status:codes.includes(asset.symbol) ? 'cache-error' : 'invalid',frame:null,
      },filters,settings,response.checkedAt));
      setResult(response.checkedAt,target,filters,settings,rows);
    } catch (error) {
      if (!isCurrent(task)) return;
      notice = error.status === 404 ? '스크리너 자료를 읽으려면 차트 보조기를 완전히 종료한 뒤 다시 실행해 주세요.'
        : error.status === 429 ? 'Yahoo 요청 한도에 도달했어요. 잠시 후 다시 시도해 주세요.'
        : scope === 'discover' ? 'Yahoo 무료 추천 목록을 가져오지 못했어요. 네트워크 연결을 확인해 주세요.'
        : '저장 일봉을 검색하지 못했어요. 잠시 뒤 검색을 다시 눌러 주세요.';
    } finally {finish(task);}
  }
  function prepareFailure(symbol,error) {
    const why=error.kind==='unsupported-provider-mode'?'Yahoo 일봉 설정에서만 자료를 받을 수 있어요.':error.status===429||error.status===409?'이미 자료를 확인 중이에요. 잠시 후 다시 눌러 주세요.':'일봉 확인을 마치지 못했어요. 기존 결과를 유지합니다.';
    return `${symbol} · ${why}`;
  }
  async function prepare(row) {
    if (operation || prepareInFlight || !result || !canPrepare(row)) return;
    if (staleSettings()) {renderStatus();return;}
    const previous = result, openedSector = sector;
    const asOf = openedSector?.payload?.asOf;
    const basisChanged = () => {
      notice = `${row.symbol} · 지금 섹터 기준일과 맞지 않아요. 검색을 눌러 기준일을 다시 맞춰 주세요.`;
    };
    const task = begin('prepare');
    prepareInFlight = true;
    $('scNotice').hidden = false;
    $('scNotice').textContent = row.symbol+' 한 종목의 일봉을 확인하고 있어요.';
    setBusy(true);
    try {
      // 응답을 기다리는 동안 다른 수집을 시작하지 않는다. 화면을 닫아도 서버에 전달된 요청은 이어질 수 있다.
      let payload;
      try{payload=await window.SectorExplorer.request('/api/screener/prepare',{method:'POST',body:{symbol:row.symbol},signal:task.controller.signal,timeout:45000});}
      catch(error){
        if(isCurrent(task))notice=prepareFailure(row.symbol,error);
        return;
      }
      if (!isCurrent(task)) return;
      let raw = payload?.rows?.[0], checkedAt = payload?.checkedAt;
      if (!raw || raw.symbol !== row.symbol || !Number.isFinite(Date.parse(checkedAt))) throw new Error('wrong-symbol');
      if (openedSector) {
        openedSector.needsRefresh=true;
        updateTarget();
        if (!asOf || raw.expectedDate !== asOf) {basisChanged();return;}
        // 공통 준비 응답은 확정일만 확인한다. 섹터 거래일 검증을 통과한 행만 교체한다.
        try {
          const detail=openedSector.nodeId ? await window.SectorExplorer.detail(openedSector.nodeId,previous.target.page,task.controller.signal) : await window.SectorPanel.detail(openedSector.symbol,task.controller.signal);
          if (!isCurrent(task)||sector!==openedSector) return;
          if (detail.asOf!==asOf||openedSector.nodeId&&detail.catalogRevision!==previous.catalogRevision) {basisChanged();return;}
          raw=sectorRow(detail.rows.find(item=>item?.symbol===row.symbol),asOf);
          if (!raw) throw new Error('missing-sector-row');
          checkedAt=detail.checkedAt;
        } catch (_) {
          if (isCurrent(task)) notice=`${row.symbol} · 일봉을 받은 뒤 섹터 검증을 마치지 못했어요. 검색을 눌러 저장 자료를 다시 확인해 주세요.`;
          return;
        }
      }
      const asset = previous.target.assets.find(a=>a.symbol===row.symbol);
      const refreshed = derive(asset,raw,previous.filters,previous.settings,checkedAt);
      result = {...previous,rows:previous.rows.map(x=>x.symbol===row.symbol ? refreshed : x)};
      notice = `${row.symbol} · ${refreshed.reviewFrame ? '일봉 확인. 이 종목의 결과를 갱신했어요.' : refreshed.reason}`;
      if (view !== 'all' && !result.rows.some(x=>x.status===view)) view = refreshed.status;
      render();
      Array.from($('scRows').querySelectorAll('button')).find(b=>b.closest('tr')?.dataset.symbol===row.symbol)?.focus({preventScroll:true});
    } catch (_) {
      if (isCurrent(task)) notice = row.symbol+' 일봉 확인에 실패했어요. 기존 검색 결과를 유지합니다.';
    } finally {
      if(operation===task){prepareInFlight = false;finish(task);setBusy(false);}
    }
  }
  function openChart(row) {
    if (!row.reviewFrame || staleSettings() || operation) {renderStatus();return;}
    const pinned=JSON.parse(JSON.stringify(row.reviewFrame));
    const id=row.decisionIdentity;
    if(!id || id.symbol!==pinned.symbol || id.tf!==pinned.tf || id.source!==pinned.source || id.basis!==pinned.lastConfirmedTime || id.dataRevision!==pinned.dataRevision || id.settingsId!==pinned.settingsId){
      notice='검색 당시의 확정봉과 설정을 확인할 수 없어요. 다시 검색해 주세요.';renderStatus();return;
    }
    Object.defineProperty(pinned,'decisionIdentity',{value:Object.freeze({...id}),enumerable:true,writable:false,configurable:false});
    focusSymbol = row.symbol;
    focusAction = 'chart';
    if (!window.__CF.openScreenerReview(pinned)) {
      notice = '검색 기준일의 봉을 정확히 열지 못했어요. 다시 검색해 주세요.';
      renderStatus();
      return;
    }
    savedTop=$('scScroll').scrollTop;
    savedLeft=$('scTableWrap').scrollLeft;
    reviewOrigin=scene();
    closingForChart=true;
    dialog().close();
    window.scrollTo(0,0);
  }
  const fieldIds=['scScope','scGroup','scPage','scKind','scTrend','scVolume','scVolumeMin','scStrategy'];
  function saveOrdinary() {
    const fields=fieldIds.map(id=>[$(id).value,$(id).checked]);
    ordinary={fields,result,view,sortKey,direction,notice,focusSymbol,focusAction,savedTop,savedLeft};
  }
  function restoreOrdinary() {
    if (!ordinary) return;
    const fields=ordinary.fields;
    ({result,view,sortKey,direction,notice,focusSymbol,focusAction,savedTop,savedLeft}=ordinary);
    for (let i=0;i<fieldIds.length;i++) {
      const field=$(fieldIds[i]);
      field.value=fields[i][0];
      if (field.type==='checkbox') field.checked=fields[i][1];
    }
    updateTarget(fields[2][0]);
    ordinary=null;
  }
  async function openExplorer() {
    if($('sectorPanel').open){$('sectorPanel').close();await new Promise(resolve=>setTimeout(resolve,0));}
    if(!dialog().open)returnFocus=$('openSector');
    if(!exploring){
      if(sector){sector=null;restoreOrdinary();}
      explorerOrdinary=scene();
      // 대상 선택 이벤트는 이미 값을 바꿨으므로 직전 일반 대상은 결과의 대상에서 복원한다.
      if(explorerOrdinary.fields[0][0]==='sectorExplorer')explorerOrdinary.fields[0][0]=ordinaryScope;
    }
    cancelOperation();exploring=true;sector=null;result=null;notice='';explorerHistory=[];savedTop=savedLeft=0;
    if(dialog().open){updateTarget();render();}else open();
    // open/updateTarget가 검증된 목록을 이미 그렸다. 처음 받아오는 경우만 다시 그린다.
    if(window.SectorExplorer.available)return;
    try{await window.SectorExplorer.loadCatalog();if(exploring&&!sector)updateTarget();}
    catch(error){if(exploring&&!sector){$('seCatalogNotice').textContent=error.status===404?'새 탐색을 사용하려면 앱을 업데이트한 뒤 다시 실행해 주세요. 상단 미국 섹터에서 기존 관찰판을 이용할 수 있어요.':'목록 설정 또는 연결을 확인하지 못했어요.';}}
  }
  function openNode(id,{back=false}={}) {
    if(!exploring)return;
    const n=id&&window.SectorExplorer.node(id);if(id&&!n)return;
    cancelOperation();
    if(!back)explorerHistory.push(scene());
    sector=null;result=null;notice='';view='all';focusSymbol=focusAction=null;savedTop=savedLeft=0;$('scPage').value='0';
    if(n)sector={nodeId:id,symbol:n.etfSymbol,name:n.name,payload:null,loading:false,needsRefresh:false};
    // 검색 시작이 로딩 상태와 새 표를 직접 그린다. 같은 상세를 연속해서 재구성하지 않는다.
    if(id&&serverMode)searchSector();else {updateTarget();render();if(id)searchSector();}
    $('scScroll').scrollTop=0;
    if(id){$('scTitle').setAttribute('tabindex','-1');$('scTitle').focus({preventScroll:true});}
    else window.SectorExplorer.restoreListFocus();
  }
  function explorerBack() {
    const prior=explorerHistory.pop();
    if(prior){restoreScene(prior);$('scScroll').scrollTop=savedTop;if(isExplorerList())window.SectorExplorer.restoreListFocus();else $('seBack').focus({preventScroll:true});return;}
    if(sector){openNode(null,{back:true});return;}
    const ordinaryScene=explorerOrdinary;explorerOrdinary=null;exploring=false;
    if(ordinaryScene)restoreScene(ordinaryScene);else {sector=result=null;$('scScope').value='watch';updateTarget();render();}
    $('scScope').focus({preventScroll:true});
  }
  function openEtfChart(etf) {
    if(!sector?.payload||operation)return;
    const at=sector.payload.checkedAt,basis=sector.payload.asOf;
    const record=derive({symbol:etf.symbol,name:sector.name,kind:'etf'},{symbol:etf.symbol,status:etf.dataStatus,expectedDate:basis,frame:etf.frame||etf.reviewFrame},{trend:false,volumeMin:null,strategy:'any'},currentSettings(),at);
    if(!record.reviewFrame){notice='ETF 확정 일봉의 복기 자료를 검증하지 못했어요.';renderStatus();return;}
    openChart(record);
    if(reviewOrigin){reviewOrigin.focusAction='etf-chart';reviewOrigin.focusSymbol=etf.symbol;}
  }
  async function prepareEtf(symbol) {
    if(operation||!sector?.nodeId||!sector.payload)return;
    const current=sector,previous=result,asOf=current.payload.asOf,revision=current.payload.catalogRevision;
    const task=begin('prepare');prepareInFlight=true;updateTarget();
    notice=`${symbol} 한 종목의 일봉을 확인하고 있어요.`;renderStatus();
    try{
      const payload=await window.SectorExplorer.request('/api/screener/prepare',{method:'POST',body:{symbol},signal:task.controller.signal,timeout:45000});
      if(!isCurrent(task)||sector!==current)return;
      if(payload?.rows?.[0]?.symbol!==symbol)throw Error('wrong-symbol');
      const next=await window.SectorExplorer.detail(current.nodeId,previous?.target.page||0,task.controller.signal);
      if(!isCurrent(task)||sector!==current)return;
      current.needsRefresh=true;
      if(next.asOf!==asOf||next.catalogRevision!==revision){notice=`${symbol} 일봉을 받았지만 기준일 또는 목록 개정이 바뀌었어요. 재검색 필요`;}
      else {current.payload={...current.payload,etf:next.etf,benchmark:next.benchmark};notice=`${symbol} 일봉 확인 · ETF 자료만 갱신했어요. 종목 결과와 참여도는 재검색 필요`;}
      updateTarget();renderStatus();
    }catch(error){if(isCurrent(task)&&sector===current){notice=prepareFailure(symbol,error);renderStatus();}}
    finally{if(operation===task){prepareInFlight=false;finish(task);updateTarget();const target=Array.from($('seEtfActions').querySelectorAll('button')).find(b=>b.dataset.sePrepare===symbol);if(dialog().open&&target&&!target.disabled)target.focus({preventScroll:true});}}
  }
  function paintNewData(data=window.SectorExplorer.overview){
    const p=sector?.payload;
    $('seNewData').hidden=!(exploring&&p&&data&&(data.catalogRevision!==p.catalogRevision||sector.overviewRevision&&data.snapshotRevision!==sector.overviewRevision));
  }
  function overviewChanged(data){paintNewData(data);}
  function openSector(symbol,name) {
    if(window.SectorExplorer?.available){openExplorer().then(()=>openNode(window.SectorExplorer.node('sector-'+symbol.toLowerCase())?.id));return;}
    if (dialog().open) return;
    if (sector) {sector=null;restoreOrdinary();}
    saveOrdinary();
    sector={symbol,name,payload:null,loading:false,needsRefresh:false};
    result=null;view='all';sortKey='volumeRatio';direction='desc';notice='';
    focusSymbol=focusAction=null;savedTop=savedLeft=0;
    $('scPage').value='0';
    open();
    if ($('scForm').reportValidity()) searchSector();
  }
  function open() {
    if (dialog().open) return;
    window.ContextHelp?.close();
    window.SectorPanel?.pause();
    updateTarget();
    render();
    const top=savedTop,left=savedLeft;
    dialog().showModal();
    $('scScroll').scrollTop = top;
    $('scTableWrap').scrollLeft = left;
    const prior = Array.from($('scRows').querySelectorAll('button')).find(b=>b.dataset.scAction===focusAction && b.closest('tr')?.dataset.symbol===focusSymbol);
    if(focusAction==='etf-chart'&&$('seEtfChart'))$('seEtfChart').focus({preventScroll:true});
    else if (prior && !prior.disabled) prior.focus({preventScroll:true});
    else $('scClose').focus({preventScroll:true});
  }

  document.addEventListener('DOMContentLoaded',() => {
    if (!window.ScreenerModel || !window.ScreenerUniverse || !window.__CF) return;
    $('openScreener').hidden = false;
    const scHead = $('screenerDialog')?.querySelector('header h2');
    if (scHead && typeof window.createMiniInfoBtn === 'function') {
      scHead.style.display = 'inline-flex';
      scHead.style.alignItems = 'center';
      scHead.style.gap = '8px';
      scHead.append(window.createMiniInfoBtn('스크리너 기준 안내', () => [
        'Yahoo 조정계열 확정 일봉으로 추세·거래량 배수(직전 20봉 평균 대비)·선택 전략 상태를 함께 채점합니다.',
        '오늘의 미국 자동 추천은 Yahoo 공개 스크리너에서 주가 $3 이상 미국 상장주 상위 20개를 가져옵니다.',
        '저장 일봉이 없는 종목은 상단 일괄 일봉 받기 버튼으로 순차 수집 후 자동 재채점됩니다.',
      ]));
    }
    $('scUniverseNote').textContent = `개별주 6개(미국 상장, ${ScreenerUniverse.basis} 시가총액 3억~20억 달러 기준)와 소형주 ETF 2개를 담은 고정 목록입니다. 시장 전체나 현재 시가총액을 뜻하지 않아요.`;
    for (const asset of ScreenerUniverse.assets) {
      const li = make('li'), link = make('a',`${asset.symbol} · ${kindLabel[asset.kind]}`);
      link.href = asset.sourceUrl;link.target = '_blank';link.rel = 'noopener noreferrer';
      li.append(link);$('scUniverseLinks').append(li);
    }
    window.ScreenerPanel = Object.freeze({openSector,openExplorer,overviewChanged});
    $('seBack').onclick=explorerBack;
    $('openScreener').onclick = () => {
      returnFocus=$('openScreener');
      if(S.screenerReview&&reviewOrigin&&!dialog().open)restoreScene(reviewOrigin);
      else if (!exploring&&sector&&!S.screenerReview&&!dialog().open) {sector=null;restoreOrdinary();}
      open();
    };
    $('scClose').onclick = () => dialog().close();
    $('scBackSector').onclick = () => {
      if (sector && !S.screenerReview) {backToSector=sector.symbol;dialog().close();}
    };
    dialog().addEventListener('close',() => {
      if (dialog().open) return;
      const back=backToSector;backToSector=null;
      cancelOperation();
      if(!exploring&&sector&&!S.screenerReview){sector=null;restoreOrdinary();}
      setBusy(false);
      if(back)window.SectorPanel?.open(back);
      else {
        const target=closingForChart?$('openScreener'):returnFocus;
        (target?.isConnected&&!target.disabled?target:$('openScreener')).focus({preventScroll:true});
        closingForChart=false;window.SectorPanel?.resume();
      }
    });
    // 네이티브 dialog는 닫힌 뒤 크기를 잃으므로 보이는 동안 위치를 기억한다.
    $('scScroll').addEventListener('scroll',() => {if (dialog().open) savedTop = $('scScroll').scrollTop;});
    $('scTableWrap').addEventListener('scroll',() => {if (dialog().open) savedLeft = $('scTableWrap').scrollLeft;});
    for (const id of ['scScope','scGroup','scKind','scPage','scDiscoverPreset']) if ($(id)) $(id).onchange = () => {
      if(id==='scScope'){
        if($('scScope').value==='sectorExplorer'){openExplorer();return;}
        const wanted=$('scScope').value;
        if(exploring){const saved=explorerOrdinary;exploring=false;sector=null;explorerHistory=[];explorerOrdinary=null;if(saved)restoreScene(saved);$('scScope').value=wanted;}
        ordinaryScope=wanted;
      }
      if (id !== 'scPage') $('scPage').value = '0';
      notice = '';
      if(id==='scPage'&&sector?.nodeId){result=null;updateTarget();render();searchSector();return;}
      updateTarget();renderStatus();
    };
    dialog().addEventListener('keydown',event=>{
      if(event.key!=='Tab')return;
      const controls=Array.from(dialog().querySelectorAll('button,input,select,a[href],[tabindex]')).filter(n=>!n.disabled&&n.tabIndex>=0&&n.getClientRects().length);
      if(!controls.length){event.preventDefault();$('scClose').focus();return;}
      const first=controls[0],last=controls.at(-1);
      if(event.shiftKey&&(document.activeElement===first||!controls.includes(document.activeElement))){event.preventDefault();last.focus();}
      else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first.focus();}
    });
    for (const id of ['scTrend','scVolume','scVolumeMin','scStrategy']) $(id).addEventListener('input',() => {
      notice = '';
      $('scVolumeMin').disabled = !$('scVolume').checked;
      renderStatus();
    });
    $('scVolumeMin').required = true;
    $('scForm').onsubmit = search;
    for (const b of $('scViews').querySelectorAll('button')) b.onclick = () => {view=b.dataset.scView;render();};
    for (const b of $('scTableWrap').querySelectorAll('[data-sc-sort]')) b.onclick = () => {
      const key = b.dataset.scSort;
      direction = key === sortKey ? (direction === 'asc' ? 'desc' : 'asc') : key === 'symbol' ? 'asc' : 'desc';
      sortKey = key;
      render();
    };
  });
})();
