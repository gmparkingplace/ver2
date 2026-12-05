'use strict';
/* 섹터 탐색 오프라인 회귀 검사.

results/dashboard/sector-explorer.js의 실제 파일을 vm에서 읽고, DOM·시계·fetch만
최소한으로 모의한다. 네트워크·브라우저·실제 원천·사용자 설정·앱 서버를 쓰지 않는다. */
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');

const SOURCE_PATH=path.join(__dirname,'..','results','dashboard','sector-explorer.js');
const SOURCE=fs.readFileSync(SOURCE_PATH,'utf8');
const SCHEMA='sector-explorer-v2';
const CATALOG_URL='/api/sector-explorer/v2/catalog';
const OVERVIEW_URL='/api/sector-explorer/v2/overview';
const WATCH_URL='/api/sector-watch/status';
const CHECKED_AT='2026-12-02T01:05:04Z';

/* 실제 광역 섹터 11개 코드·한글명. 구성종목·가격은 싣지 않는다. */
const SECTOR_DEFS=[
  ['XLK','기술'],['XLF','금융'],['XLV','헬스케어'],['XLY','경기소비재'],
  ['XLP','필수소비재'],['XLE','에너지'],['XLI','산업재'],['XLB','소재'],
  ['XLRE','부동산'],['XLU','유틸리티'],['XLC','커뮤니케이션'],
].map(([symbol,name])=>({symbol,name,id:`sector-${symbol.toLowerCase()}`}));
const INDUSTRY={id:'industry-us-aerospace-defense',parentId:'sector-xli',symbol:'ITA',
  name:'항공우주·방산',aliases:['항공우주','방산'],memberCount:0};
const WATCH_OFF={enabled:false,status:'off',available:true,completed:0,total:0,asOf:null,
  checkedAt:CHECKED_AT,nextCheckAt:null,lastAttemptAt:null,lastSuccessAt:null,reason:null};

function makeCatalog(revision,suffix=''){
  return {
    schema:SCHEMA,mode:'catalog',catalogRevision:revision,benchmarkSymbol:'IWM',
    updatedAt:'2026-12-02',
    nodes:[
      ...SECTOR_DEFS.map((sector,index)=>({
        id:sector.id,kind:'sector',parentId:null,name:sector.name+suffix,
        etfSymbol:sector.symbol,aliases:[sector.symbol,sector.name],memberCount:index+1,
      })),
      {id:INDUSTRY.id,kind:'industry',parentId:INDUSTRY.parentId,
        name:INDUSTRY.name+suffix,etfSymbol:INDUSTRY.symbol,
        aliases:[...INDUSTRY.aliases],memberCount:INDUSTRY.memberCount},
    ],
  };
}

function makeOverview(revision,{snapshot='snap-A',ready=false,mutateSectors}={}){
  const row=(item,index)=>({
    id:item.id,symbol:item.symbol,
    dataStatus:ready?'ready':'missing',metricStatus:ready?'ready':'missing',
    value:ready?{state:'neutral',returnShort:(index+1)/100,relShort:(index+1)/1000,drawdown:.05}:null,
  });
  const data={
    schema:SCHEMA,mode:'overview',catalogRevision:revision,snapshotRevision:snapshot,
    benchmark:{symbol:'IWM',dataStatus:ready?'ready':'missing'},
    asOf:'2026-12-02',checkedAt:CHECKED_AT,
    sectors:SECTOR_DEFS.map(row),
    industryEtfs:[row({id:INDUSTRY.id,symbol:INDUSTRY.symbol},0)],
  };
  if(mutateSectors)data.sectors=mutateSectors(data.sectors);
  return data;
}

function jsonResponse(payload){
  return {ok:true,status:200,headers:{get:()=>null},json:()=>Promise.resolve(payload)};
}

/* json()만 영원히 대기하는 응답. fetch와 json은 취소 신호를 일부러 무시한다. */
function pendingJson(){
  let settle;
  const promise=new Promise(resolve=>{settle=resolve;});
  const pending={
    started:false,
    response:{ok:true,status:200,headers:{get:()=>null},json:()=>{pending.started=true;return promise;}},
    resolve:value=>settle(value),
  };
  return pending;
}

