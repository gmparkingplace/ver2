/* 검증된 서버 카탈로그만 탐색한다. 읽기와 명시적인 준비/수집 동의를 분리한다. */
(() => {
  'use strict';
  const $ = id => document.getElementById(id);
  const SCHEMA = 'sector-explorer-v2', BASE = '/api/sector-explorer/v2/';
  const labels = {ready:'확정 자료 있음',missing:'저장 일봉 없음',stale:'저장 일봉 오래됨',unconfirmed:'일봉 확정 대기',calendar:'거래일 확인 불가','calendar-gap':'거래일 누락',unsupported:'Yahoo 일봉 설정 필요','cache-error':'저장 자료 오류',insufficient:'일봉 이력 부족'};
  const states = {leading:'선도',recovering:'회복 관찰',neutral:'중립',weakening:'약화',lagging:'부진 지속',insufficient:'평가 부족'};
  const workerLabels = {off:'저장 자료만 관찰',waiting:'자동 갱신 대기',collecting:'일봉 확인 중',ready:'확정 일봉 준비 완료','waiting-rate-limit':'요청 제한으로 대기',blocked:'자동 갱신 보류',error:'자동 갱신 오류'};
  const watchReasons = {'explorer-disabled':'섹터 탐색이 꺼져 있어요.','shared-cache-disabled':'공유 시세 캐시가 꺼져 있어요.','unsupported-provider-mode':'일봉 공급처가 Yahoo가 아니에요.','calendar-unavailable':'거래일을 확인할 수 없어요.','catalog-unavailable':'ETF 목록을 확인할 수 없어요.','clock-behind':'저장된 거래일보다 시스템 시각이 앞서 있어요.','watch-state-unreadable':'저장된 동의 또는 시도 기록을 읽을 수 없어요.','watch-state-or-cache-unavailable':'저장된 작업 기록이나 시세 캐시를 읽을 수 없어요.','watch-owned-by-other-server':'다른 로컬 앱 서버가 갱신을 맡고 있어요.','rate-limited':'공급처가 요청을 제한했어요.','attempt-budget':'이번 거래일의 시도 한도에 도달했어요.','retry-wait':'다음 재시도까지 기다려요.',spacing:'다음 ETF 조회 간격을 기다려요.','queue-busy':'다른 조회가 끝나기를 기다려요.','source-refresh-required':'아직 확정 일봉을 확인하지 못했어요.','provider-unavailable':'공급처에 연결하지 못했어요.'};
  const el = (tag,text='') => {const n=document.createElement(tag);n.textContent=text;return n;};
  const clock = value => Number.isFinite(Date.parse(value)) ? fmtClock(value) : '—';
  const pct = (v,unit='%',signed=false) => Number.isFinite(v) ? (signed&&v>0?'+':'')+(v*100).toFixed(2)+unit : '—';
  let catalog=null, overview=null, catalogPromise=null, unavailable=false, watch=null;
  let timer=0, overviewTask=null, watchTask=null, watching=false, selectNode=null,lastAttempt=0;
  let batchTask=null, batchStatusText='';
  let listIssue='', expanded=new Set(), listFocus=null, listTop=0;
  function validateCatalog(data) {
    if (data?.schema!==SCHEMA||data.mode!=='catalog'||!data.catalogRevision||data.benchmarkSymbol!=='IWM'||!Array.isArray(data.nodes)||!data.nodes.length) throw Error('invalid-catalog');
    const ids=new Map(), symbols=new Set();
    for (const node of data.nodes) {
      if (!node||typeof node.id!=='string'||!/^[a-z][a-z0-9-]{0,119}$/.test(node.id)||!['sector','industry'].includes(node.kind)||typeof node.name!=='string'||node.aliases!=null&&(!Array.isArray(node.aliases)||node.aliases.some(a=>typeof a!=='string'))||!Number.isInteger(node.memberCount)||node.memberCount<0||ids.has(node.id)||node.etfSymbol!=null&&!/^[A-Z][A-Z0-9.-]{0,23}$/.test(node.etfSymbol)||node.etfSymbol&&symbols.has(node.etfSymbol)) throw Error('invalid-catalog-node');
      ids.set(node.id,node);if(node.etfSymbol) symbols.add(node.etfSymbol);
    }
    if(data.nodes.filter(n=>n.kind==='sector').length!==11) throw Error('invalid-sector-count');
    for(const node of data.nodes) if(node.kind==='sector' ? node.parentId!=null : ids.get(node.parentId)?.kind!=='sector') throw Error('invalid-parent');
    return data;
  }
  async function request(path,{signal,method='GET',body,timeout=18000}={}) {
    const controller=new AbortController();
    let rejectWait;
    const interrupted=new Promise((_,reject)=>{rejectWait=reject;});
    const abort=()=>{controller.abort();const error=Error('request-cancelled');error.name='AbortError';rejectWait(error);};
    signal?.addEventListener('abort',abort,{once:true});if(signal?.aborted)abort();
    const handle=setTimeout(abort,timeout);
    try {
      // 본문이 멈추거나 모의 fetch가 취소 신호를 무시해도 화면 대기는 반드시 끝낸다.
      return await Promise.race([interrupted,(async()=>{
        const response=await fetch(path,{method,cache:'no-store',signal:controller.signal,headers:body?{'Content-Type':'application/json',...(path.includes('sector-watch')?{'X-Chart-Sector-Watch':'1'}:{'X-Chart-Screener':'1'})}:{},...(body?{body:JSON.stringify(body)}:{})});
        let payload;
        try{payload=await response.json();}catch(error){if(!response.ok)error.status=response.status;throw error;}
        if(!response.ok){const error=Error(payload?.error||'request-failed');error.status=response.status;error.kind=payload?.kind;error.retryAfter=response.headers?.get('Retry-After');error.retryAt=payload?.retryAt;throw error;}
        return payload;
      })()]);
    } finally {clearTimeout(handle);signal?.removeEventListener('abort',abort);}
  }
  const fetchCatalog=async signal=>validateCatalog(await request(BASE+'catalog',{signal}));
  async function loadCatalog() {
    if(catalog)return catalog;
    if(catalogPromise)return catalogPromise;
    catalogPromise=(async()=>{
      try {catalog=await fetchCatalog();unavailable=false;listIssue='';$('openSector').setAttribute('aria-controls','screenerDialog');return catalog;}
      catch(error){unavailable=error.status===404;listIssue=unavailable?'새 탐색을 사용하려면 앱을 업데이트한 뒤 다시 실행해 주세요.':'목록 설정 또는 연결을 확인할 수 없어요.';if(catalog){listIssue+=' 이전 검증 목록을 표시합니다.';return catalog;}throw error;}
      finally {catalogPromise=null;}
    })();
    return catalogPromise;
  }
  const node = id => catalog?.nodes.find(n=>n.id===id);
  function rowState(row) {
    if(row?.dataStatus!=='ready')return labels[row?.dataStatus]||'자료 미확인';
    if(overview?.benchmark?.dataStatus!=='ready')return 'IWM 비교 보류';
    return metricLabel(row,overview);
  }
  function metricLabel(etf,payload) {
    if(etf?.metricStatus==='ready')return states[etf.value?.state]||'평가 보류';
    if(etf?.dataStatus==='ready'&&payload?.benchmark?.dataStatus!=='ready')return 'IWM 비교 보류';
    if(etf?.reason==='engine-not-installed')return 'Rust 계산기 미설치';
    if(etf?.metricStatus==='unavailable')return '비교 계산 불가';
    return '평가 보류';
  }
  function memberMetrics(payload,registered) {
    const members=payload?.members,summary=payload?.bundle?.summary;
    const issue=registered&&!summary&&(payload?.bundleReason||payload?.engineReason);
    const evaluated=issue?null:members?.evaluated??summary?.evaluated;
    const paired=Number.isInteger(summary?.pairedEvaluated)?` (같은 종목 ${summary.pairedEvaluated}개)`:'';
    const reason=!issue?'':issue==='bundle-input-too-large'?' · 전체 표본이 계산 한도를 넘어 참여도는 표시하지 않아요.':issue==='engine-not-installed'?' · Rust 계산기 미설치로 참여도를 계산하지 못했어요.':' · 참여도 계산에 실패했어요.';
    return `등록 종목 ${registered}개 · ${Number.isInteger(evaluated)?`평가 ${evaluated}개`:'평가 수 미확인'} · 참여율 ${pct(members?.breadth??summary?.breadth)} · 5거래일 변화 ${pct(members?.breadthChange??summary?.breadthChange,'%p',true)}${paired} · 업종 확산 ${pct(members?.spread??summary?.spread)}`+reason;
  }
  function button(text,handler){const n=el('button',text);n.type='button';n.onclick=handler;return n;}
  function renderList() {
    const host=$('seNodes');if(!host)return;
    const active=document.activeElement?.dataset,activeNode=active?.seNode,activeExpand=active?.seExpand;
    const scroll=$('scScroll').scrollTop;
    if(activeNode)listFocus=activeNode;
    host.replaceChildren();
    $('seCatalogNotice').textContent=listIssue||(!catalog?'등록 목록 확인 중…':'');
    if(!catalog)return;
    const q=$('seSearch').value.trim().toLocaleLowerCase('ko-KR');
    const matches=n=>[n.name,n.etfSymbol,...(n.aliases||[])].filter(Boolean).join(' ').toLocaleLowerCase('ko-KR').includes(q);
    const rows=[...(overview?.sectors||[]),...(overview?.industryEtfs||[])];
    let count=0;
    for(const parent of catalog.nodes.filter(n=>n.kind==='sector')) {
      const children=catalog.nodes.filter(n=>n.parentId===parent.id), hitChildren=children.filter(matches);
      if(q&&!matches(parent)&&!hitChildren.length)continue;
      const group=el('div');group.className='seNodeGroup';
      const append=n=>{
        count++;const line=el('div');line.className=n.kind==='sector'?'seNode':'seNode seChild';line.dataset.nodeId=n.id;
        const choose=button(`${n.etfSymbol?n.etfSymbol+' ':''}${n.name} · 등록 종목 ${n.memberCount}개`,()=>{listFocus=n.id;listTop=$('scScroll').scrollTop;selectNode?.(n.id);});
        choose.dataset.seNode=n.id;choose.setAttribute('aria-label',`${n.etfSymbol||''} ${n.name} 등록 종목 보기 ${n.memberCount}개`);
        line.append(choose);
        const row=rows.find(r=>r.id===n.id||r.symbol===n.etfSymbol);
        if(n.etfSymbol){const status=el('span',rowState(row));status.className='seObservation';line.append(status);if(row?.metricStatus==='ready')line.append(el('span',`5거래일 ${pct(row.value?.returnShort,'%',true)} · IWM 대비 ${pct(row.value?.relShort,'%p',true)}`));}
        if(n===parent&&children.length){const open=q?true:expanded.has(n.id);const expand=button(open?'업종 접기':'업종 펼치기',()=>{expanded.has(n.id)?expanded.delete(n.id):expanded.add(n.id);renderList();host.querySelector(`[data-se-expand="${n.id}"]`)?.focus({preventScroll:true});});expand.dataset.seExpand=n.id;expand.setAttribute('aria-label',`${n.etfSymbol} ${n.name} 업종 ${open?'접기':'펼치기'}`);expand.setAttribute('aria-expanded',String(open));line.append(expand);}
        group.append(line);
      };
      append(parent);if(q||expanded.has(parent.id))for(const child of q&&!matches(parent)?hitChildren:children)append(child);
      host.append(group);
    }
    if(!count)host.append(el('p','등록 목록에서 찾을 수 없어요. 회사·공급처 검색은 하지 않습니다.'));
    const sectors=catalog.nodes.filter(n=>n.kind==='sector').length, industries=catalog.nodes.filter(n=>n.kind==='industry'&&n.etfSymbol).length;
    $('seBasis').textContent=`광역 섹터 ${sectors}개 · 업종 ETF ${industries}개 · 비교: IWM 소형주 · 기준 거래일 ${overview?.asOf||'확인 불가'} · 저장 자료 확인 ${clock(overview?.checkedAt)}`;
    renderBatchBar();
    if(activeNode||activeExpand){const target=Array.from(host.querySelectorAll('button')).find(b=>activeNode?b.dataset.seNode===activeNode:b.dataset.seExpand===activeExpand);target?.focus({preventScroll:true});$('scScroll').scrollTop=scroll;}
  }
  function pendingEtfs() {
    if(!catalog)return [];
    const rows=[...(overview?.sectors||[]),...(overview?.industryEtfs||[])];
    const ready=new Set(rows.filter(r=>r?.dataStatus==='ready').map(r=>r.symbol));
    const list=[];
    if(overview?.benchmark?.dataStatus!=='ready')list.push('IWM');
    for(const n of catalog.nodes){if(n.etfSymbol&&!ready.has(n.etfSymbol)&&!list.includes(n.etfSymbol))list.push(n.etfSymbol);}
    return list;
  }
  function renderBatchBar() {
    const basis=$('seBasis');if(!basis)return;
    let bar=$('seBatchBar');
    if(!bar){
      bar=el('div');bar.id='seBatchBar';bar.className='batchPrepareBar';
      const btn=button('미준비 ETF 일괄 받기',()=>batchTask?cancelBatch():runBatchPrepare());
      btn.id='seBatchPrepare';
      const st=el('span');st.id='seBatchStatus';st.className='batchPrepareStatus';
      bar.append(btn,st);basis.after(bar);
    }
    const pending=pendingEtfs();
    const btn=$('seBatchPrepare'),st=$('seBatchStatus');
    if(batchTask){
      bar.hidden=false;btn.textContent='일괄 받기 취소';btn.disabled=false;
      st.textContent=batchStatusText||'ETF 일봉 준비 중…';
    } else {
      bar.hidden=!pending.length&&!batchStatusText;
      btn.textContent=`미준비 ETF 일괄 받기 (${pending.length}개)`;
      btn.disabled=!pending.length||typeof serverMode==='undefined'||!serverMode;
      st.textContent=batchStatusText||(pending.length?'Yahoo 확정 일봉이 없는 섹터 ETF와 IWM을 순차로 받습니다.':'');
    }
  }
  function cancelBatch(){if(batchTask){batchTask.abort();batchTask=null;batchStatusText='일괄 받기를 취소했어요.';renderBatchBar();}}
  async function runBatchPrepare() {
    const list=pendingEtfs();if(!list.length||batchTask)return;
    const task=new AbortController();batchTask=task;
    let ok=0,fail=0;
    for(let i=0;i<list.length;i++){
      if(batchTask!==task||task.signal.aborted)break;
      const sym=list[i];
      batchStatusText=`수집 중 ${i+1}/${list.length} (${sym})…`;renderBatchBar();
      try{
        await request('/api/screener/prepare',{method:'POST',body:{symbol:sym},signal:task.signal,timeout:45000});
        ok++;
      }catch(err){
        if(task.signal.aborted)break;
        fail++;
        if(err.status===429){batchStatusText=`요청 제한(429)으로 중단됨 (${ok}개 완료 · 잠시 후 다시 시도)`;break;}
      }
    }
    if(batchTask===task){
      batchTask=null;
      if(!batchStatusText.includes('429'))batchStatusText=`완료: ${ok}개 수신${fail?` · ${fail}개 실패`:''}`;
      renderBatchBar();
      refresh(true);
    }
  }
  function renderWatch() {
    $('seWatchToggle').disabled=!watch||watching||(!watch.enabled&&watch.available===false);
    $('seWatchToggle').textContent=watch?.enabled?'ETF 일봉 자동 갱신 끄기':'ETF 일봉 자동 갱신 켜기';
    if(watch)$('seWatchStatus').textContent=[workerLabels[watch.status]||'상태 미확인',`${watch.completed??0}/${watch.total??0}`,`확정 거래일 ${watch.asOf||'—'}`,`저장 확인 ${clock(watch.checkedAt)}`,`다음 확인 ${clock(watch.nextCheckAt)}`,`마지막 원천 시도 ${clock(watch.lastAttemptAt)}`,`확정 자료의 원천 조회 ${clock(watch.lastSuccessAt)}`,watch.reason&&`사유: ${watchReasons[watch.reason]||'저장 상태를 확인해 주세요.'}`].filter(Boolean).join(' · ');
  }
  async function readWatch() {
    if(watchTask||watching)return;const task=new AbortController();watchTask=task;
    try{const next=await request('/api/sector-watch/status',{signal:task.signal});if(watchTask!==task)return;if(typeof next.enabled!=='boolean'||!Object.hasOwn(workerLabels,next.status))throw Error('invalid-watch');watch=next;renderWatch();}
    catch(_){if(watchTask===task){watch=null;renderWatch();$('seWatchStatus').textContent='자동 갱신 상태를 읽지 못했어요. 저장 자료 탐색은 계속할 수 있습니다.';}}
    finally{if(watchTask===task)watchTask=null;}
  }
  async function toggleWatch() {
    if(!watch||watching||(!watch.enabled&&watch.available===false))return;
    const enabled=!watch.enabled;watching=true;
    // 설정 변경 전의 상태 조회가 늦게 도착해 새 동의를 덮지 않게 한다.
    watchTask?.abort();watchTask=null;renderWatch();
    try{const next=await request('/api/sector-watch/settings',{method:'POST',body:{enabled}});if(next.enabled!==enabled||!Object.hasOwn(workerLabels,next.status))throw Error('invalid-watch');watch=next;}
    catch(_){watch=null;$('seWatchStatus').textContent='설정을 바꾸지 못했어요. 서버의 현재 상태를 다시 확인합니다.';}
    finally{watching=false;renderWatch();if(!watch)readWatch();}
  }
  async function refresh(force=false) {
    clearTimeout(timer);timer=0;
    if(document.hidden||typeof serverMode==='undefined'||!serverMode||!catalog||overviewTask)return;
    const elapsed=Date.now()-lastAttempt;
    if(!force&&elapsed>=0&&elapsed<60000){timer=setTimeout(refresh,60000-elapsed);return;}
    const task=new AbortController();overviewTask=task;lastAttempt=Date.now();
    try {
      const data=await request(BASE+'overview',{signal:task.signal,timeout:10000});
      if(overviewTask!==task||document.hidden)return;
      if(data?.schema!==SCHEMA||data.mode!=='overview'||!Array.isArray(data.sectors)||!Array.isArray(data.industryEtfs)||data.benchmark?.symbol!=='IWM'||!Number.isFinite(Date.parse(data.checkedAt)))throw Error('invalid-overview');
      // 새 목록과 그 목록의 개요는 함께 적용한다. 중간에 탭을 숨기면 둘 다 이전 상태다.
      const nextCatalog=data.catalogRevision===catalog.catalogRevision?catalog:await fetchCatalog(task.signal);
      if(overviewTask!==task||document.hidden)return;
      if(data.catalogRevision!==nextCatalog.catalogRevision||typeof data.snapshotRevision!=='string'||!data.snapshotRevision)throw Error('catalog-changed');
      for(const [kind,rows] of [['sector',data.sectors],['industry',data.industryEtfs]]){
        const nodes=nextCatalog.nodes.filter(n=>n.kind===kind&&n.etfSymbol);
        if(rows.length!==nodes.length||!nodes.every(n=>rows.some(r=>r?.id===n.id&&r.symbol===n.etfSymbol)))throw Error('invalid-overview');
      }
      catalog=nextCatalog;overview=data;listIssue='';
      const checked=data.sectors.filter(r=>r.metricStatus==='ready').length;
      $('sectorQuick').textContent=`확인 ${checked}/11`;
      window.ScreenerPanel?.overviewChanged(data);
      if(!$('seCatalog').hidden)renderList();
    } catch(error){if(overviewTask===task){listIssue=error.status===429?'저장 자료 확인이 지연됐어요.':'저장 자료를 확인하지 못했어요.';if(overview)listIssue+=' 이전 확인 결과를 표시합니다.';if(!$('seCatalog').hidden)renderList();}}
    finally {if(overviewTask===task){overviewTask=null;readWatch();if(!document.hidden)timer=setTimeout(refresh,60000);}}
  }
  async function detail(id,page=0,signal) {
    if(!node(id))throw Error('unknown-node');
    const path=BASE+`node?id=${encodeURIComponent(id)}&page=${page}`;
    let data;
    try{data=await request(path,{signal});}
    catch(error){
      if(error.status!==429||signal?.aborted)throw error;
      const retrySeconds=Number(error.retryAfter),retryStamp=Date.parse(error.retryAt||error.retryAfter);
      const delay=Number.isFinite(retrySeconds)&&error.retryAfter?retrySeconds*1000:Number.isFinite(retryStamp)?Math.max(0,retryStamp-Date.now()):350;
      if(delay>3000)throw error;
      await new Promise((resolve,reject)=>{const cancel=()=>{clearTimeout(handle);reject(error);};const handle=setTimeout(()=>{signal?.removeEventListener('abort',cancel);resolve();},Math.max(0,delay));signal?.addEventListener('abort',cancel,{once:true});if(signal?.aborted)cancel();});
      data=await request(path,{signal});
    }
    const n=node(id),p=data?.page;
    if(!n||data?.schema!==SCHEMA||data.mode!=='node'||data.catalogRevision!==catalog.catalogRevision||!['id','kind','parentId','name','etfSymbol'].every(k=>data.node?.[k]===n[k])||data.etf?.symbol!==n.etfSymbol||data.benchmark?.symbol!=='IWM'||typeof data.snapshotRevision!=='string'||!data.snapshotRevision||!Number.isFinite(Date.parse(data.checkedAt))||!(data.asOf===null||typeof data.asOf==='string'&&/^\d{4}-\d{2}-\d{2}$/.test(data.asOf)))throw Error('invalid-node-response');
    const pathIds=n.parentId?[n.parentId,id]:[id],children=catalog.nodes.filter(c=>c.parentId===id);
    if(!Array.isArray(data.path)||data.path.length!==pathIds.length||!pathIds.every((value,i)=>value===data.path[i])||!Array.isArray(data.children)||data.children.length!==children.length||!children.every(c=>data.children.some(r=>r?.id===c.id&&r.name===c.name&&r.etfSymbol===c.etfSymbol&&r.memberCount===c.memberCount)))throw Error('invalid-node-path');
    if(p?.index!==page||!Number.isInteger(p.size)||p.size<1||p.size>20||p.total!==n.memberCount||data.members?.registered!==p.total||!Array.isArray(data.assets)||!Array.isArray(data.rows)||data.assets.length!==Math.min(p.size,Math.max(0,p.total-page*p.size))||data.rows.length!==data.assets.length)throw Error('invalid-node-page');
    const codes=new Set(data.assets.map(a=>a.symbol));
    if(codes.size!==data.assets.length||data.assets.some(a=>a.kind!=='stock'||typeof a.symbol!=='string')||new Set(data.rows.map(r=>r.symbol)).size!==codes.size||data.rows.some(r=>!codes.has(r.symbol)))throw Error('invalid-node-rows');
    return data;
  }
  function showList(select) {selectNode=select;$('seCatalog').hidden=false;renderList();readWatch();refresh();}
  function capture(){if(!$('seCatalog').hidden){listTop=$('scScroll').scrollTop;const id=document.activeElement?.dataset?.seNode;if(id)listFocus=id;}return {query:$('seSearch').value,expanded:[...expanded],listFocus,listTop};}
  function restore(saved){if(!saved)return;$('seSearch').value=saved.query;expanded=new Set(saved.expanded);listFocus=saved.listFocus;listTop=saved.listTop;}
  function restoreListFocus() {const target=Array.from($('seNodes').querySelectorAll('[data-se-node]')).find(b=>b.dataset.seNode===listFocus);(target||$('seSearch')).focus({preventScroll:true});$('scScroll').scrollTop=listTop;}
  function renderDetail(current,openNode,openChart,prepare) {
    const payload=current.payload,n=payload?.node||node(current.nodeId);if(!n)return;
    $('seNavigation').hidden=false;$('seBreadcrumb').replaceChildren();
    const list=button('미국 섹터·업종',()=>openNode(null));$('seBreadcrumb').append(list);
    const path=payload&&current.pathNodes?current.pathNodes:[node(n.parentId),n].filter(Boolean);
    for(const part of path){const b=button(`${part.etfSymbol||''} ${part.name}`,()=>openNode(part.id));b.disabled=!node(part.id);$('seBreadcrumb').append(el('span',' › '),b);}
    $('seEtf').hidden=!n.etfSymbol;
    $('scSectorTitle').textContent=`${n.name} · 등록 업종·표본`;
    $('scSectorBasis').textContent=payload?`기준 거래일 ${payload.asOf||'확인 불가'} · 저장 확인 ${clock(payload.checkedAt)}`:current.loading?'등록 종목의 저장 일봉 확인 중…':'등록 종목의 저장 자료를 확인하지 못했어요.';
    const registered=payload?.members?.registered??n.memberCount;
    $('scSectorMetrics').textContent=current.needsRefresh?'일봉을 갱신했어요. 참여도와 전체 결과는 재검색 필요':memberMetrics(payload,registered);
    $('scSectorGroups').replaceChildren();
    for(const child of payload?.children??catalog.nodes.filter(c=>c.parentId===n.id)){const li=el('li');const b=button(`${child.etfSymbol||''} ${child.name} · 등록 ${child.memberCount}개`,()=>openNode(child.id));b.dataset.seNode=child.id;b.disabled=!node(child.id);li.append(b);$('scSectorGroups').append(li);}
    if(!n.etfSymbol)return;
    const etf=payload?.etf;
    const focusedEtf=document.activeElement?.id==='seEtfChart'?'chart':document.activeElement?.dataset?.sePrepare;
    $('seEtfTitle').textContent=`${n.etfSymbol} · ${n.name} ETF`;
    $('seEtfStatus').textContent=payload?`${labels[etf?.dataStatus]||'일봉 상태 미확인'} · IWM ${labels[payload.benchmark?.dataStatus]||'비교 보류'} · 원천 조회 ${clock(etf?.fetchedAt)}`:current.loading?'ETF와 IWM 저장 일봉 확인 중…':'ETF와 IWM의 일봉 상태를 확인하지 못했어요.';
    const v=etf?.metricStatus==='ready'?etf.value:null;
    $('seEtfMetrics').textContent=`관찰 ${metricLabel(etf,payload)} · 5거래일 ${pct(v?.returnShort,'%',true)} · IWM 대비 ${pct(v?.relShort,'%p',true)} · 60봉 종가 고점 대비 ${pct(v?.drawdown)}`;
    $('seEtfActions').replaceChildren();
    if(etf?.dataStatus==='ready'&&(etf.frame||etf.reviewFrame)){const b=button('ETF 차트 보기',()=>openChart(etf));b.id='seEtfChart';$('seEtfActions').append(b);}
    for(const symbol of [n.etfSymbol,'IWM']){const b=button(`${symbol} 일봉 받기`,()=>prepare(symbol));b.dataset.sePrepare=symbol;b.disabled=current.loading||!payload;$('seEtfActions').append(b);}
    if(focusedEtf){const target=focusedEtf==='chart'?$('seEtfChart'):Array.from($('seEtfActions').querySelectorAll('button')).find(b=>b.dataset.sePrepare===focusedEtf);if(target&&!target.disabled)target.focus({preventScroll:true});else { $('scClose').focus({preventScroll:true});if(current.loading||!payload)current.focusAfterPrepare=focusedEtf;}}
    else if(current.focusAfterPrepare&&!current.loading&&payload){const target=Array.from($('seEtfActions').querySelectorAll('button')).find(b=>b.dataset.sePrepare===current.focusAfterPrepare);delete current.focusAfterPrepare;target?.focus({preventScroll:true});}
  }
  function pause(){clearTimeout(timer);timer=0;overviewTask?.abort();overviewTask=null;watchTask?.abort();watchTask=null;if(batchTask){batchTask.abort();batchTask=null;}}
  function start(){
    if(typeof serverMode==='undefined'||!serverMode||document.hidden)return;
    loadCatalog().then(()=>{window.SectorPanel?.pause();refresh();}).catch(()=>{
      if(unavailable){window.SectorPanel?.resume();return;}
      $('sectorQuick').textContent='목록 확인 필요';
      if(!document.hidden){clearTimeout(timer);timer=setTimeout(start,60000);}
    });
  }
  window.SectorExplorer=Object.freeze({loadCatalog,detail,node,request,showList,renderList,renderDetail,restoreListFocus,capture,restore,refresh,start,pause,get available(){return !!catalog;},get unavailable(){return unavailable;},get overview(){return overview;}});
  document.addEventListener('DOMContentLoaded',()=>{$('seSearch').oninput=renderList;$('seRefresh').onclick=()=>refresh(true);$('seWatchToggle').onclick=toggleWatch;start();});
  document.addEventListener('visibilitychange',()=>document.hidden?pause():start());window.addEventListener('pagehide',pause);window.addEventListener('pageshow',start);
})();
