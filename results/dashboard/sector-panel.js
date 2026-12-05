/* 미국 섹터 관찰판. 루프백의 저장 일봉만 읽으며 계산은 Rust 응답을 표시한다. */
(() => {
  'use strict';
  const PATH = '/api/sector-screener';
  const INTERVAL = 60000;
  const catalog = new Map([
    ['XLK','기술'],['XLF','금융'],['XLV','헬스케어'],['XLY','경기소비재'],['XLP','필수소비재'],
    ['XLE','에너지'],['XLI','산업재'],['XLB','소재'],['XLRE','부동산'],['XLU','유틸리티'],['XLC','커뮤니케이션'],
  ]);
  const stateText = {recovering:'회복 관찰',leading:'선도',weakening:'약화',lagging:'부진 지속',neutral:'중립',insufficient:'평가 부족'};
  const dataText = {ready:'확정 자료 있음',missing:'저장 일봉 없음',stale:'저장 일봉 오래됨',unconfirmed:'일봉 확정 대기',
    calendar:'거래일 확인 불가','calendar-gap':'거래일 누락',insufficient:'일봉 이력 부족',unsupported:'Yahoo 일봉 설정 필요',
    'cache-error':'저장 일봉 오류'};
  const $ = id => document.getElementById(id);
  const el = (tag,text='') => { const node=document.createElement(tag); node.textContent=text; return node; };
  const date = value => typeof value==='string'&&/^\d{4}-\d{2}-\d{2}$/.test(value)&&Number.isFinite(Date.parse(value));
  const clock = value => Number.isFinite(Date.parse(value)) ? fmtClock(value) : '—';
  const percent = (value, unit='%', signed=false) => Number.isFinite(value)
    ? (signed&&value>0?'+':'')+(value*100).toFixed(2)+unit : '—';
  const engineIssue = payload => payload.engineStatus==='unavailable'?'Rust 계산기 미설치':
    payload.engineStatus==='error'?'Rust 계산 확인 실패':null;
  const sameBasis = payload => (payload.asOf===null || date(payload.asOf))&&Number.isFinite(Date.parse(payload.checkedAt));
  const common = (payload,mode) => payload?.schema==='sector-screener-v1'&&payload.mode===mode&&
    payload.source==='yfinance'&&payload.benchmark==='IWM'&&sameBasis(payload);
  const tradingBasis = payload => `기준 거래일 ${payload.asOf||'확인 불가'} · Yahoo Finance · 저장 자료 확인 ${clock(payload.checkedAt)}`;
  const observation = (payload,row) => payload?.asOf&&row?.dataStatus==='ready'&&payload.engineStatus==='ready'&&
    payload.benchmarkStatus==='ready'&&row.value?.symbol===row.symbol&&Object.hasOwn(stateText,row.value.state) ? row.value : null;
  function sectorStatus(payload,row,value) {
    if (value) return stateText[value.state];
    if (!payload) return '확인 대기';
    if (row?.dataStatus!=='ready') return Object.hasOwn(dataText,row?.dataStatus)?dataText[row.dataStatus]:'자료 미확인';
    if (payload.benchmarkStatus!=='ready') return 'IWM 비교 보류';
    return engineIssue(payload)||'평가 보류';
  }
  let overview=null, issue='', active=null, timer=0, lastAttempt=0, selected=null;
  const rowNodes=new Map();
  const board = () => $('sectorPanel');
  const eligible = () => (!window.SectorExplorer || window.SectorExplorer.unavailable) && !window.SectorExplorer?.available && !document.hidden && typeof serverMode!=='undefined' && serverMode && !$('screenerDialog').open && !S.screenerReview;

  function render() {
    const checked=overview?.sectors.filter(row=>{
      const value=observation(overview,row);
      return value && value.state!=='insufficient';
    }).length||0;
    const benchmark=overview?(overview.benchmarkStatus==='ready'?'IWM 비교 기준 있음':
      `IWM · ${Object.hasOwn(dataText,overview.benchmarkStatus)?dataText[overview.benchmarkStatus]:'자료 미확인'}`):'';
    $('sectorBasis').textContent = [issue||(!overview?'저장 일봉 확인 중':''),overview&&tradingBasis(overview),benchmark,
      overview&&engineIssue(overview)].filter(Boolean).join(' · ');
    const quick = issue ? '자료 확인 필요' : !overview ? '저장 일봉 확인 중' : checked ? `확인 ${checked}/11` : '평가 보류 11/11';
    $('sectorQuick').textContent = quick;
    $('openSector').title = overview?.asOf ? `미국 섹터 · ${overview.asOf} · ${quick}` : `미국 섹터 · ${quick}`;
    for (const [symbol,cell] of rowNodes) {
      const row=overview?.sectors.find(item=>item.symbol===symbol);
      const value=observation(overview,row);
      cell.tr.dataset.sectorState=value?.state||'pending';
      cell.state.textContent=sectorStatus(overview,row,value);
      cell.short.textContent=percent(value?.returnShort,'%',true);
      cell.relative.textContent=percent(value?.relShort,'%p',true);
      cell.drawdown.textContent=percent(value?.drawdown);
      cell.fetched.textContent=clock(row?.fetchedAt);
    }
  }
  function stop() {
    clearTimeout(timer);
    timer=0;
    const task=active;
    active=null;
    task?.abort();
    $('sectorRefresh').disabled=false;
  }
  async function refresh(force=false) {
    clearTimeout(timer);
    if (!eligible()) return;
    if (active) return;
    const elapsed=Date.now()-lastAttempt;
    if (!force && elapsed>=0 && elapsed<INTERVAL) {
      timer=setTimeout(refresh,INTERVAL-elapsed);
      return;
    }
    const task=new AbortController();
    active=task;
    lastAttempt=Date.now();
    $('sectorRefresh').disabled=true;
    try {
      const data=await ChartApi.get(PATH,6500,task.signal);
      if (active!==task || !eligible()) return;
      if (!common(data,'overview')||!Array.isArray(data.sectors)||data.sectors.length!==catalog.size||
          new Set(data.sectors.map(row=>row?.symbol)).size!==catalog.size||data.sectors.some(row=>!catalog.has(row?.symbol)))
        throw new Error('invalid-sector-overview');
      overview=data;
      issue='';
    } catch (error) {
      if (active!==task || !eligible()) return;
      issue=error.status===404?'앱을 다시 실행하면 섹터 자료를 사용할 수 있어요.':error.status===429?
        '저장 자료 확인이 지연됐어요.':'섹터 저장 자료를 확인하지 못했어요.';
      if (overview) issue+=' 이전 확인 결과를 표시합니다.';
    } finally {
      if (active===task) {
        active=null;
        $('sectorRefresh').disabled=false;
        if (eligible()) {render(); timer=setTimeout(refresh,INTERVAL);}
      }
    }
  }
  function connectionChanged() {
    if (!rowNodes.size) return;
    if (serverMode) {issue='';if(window.SectorExplorer)window.SectorExplorer.start();else refresh();}
    else {stop();window.SectorExplorer?.pause();overview=null;issue='로컬 서버에 연결되지 않았어요.';render();}
  }
  function open(focusSymbol=null) {
    if(window.SectorExplorer?.available){window.ScreenerPanel.openExplorer();return;}
    if (board().open || $('screenerDialog').open) return;
    window.ContextHelp?.close();
    board().showModal();
    const target = catalog.has(focusSymbol) ? rowNodes.get(focusSymbol)?.button : $('sectorClose');
    target?.focus({preventScroll:!focusSymbol});
    refresh();
  }
  async function detail(symbol,signal) {
    if (!catalog.has(symbol)) throw new Error('invalid-sector');
    const url=PATH+'?sector='+encodeURIComponent(symbol);
    let data;
    try {data=await ChartApi.get(url,6500,signal);}
    catch (error) {
      if (error.status!==429||signal?.aborted) throw error;
      // 이미 도착한 개요 요청은 브라우저에서 취소해도 서버가 끝내는 중일 수 있다.
      await new Promise(resolve=>setTimeout(resolve,350));
      if (signal?.aborted) throw error;
      data=await ChartApi.get(url,6500,signal);
    }
    if (!common(data,'detail')||data.sector?.symbol!==symbol||!Array.isArray(data.groups)||
        !Array.isArray(data.assets)||!Array.isArray(data.rows)||
        data.assets.some(asset=>typeof asset?.symbol!=='string'||asset.kind!=='stock')||
        new Set(data.assets.map(asset=>asset.symbol)).size!==data.assets.length||
        data.groups.some(group=>typeof group?.name!=='string'||!Array.isArray(group.symbols))||
        data.bundle && (data.bundle.sector!==symbol || data.bundle.asOf!==data.asOf))
      throw new Error('invalid-sector-detail');
    return data;
  }
  function renderDetail(symbol,payload,loading=false,needsRefresh=false) {
    $('scSectorTitle').textContent=`${catalog.get(symbol)} ${symbol} · 등록 업종 참여도`;
    $('scSectorGroups').replaceChildren();
    $('scSectorBasis').textContent=payload ? `${tradingBasis(payload)} · ETF ${sectorStatus(payload,payload.sector,observation(payload,payload.sector))}` :
      loading ? '등록 업종과 저장 일봉 확인 중…' : '섹터 저장 자료를 확인할 수 없어요.';
    const bundle=needsRefresh?null:payload?.bundle;
    const summary=bundle?.summary;
    $('scSectorMetrics').textContent = needsRefresh?'일봉을 갱신했어요. 업종 참여도는 다시 검색하면 반영합니다.':
      !payload?'':payload.groupStatus==='invalid-sector-groups'?'업종 목록 설정을 확인해야 해요.':
      !payload.groups.length?'이 섹터에는 아직 등록된 업종과 소형주가 없어요.':
      !summary ? engineIssue(payload)||'업종 참여도 평가 자료 부족':
      `표본 평가 ${summary.evaluated}/${payload.assets.length}종목 · 20일선 위 ${summary.above}종목 · `+
      `참여율 ${percent(summary.breadth)} · 5거래일 변화 ${percent(summary.breadthChange,'%p',true)} (같은 종목 ${summary.pairedEvaluated}) · `+
      `업종 확산 ${percent(summary.spread)} (평가 ${summary.groupsEvaluated}/${payload.groups.length}업종)`;
    for (const group of payload?.groups||[]) {
      const value=bundle?.groups?.find(item=>item.name===group.name);
      const line=el('li');
      line.append(el('strong',group.name),el('span',value ?
        `평가 ${value.evaluated}/${value.members}종목 · 20일선 위 ${value.above}종목 · ${value.breadth==null?'참여율 평가 부족':`참여율 ${percent(value.breadth)}`}`:
        `등록 ${group.symbols.length}종목 · 참여율 미확인`));
      $('scSectorGroups').append(line);
    }
  }
  window.SectorPanel=Object.freeze({connectionChanged,open,detail,renderDetail,pause:stop,resume:refresh});
  document.addEventListener('visibilitychange',()=>document.hidden?stop():refresh());
  window.addEventListener('pagehide',stop);
  window.addEventListener('pageshow',()=>refresh());
  document.addEventListener('DOMContentLoaded',()=>{
    if (!$('openSector')||!window.ScreenerPanel) return;
    for (const [symbol,name] of catalog) {
      const tr=el('tr'), head=el('th'), button=el('button',symbol), label=el('small',name);
      button.type='button'; button.dataset.sectorSymbol=symbol;
      button.setAttribute('aria-label',`${symbol} ${name} 종목 스크리너 열기`);
      head.scope='row'; head.append(button,label);
      const state=el('td'), short=el('td'), relative=el('td'), drawdown=el('td'), fetched=el('td');
      short.className=relative.className=drawdown.className='scNumber';
      tr.append(head,state,short,relative,drawdown,fetched);
      $('sectorRows').append(tr);
      rowNodes.set(symbol,{tr,button,state,short,relative,drawdown,fetched});
      button.onclick=()=>{
        selected=symbol;
        stop();
        board().close();
        window.ScreenerPanel.openSector(symbol,name);
      };
    }
    $('openSector').hidden=false;
    $('openSector').onclick=async()=>{
      if(board().open||$('screenerDialog').open)return;
      try{await window.SectorExplorer.loadCatalog();window.ScreenerPanel.openExplorer();}
      catch(error){if(error.status===404 || !serverMode)open(selected);else window.ScreenerPanel.openExplorer();}
    };
    $('sectorRefresh').onclick=()=>refresh(true);
    $('sectorClose').onclick=()=>board().close();
    board().addEventListener('close',()=>{
      if (!board().open&&!$('screenerDialog').open) {
        $('openSector').focus({preventScroll:true});refresh();
      }
    });
    connectionChanged();
  });
})();