function createElement(tag){
  const node={
    tagName:String(tag).toUpperCase(),id:'',className:'',textContent:'',value:'',type:'',
    hidden:false,disabled:false,scrollTop:0,dataset:{},attrs:Object.create(null),children:[],
    append(...items){node.children.push(...items);},
    replaceChildren(...items){node.children=items;},
    setAttribute(name,value){node.attrs[name]=String(value);},
    getAttribute(name){return Object.hasOwn(node.attrs,name)?node.attrs[name]:null;},
    removeAttribute(name){delete node.attrs[name];},
    focus(){node.focused=true;},
    querySelector(){return null;},
    querySelectorAll(){return [];},
    addEventListener(){},
  };
  node.onclick=null;
  return node;
}

function createDocument(){
  const nodes=new Map(),listeners=new Map();
  const document={
    hidden:false,activeElement:null,
    getElementById(id){
      let node=nodes.get(id);
      if(!node){node=createElement('div');node.id=id;nodes.set(id,node);}
      return node;
    },
    createElement,
    addEventListener(type,listener){
      const list=listeners.get(type)||[];
      list.push(listener);listeners.set(type,list);
    },
    removeEventListener(type,listener){
      const list=listeners.get(type)||[],index=list.indexOf(listener);
      if(index>=0)list.splice(index,1);
    },
    dispatchEvent(event){
      for(const listener of listeners.get(event.type)||[])listener(event);
      return true;
    },
  };
  document.dispatch=type=>document.dispatchEvent({type,target:document,currentTarget:document});
  return document;
}

/* 실제 파일을 로드하는 최소 실행 환경. 시간은 Date.now만 바꾸고 타이머는 실제 것을 쓴다. */
const cleanups=[];
function createHarness(){
  const document=createDocument();
  document.getElementById('seCatalog').hidden=true;
  const clock={now:Date.parse(CHECKED_AT)};
  const windowListeners=new Map();
  const notifications=[];
  const windowObject={
    addEventListener(type,listener){
      const list=windowListeners.get(type)||[];
      list.push(listener);windowListeners.set(type,list);
    },
  };
  const panel={
    overviewChanged(data){
      notifications.push({
        data,
        catalogName:windowObject.SectorExplorer.node('sector-xlk').name,
        liveSnapshot:windowObject.SectorExplorer.overview?.snapshotRevision,
      });
    }};
  windowObject.ScreenerPanel=panel;
  const sectorPanel={pauses:0,resumes:0,
    pause(){sectorPanel.pauses++;},
    resume(){sectorPanel.resumes++;}};
  windowObject.SectorPanel=sectorPanel;

  const calls={catalog:0,overview:0,watch:0,other:0};
  const responders={
    catalog:()=>jsonResponse(makeCatalog('rev-A')),
    overview:()=>jsonResponse(makeOverview('rev-A')),
    watch:()=>jsonResponse(WATCH_OFF),
  };
  const harness={
    document,clock,window:windowObject,panel,sectorPanel,notifications,calls,responders,
    SectorExplorer:null,
    fetch(url){
      if(url===CATALOG_URL){calls.catalog++;return responders.catalog();}
      if(url===OVERVIEW_URL){calls.overview++;return responders.overview();}
      if(url===WATCH_URL){calls.watch++;return responders.watch();}
      calls.other++;return jsonResponse({});
    },
  };
  const sandbox={
    console,document,window:windowObject,
    setTimeout,clearTimeout,AbortController,
    serverMode:true,
    fmtClock:value=>value?`시각 ${value}`:'—',
    Date:{parse:Date.parse,now:()=>clock.now},
    fetch:(url,options)=>harness.fetch(url,options),
  };
  vm.createContext(sandbox);
  vm.runInContext(SOURCE,sandbox,{filename:SOURCE_PATH});
  harness.SectorExplorer=windowObject.SectorExplorer;
  assert.ok(harness.SectorExplorer,'sector-explorer.js는 window.SectorExplorer를 노출해야 함');
  cleanups.push(()=>harness.SectorExplorer?.pause());
  return harness;
}

const tick=()=>new Promise(resolve=>setImmediate(resolve));
async function waitFor(predicate,label){
  const deadline=Date.now()+2000;
  while(!predicate()&&Date.now()<deadline)await tick();
  if(!predicate())throw new Error('대기 시간 초과: '+label);
}
/* 시간 제한은 실제 타이머가 필요하므로 호스트 시계로 여유 있게 기다린다. */
async function waitReal(predicate,timeoutMs,label){
  const deadline=Date.now()+timeoutMs;
  while(!predicate()&&Date.now()<deadline)await new Promise(resolve=>setTimeout(resolve,5));
  if(!predicate())throw new Error('대기 시간 초과: '+label);
}
/* 회귀가 대기를 끝내지 못해도 시험이 영원히 멈추지 않게 한다. */
async function withDeadline(promise,timeoutMs,label){
  let timer;
  const expired=new Promise((_,reject)=>{
    timer=setTimeout(()=>reject(new Error('대기 시간 초과: '+label)),timeoutMs);
  });
  try{return await Promise.race([promise,expired]);}
  finally{clearTimeout(timer);}
}

/* 1. 개요가 알린 개정과 늦은 카탈로그 응답의 원자성, 취소 뒤 이전 상태 유지. */
async function testOverviewCatalogAtomicity(){
  const h=createHarness();
  const S=h.SectorExplorer;
  h.responders.catalog=()=>jsonResponse(makeCatalog('rev-A'));
  h.responders.overview=()=>jsonResponse(makeOverview('rev-A'));

  const loaded=await S.loadCatalog();
  assert.equal(loaded.catalogRevision,'rev-A');
  assert.equal(loaded.nodes.filter(n=>n.kind==='sector').length,11,'광역 섹터는 11개');
  assert.deepEqual(loaded.nodes.filter(n=>n.kind==='sector').map(n=>n.etfSymbol),
    SECTOR_DEFS.map(n=>n.symbol),'카탈로그 A는 실제 11개 심볼을 순서대로 싣는다');
  assert.equal(S.node('industry-us-aerospace-defense').etfSymbol,'ITA');

  await S.refresh(true);
  await tick();
  assert.equal(S.overview.snapshotRevision,'snap-A');
  assert.equal(h.document.getElementById('sectorQuick').textContent,'확인 0/11');
  assert.equal(h.notifications.length,1,'최초 개요 A 적용은 한 번만 통지');
  assert.equal(h.notifications[0].liveSnapshot,'snap-A');

  /* 개요 B가 카탈로그 개정을 알리지만 카탈로그 B의 json()이 멈춘 상태에서 탭을 숨긴다. */
  const pendingCatalog=pendingJson();
  h.responders.overview=()=>jsonResponse(makeOverview('rev-B',{snapshot:'snap-B',ready:true}));
  h.responders.catalog=()=>pendingCatalog.response;
  const settling=S.refresh(true);
  await waitFor(()=>h.calls.catalog===2,'개정 카탈로그 B 요청');
  await waitFor(()=>pendingCatalog.started,'카탈로그 B 본문 json 대기');
  assert.equal(h.calls.overview,2,'개요 B 요청은 시작됨');
  assert.equal(S.overview.snapshotRevision,'snap-A','카탈로그 B 본문 전에는 개요도 A');
  h.document.hidden=true;
  h.document.dispatch('visibilitychange');
  await withDeadline(settling,2000,'숨김 취소 뒤 refresh 종료');
  await tick();
  assert.equal(S.node('sector-xlk').name,'기술','취소 뒤 카탈로그는 A');
  assert.equal(S.overview.snapshotRevision,'snap-A','취소 뒤 개요는 A');
  assert.equal(h.document.getElementById('sectorQuick').textContent,'확인 0/11');
  assert.equal(h.notifications.length,1,'취소는 화면 갱신을 통지하지 않음');
  assert.equal(h.document.getElementById('seBasis').textContent,'','목록 다시 그리기도 없음');

  /* 취소 신호를 무시한 카탈로그 B가 늦게 정상화돼도 적용되지 않는다. */
  pendingCatalog.resolve(makeCatalog('rev-B',' 개정'));
  await tick();await tick();await tick();
  assert.equal(S.node('sector-xlk').name,'기술','늦은 카탈로그 B는 적용되지 않음');
  assert.equal(S.overview.snapshotRevision,'snap-A','늦은 응답은 개요도 바꾸지 않음');
  assert.equal(h.notifications.length,1);
  assert.equal(h.calls.catalog,2,'늦은 응답은 추가 요청을 만들지 않음');

  /* 일치하지 않는 카탈로그/개요 C: 카탈로그 C는 유효하지만 개요 C의 11행이 어긋난다. */
  h.document.hidden=false;
  h.responders.catalog=()=>jsonResponse(makeCatalog('rev-C',' C'));
  h.responders.overview=()=>jsonResponse(makeOverview('rev-C',{
    snapshot:'snap-C',
    mutateSectors:rows=>rows.map((row,index)=>({...row,symbol:SECTOR_DEFS[(index+1)%SECTOR_DEFS.length].symbol})),
  }));
  await S.refresh(true);
  await tick();
  assert.equal(h.calls.catalog,3,'개정 C에 맞는 카탈로그를 실제로 받음');
  assert.equal(S.node('sector-xlk').name,'기술','불일치 카탈로그 C는 적용되지 않음');
  assert.equal(S.overview.snapshotRevision,'snap-A','불일치 개요 C도 적용되지 않음');
  assert.equal(h.document.getElementById('sectorQuick').textContent,'확인 0/11');
  assert.equal(h.notifications.length,1,'불일치 C는 통지하지 않음');

  /* 잘린 개요: 10행만 온 경우와 11행이 모두 다른 경우 모두 한쪽만 바꾸지 않는다. */
  h.responders.overview=()=>jsonResponse(makeOverview('rev-A',{
    snapshot:'snap-truncated',mutateSectors:rows=>rows.slice(0,10),
  }));
  await S.refresh(true);
  await tick();
  assert.equal(h.calls.catalog,3,'개정 번호가 같으면 카탈로그를 다시 받지 않음');
  assert.equal(S.node('sector-xlk').name,'기술');
  assert.equal(S.overview.snapshotRevision,'snap-A','잘린 개요는 개요를 바꾸지 않음');
  assert.equal(h.notifications.length,1);

  h.responders.overview=()=>jsonResponse(makeOverview('rev-A',{
    snapshot:'snap-mismatch',
    mutateSectors:rows=>rows.map((row,index)=>({...row,id:`sector-extinct-${index}`,symbol:`ZZ${index}`})),
  }));
  await S.refresh(true);
  await tick();
  assert.equal(S.node('sector-xlk').name,'기술');
  assert.equal(S.overview.snapshotRevision,'snap-A','11행이 모두 다른 개요도 개요를 바꾸지 않음');
  assert.equal(h.notifications.length,1);

  /* 다시 보이면 정상 개요 B와 카탈로그 B가 함께 적용된다. */
  h.responders.catalog=()=>jsonResponse(makeCatalog('rev-B',' 개정'));
  h.responders.overview=()=>jsonResponse(makeOverview('rev-B',{snapshot:'snap-B',ready:true}));
  h.document.hidden=false;
  h.clock.now+=61000;
  h.document.dispatch('visibilitychange');
  await waitFor(()=>h.notifications.length===2,'정상 개정 B 적용');
  await tick();
  assert.equal(h.document.hidden,false);
  assert.equal(S.node('sector-xlk').name,'기술 개정','카탈로그 B 적용');
  assert.equal(h.calls.catalog,4,'정상 개정 B는 카탈로그를 한 번 더 받아 함께 적용');
  assert.equal(S.overview.snapshotRevision,'snap-B','개요 B 적용');
  assert.equal(h.document.getElementById('sectorQuick').textContent,'확인 11/11');
  assert.equal(h.notifications.length,2,'정상 적용은 한 번만 통지');
  assert.equal(h.notifications[1].catalogName,'기술 개정','통지 시점에 카탈로그 B가 이미 적용됨');
  assert.equal(h.notifications[1].liveSnapshot,'snap-B','통지 시점에 개요 B도 이미 적용됨');
  assert.equal(h.sectorPanel.pauses,1,'다시 보인 시작 경로에서 이전 섹터 패널을 멈춤');

  S.pause();
  await tick();
}

/* 2. request는 본문 json()이 멈춰도 시간 제한·외부 abort로 끝나고 늦은 응답을 적용하지 않는다. */
async function testRequestLifetime(){
  const h=createHarness();
  const S=h.SectorExplorer;

  /* 짧은 시간 제한이 fetch/json의 취소 무시와 무관하게 대기를 끝낸다. */
  let releaseLate;
  h.responders.overview=()=>({
    ok:true,status:200,headers:{get:()=>null},
    json:()=>new Promise(resolve=>{releaseLate=resolve;}),
  });
  let applied=null,settled=false;
  const timeoutAttempt=S.request(OVERVIEW_URL,{timeout:40}).then(
    value=>{applied=value;settled=true;return value;},
    error=>{settled=true;return error;});
  await waitReal(()=>settled,1000,'시간 제한');
  assert.equal(settled,true,'시간 제한이 멈춘 본문 대기를 끝냄');
  const timeoutError=await withDeadline(timeoutAttempt,2000,'시간 제한 응답 정리');
  assert.equal(timeoutError.name,'AbortError');
  assert.equal(timeoutError.message,'request-cancelled');
  assert.equal(applied,null,'시간 제한 뒤에는 값이 적용되지 않음');
  releaseLate({late:true});
  await tick();await tick();
  assert.equal(applied,null,'늦게 정상화된 본문도 적용되지 않음');

  /* 제한 뒤 다음 요청은 정상이다. */
  h.responders.overview=()=>jsonResponse({recovered:true});
  assert.deepEqual(await withDeadline(S.request(OVERVIEW_URL,{timeout:200}),2000,'제한 뒤 다음 요청'),{recovered:true});

  /* 명시적 외부 abort도 같은 계약을 따른다. */
  const external=new AbortController();
  let releaseExternal;
  h.responders.overview=()=>({
    ok:true,status:200,headers:{get:()=>null},
    json:()=>new Promise(resolve=>{releaseExternal=resolve;}),
  });
  let lateApplied=null;
  const externalAttempt=S.request(OVERVIEW_URL,{signal:external.signal,timeout:18000}).then(
    value=>{lateApplied=value;return value;},
    error=>error);
  await tick();
  assert.equal(typeof releaseExternal,'function','외부 abort 전에 본문 json 대기');
  external.abort();
  const abortError=await withDeadline(externalAttempt,2000,'외부 abort 종료');
  assert.equal(abortError.name,'AbortError');
  assert.equal(abortError.message,'request-cancelled');
  releaseExternal({late:true});
  await tick();await tick();
  assert.equal(lateApplied,null,'외부 abort 뒤 늦은 본문은 적용되지 않음');

  /* 잘린 JSON은 그 요청만 실패하고 다음 요청을 막지 않는다. */
  h.responders.overview=()=>({
    ok:true,status:200,headers:{get:()=>null},
    json:()=>Promise.reject(new SyntaxError('Unexpected end of JSON input')),
  });
  await assert.rejects(withDeadline(S.request(OVERVIEW_URL),2000,'잘린 JSON'),error=>{
    assert.equal(error.name,'SyntaxError');
    return true;
  });
  h.responders.overview=()=>jsonResponse({afterTruncated:true});
  assert.deepEqual(await withDeadline(S.request(OVERVIEW_URL),2000,'잘린 JSON 뒤 다음 요청'),
    {afterTruncated:true},'잘린 JSON 뒤 다음 요청 가능');
}

/* 3. 요약이 없을 때 평가 수 미확인과 사유, ITA의 실제 0, 정상 요약의 pairedEvaluated. */
async function testRenderDetailSummaries(){
  const h=createHarness();
  const S=h.SectorExplorer;
  await S.loadCatalog();
  const xli=S.node('sector-xli'),ita=S.node('industry-us-aerospace-defense');

  const basePayload=node=>({
    schema:SCHEMA,mode:'node',catalogRevision:'rev-A',snapshotRevision:'snap-A',
    asOf:'2026-12-02',checkedAt:CHECKED_AT,source:'yfinance',
    node:{id:node.id,parentId:node.parentId,kind:node.kind,name:node.name,etfSymbol:node.etfSymbol},
    path:[],benchmark:{symbol:'IWM',dataStatus:'missing'},
    etf:{symbol:node.etfSymbol,dataStatus:'missing',metricStatus:'unavailable'},
    children:[],assets:[],rows:[],page:{index:0,size:20,total:0},
  });
  const render=(payload,node,pathNodes)=>{
    S.renderDetail({nodeId:node.id,payload,pathNodes,loading:false,needsRefresh:false},
      ()=>{},()=>{},()=>{});
    return h.document.getElementById('scSectorMetrics').textContent;
  };

  /* 요약이 없으면 등록 수에 남은 수치가 있어도 평가 수로 쓰지 않는다. */
  const tooLarge=render({...basePayload(xli),
    members:{registered:120,evaluated:120},bundle:null,
    bundleReason:'bundle-input-too-large'},xli,[xli]);
  assert.match(tooLarge,/등록 종목 120개/);
  assert.match(tooLarge,/평가 수 미확인/);
  assert.match(tooLarge,/전체 표본이 계산 한도를 넘어 참여도는 표시하지 않아요\./);
  assert.doesNotMatch(tooLarge,/평가 \d+개/,'요약 없는 한도 초과는 평가 수를 만들지 않음');

  const notInstalled=render({...basePayload(xli),
    members:{registered:7,evaluated:7},bundle:null,
    engineReason:'engine-not-installed'},xli,[xli]);
  assert.match(notInstalled,/등록 종목 7개/);
  assert.match(notInstalled,/평가 수 미확인/);
  assert.match(notInstalled,/Rust 계산기 미설치로 참여도를 계산하지 못했어요\./);
  assert.doesNotMatch(notInstalled,/평가 \d+개/,'계산기 미설치는 평가 수를 만들지 않음');
  assert.doesNotMatch(notInstalled,/전체 표본이 계산 한도를 넘어/);

  const itaText=render({...basePayload(ita),
    members:{registered:0,evaluated:0},bundle:null},ita,[xli,ita]);
  assert.match(itaText,/등록 종목 0개/);
  assert.match(itaText,/평가 0개/,'ITA의 실제 0은 미확인이 아니라 0으로 표시');
  assert.doesNotMatch(itaText,/평가 수 미확인/);
  assert.doesNotMatch(itaText,/계산 한도를 넘어|Rust 계산기 미설치/);

  const paired=render({...basePayload(xli),
    members:{registered:40,evaluated:36,breadth:.5,breadthChange:.1,spread:.75},
    bundle:{summary:{evaluated:36,pairedEvaluated:34}}},xli,[xli]);
  assert.match(paired,/등록 종목 40개/);
  assert.match(paired,/평가 36개/);
  assert.match(paired,/참여율 50\.00%/);
  assert.match(paired,/5거래일 변화 \+10\.00%p/);
  assert.match(paired,/\(같은 종목 34개\)/,'정상 요약의 pairedEvaluated 표시');
  assert.match(paired,/업종 확산 75\.00%/);
}

(async()=>{
  await testOverviewCatalogAtomicity();
  console.log('통과: 개요·카탈로그 개정의 원자 적용, 숨김 취소와 늦은 응답 격리');
  await testRequestLifetime();
  console.log('통과: 요청 시간 제한·외부 abort·잘린 JSON 뒤 다음 요청');
  await testRenderDetailSummaries();
  console.log('통과: 상세 요약의 평가 수 미확인·사유, ITA 0, pairedEvaluated');
})().catch(error=>{console.error(error);process.exitCode=1;}).finally(()=>{
  /* 실패해도 60초 갱신 타이머가 프로세스를 붙잡지 않게 한다. */
  for(const cleanup of cleanups)cleanup();
});
