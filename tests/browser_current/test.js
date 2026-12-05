/* Current UI only: desktop only; one Firefox session, one real Python mailbox, sequential scenarios. */
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const net = require('node:net');
const zlib = require('node:zlib');
const {sameProfile,sameSnapshot,sameComputedModel,samePatternSnapshot} = require('./snapshot-check');
const {spawn, spawnSync} = require('node:child_process');
const ROOT = path.resolve(__dirname, '../..');
const LOGS = path.join(__dirname, 'logs');
const SHOTS = path.join(__dirname, 'shots');
const PY = process.env.PYTHON || path.join(ROOT,'.venv/bin/python');
const PORT = Number(process.env.MOCK_PORT || 9444);
const WDPORT = Number(process.env.WD_PORT || 4449);
const URL = `http://127.0.0.1:${PORT}`;
const DRIVER = process.env.GECKODRIVER || 'geckodriver';
const FIREFOX = process.env.FIREFOX || 'firefox';
const deadline = Date.now() + Number(process.env.RUN_TIMEOUT_MS || 300000);
const owned = [];
let session, driver, server, stopping = false, cleanupDeadline;
const evidence = [];
fs.mkdirSync(LOGS, {recursive:true});
fs.mkdirSync(SHOTS, {recursive:true});
const pause = ms => new Promise(r => setTimeout(r, ms));
function remaining() { if(cleanupDeadline) {const n=cleanupDeadline-Date.now();assert(n>0,'cleanup timeout');return n;} assert(!stopping, 'run cancelled'); const n=deadline-Date.now(); assert(n>0, 'run timeout'); return n; }
function scrub(text) { return String(text).replace(/((?:authorization|api[_-]?key|access[_-]?token|secret|password)\s*[:=]\s*)[^\s,]+/gi, '$1[redacted]').replace(/Bearer\s+\S+/gi, 'Bearer [redacted]'); }
async function request(base, route, method='GET', body, timeout=15000) {
  const response = await fetch(base+route, {method, headers:{'Content-Type':'application/json'}, body:body===undefined?undefined:JSON.stringify(body), signal:AbortSignal.timeout(Math.min(timeout, remaining()))});
  const data = await response.json();
  assert(response.ok, `${method} ${route}: ${response.status} ${JSON.stringify(data).slice(0,300)}`);
  return data;
}
const wd = (route, method='GET', body) => request(`http://127.0.0.1:${WDPORT}`, route, method, body, 35000);
const cmd = (route, method='GET', body) => wd(`/session/${session}${route}`, method, body);
async function ev(expression) {
  return (await cmd('/execute/sync', 'POST', {script:'return window.eval(arguments[0]);', args:[expression]})).value;
}
async function until(fn, description, ms=15000) {
  const end = Date.now()+Math.min(ms, remaining());
  let last;
  do { remaining(); last=await fn(); if(last) return last; await pause(100); } while(Date.now()<end);
  throw new Error(`timeout: ${description}; last=${JSON.stringify(last)}`);
}
async function portOpen(port) {
  return new Promise(resolve => { const s=net.connect(port,'127.0.0.1'); s.setTimeout(500); s.once('connect',()=>{s.destroy();resolve(true);}); s.once('error',()=>resolve(false)); s.once('timeout',()=>{s.destroy();resolve(true);}); });
}
function launch(exe, args, name) {
  const p=spawn(exe,args,{cwd:ROOT,stdio:['ignore','pipe','pipe']}); owned.push(p);
  const log=path.join(LOGS,name+'.log'); fs.writeFileSync(log,'');
  // Only fixed fixture logs and sanitized Firefox diagnostics are retained.
  for(const stream of [p.stdout,p.stderr]) stream.on('data',d=>fs.appendFileSync(log,scrub(d)));
  p.on('error',e=>{p.launchError=e;}); return p;
}
async function cli(args, timeout=55000) {
  const target = ['tabs','patterns','events','monitor','vp'].includes(args[0]) ? [] : ['--tab', await ev('window.__controlTab')];
  const p=spawn(PY,[path.join(ROOT,'skills/chart-assistant/scripts/chartctl.py'),'--url',URL,...target,...args], {cwd:ROOT,timeout:Math.min(timeout,remaining())});
  owned.push(p); let out='',err='';
  p.stdout.on('data',d=>out+=d); p.stderr.on('data',d=>err+=d);
  return await new Promise((resolve,reject)=>{p.on('error',reject);p.on('close',(code,signal)=>{let data;try{data=JSON.parse(out);}catch{} resolve({code,signal,data,error:scrub(err)});});});
}
function done(r) { assert.equal(r.code,0,r.error || JSON.stringify(r.data)); assert.equal(r.data.status,'done'); assert(r.data.result); return r.data.result; }
async function inspect() { return done(await cli(['inspect'])); }
async function view(symbol='005930.KS', period='3M', asof='2026-08-20', tf='D') {
  return done(await cli(['view','--symbol',symbol,'--tf',tf,'--period',period,'--as-of',asof]));
}
const config = body => request(URL,'/api/test/config','POST',body);
const trace = () => request(URL,'/api/test/state');
async function checkErrors() {
  assert.deepEqual(await ev('[window.__jsErrors,window.__jsRejections]'),[[],[]]);
}
async function clickElement(selector) {
  const element=(await cmd('/element','POST',{using:'css selector',value:selector})).value;
  await cmd(`/element/${element['element-6066-11e4-a52e-4f735466cecf']}/click`,'POST',{});
}
async function pressEscape() {
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE00C'},{type:'keyUp',value:'\uE00C'}]}]});
  await cmd('/actions','DELETE');
}
async function closeWorkspaceDialog(escape=false) {
  const id=await ev('document.querySelector("dialog.workspaceDialog[open]")?.id || null');
  if(!id)return;
  if(escape) {
    await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE00C'},{type:'keyUp',value:'\uE00C'}]}]});
    await cmd('/actions','DELETE');
  } else await clickElement('#'+id+' .dialogHead button');
  await until(()=>ev(`!document.getElementById(${JSON.stringify(id)}).open`),'workspace dialog closed');
}
async function openWorkspaceDialog(id) {
  if(await ev(`document.getElementById(${JSON.stringify(id)}).open`))return;
  await closeWorkspaceDialog();
  await clickElement(id==='settingsDialog'?'#openSettings':'#openAnalysis');
  await until(()=>ev(`document.getElementById(${JSON.stringify(id)}).open`),'workspace dialog opened');
}
async function reveal(id) {
  const dialog=await ev(`document.getElementById(${JSON.stringify(id)}).closest('dialog.workspaceDialog')?.id || null`);
  if(dialog)await openWorkspaceDialog(dialog);else await closeWorkspaceDialog();
  await ev(`(()=>{const el=document.getElementById(${JSON.stringify(id)});for(let p=el.parentElement;p;p=p.parentElement)if(p.tagName==='DETAILS')p.open=true;el.scrollIntoView({block:'center'});})()`);
}
async function clickControl(id) {
  await reveal(id);await clickElement('#'+id);await closeWorkspaceDialog();
}
async function captureSection(id,name) {
  await reveal(id);await pause(200);
  assert(await ev(`document.getElementById(${JSON.stringify(id)}).getBoundingClientRect().height>0`),'capture target is visible: '+id);
  await screenshot(name);await closeWorkspaceDialog();
}
async function navigate({waitForLive=true,liveFixture=false,basisFixture=false} = {}) {
  if(await ev('Boolean(window.__CF)').catch(()=>false)) await checkErrors();
  await ev('if(window.__CF) S.autoRef=false;void 0');
  const handles = (await cmd('/window/handles')).value;
  const query = [liveFixture?'liveFixture=1':null,basisFixture?'basisFixture=1':null].filter(Boolean).join('&');
  const opened = (await cmd('/execute/sync','POST',{
    script:'const [url]=arguments;const win=window.open(url,"_blank","width=1280,height=900");return Boolean(win);',
    args:[URL + '/chart-first.html'+(query?'?'+query:'')]
  })).value;
  assert.equal(opened, true, 'popup chart window failed');
  await until(async () => {
    const now = (await cmd('/window/handles')).value;
    return now.length === handles.length + 1;
  }, 'chart popup handles');
  const after = (await cmd('/window/handles')).value;
  const next = after.find(h => !handles.includes(h));
  assert(next, 'missing popup handle');
  // Dispose earlier pages so their timers/mailboxes cannot issue background requests.
  for(const handle of handles) {
    await cmd('/window','POST',{handle});
    await cmd('/window','DELETE');
  }
  await cmd('/window','POST', {handle: next});
  assert.equal((await cmd('/window/handles')).value.length,1,'one chart window');
  await cmd('/window/rect','POST',{width:1280,height:900});
  if(!waitForLive) {
    await until(()=>ev('Boolean(window.__CF && window.WorkspaceUI && serverMode && S.refreshing)'),'최초 조회 대기 화면',15000);
    await until(()=>ev('document.fonts.status === "loaded"'),'글꼴 로딩 완료');
    return;
  }
  await until(()=>ev('Boolean(window.__CF && window.WorkspaceUI && serverMode && !S.refreshing && S.sourceKind === "live")'),'chart fixture loaded',30000);
  await until(()=>ev('document.fonts.status === "loaded" && chart.options().layout.fontFamily.includes("Pretendard")'),'workspace font layout settled');
  await until(async()=>{const r=await cli(['tabs']);return r.code===0 && r.data.tabs.some(t=>t.snapshot?.sourceKind==='live');},'mailbox registration');
}

function stable(s) { return {symbol:s.symbol,timeframe:s.timeframe,selectedAsOf:s.selectedAsOf,observation:s.observation,volumeProfile:s.volumeProfile}; }
async function screen() {
  return ev('({symbol:S.symbol,timeframe:S.tf,period:S.preset,selectedAsOf:S.selectedAsOf,observation:currentObs()?.model,basisText:document.getElementById("basisLine").textContent,volumeProfile:VolumeProfile.build(frameOf(curSym()).candles,asOfIdx()),visibleRange:__CF.visible(),entry:entryEvaluation(currentObs())})');
}
function validProfile(s) { const v=s.volumeProfile; assert(v && v.count>=10 && v.total>0 && v.bins.length===12); assert(v.bins.every(b=>Number.isFinite(b.low)&&Number.isFinite(b.high)&&Number.isFinite(b.volume)&&Number.isFinite(b.share))); }
function invertedFinal(s, expected) { assert.equal(s.symbol,'AAPL'); assert.deepEqual(s.candles,expected.candles); assert.equal(s.observation.observationAsOf,'2026-09-07'); assert(s.evidence.some(e=>e.observedRaw===expected.candles.at(-1).close), 'second ticker close absent from observation evidence'); }
async function inversion(expected, mutant=false) {
  await config({holdSymbol:'005930.KS'});
  await ev('window.__firstDone=false;window.__first=requestNewTicker("005930.KS").finally(()=>window.__firstDone=true);void 0');
  await until(async()=> (await trace()).events.some(e=>e.kind==='received'&&e.symbol==='005930.KS'),'first request received');
  assert.equal(await ev('window.__firstDone'),false);
  await ev('window.__secondDone=false;window.__second=requestNewTicker("AAPL").finally(()=>window.__secondDone=true);void 0');
  await until(()=>ev('window.__secondDone && S.symbol === "AAPL" && !S.refreshing'),'second response applied');
  const beforeRelease=await trace();
  assert(beforeRelease.events.some(e=>e.kind==='delivered'&&e.symbol==='AAPL'));
  assert(!beforeRelease.events.some(e=>e.kind==='delivered'&&e.symbol==='005930.KS'));
  await config({release:true});
  await until(()=>ev('window.__firstDone && !S.refreshing'),'late first response complete');
  const state=await ev('({symbol:S.symbol,candles:__CF.frameNow().candles,observation:currentObs().model,evidence:currentObs().model.evidence})');
  if(mutant) assert.throws(()=>invertedFinal(state,expected), 'checker must reject removed stale guard');
  else invertedFinal(state,expected);
  evidence.push({scenario:mutant?'stale guard negative control':'response inversion',events:(await trace()).events});
}
async function pointer(actions) {
  await cmd('/actions','POST',{actions:[{type:'pointer',id:'mouse',parameters:{pointerType:'mouse'},actions}]});
  await cmd('/actions','DELETE');
}
async function tableMatches(snapshot) {
  validProfile(snapshot);
  const actual=await ev('Array.from(document.querySelectorAll("#volumeProfileRows tr"),tr=>Array.from(tr.cells,c=>c.textContent.trim()))');
  const kr=/\.(KS|KQ)$/.test(snapshot.symbol);
  const price=n=>(kr?'':'$')+Number(n).toLocaleString('ko-KR',{maximumFractionDigits:kr?0:2})+(kr?'원':'');
  const expected=snapshot.volumeProfile.bins.slice().reverse().map(b=>[price(b.low)+' ~ '+price(b.high)+(b.peak?' · 거래 집중':''),(b.share*100).toFixed(1)+'%',b.volume.toLocaleString('ko-KR')]);
  assert.equal(actual.length,expected.length);
  assert.deepEqual(actual,expected);
}
async function scenarios() {
  let fixtures=await request(URL,'/api/test/fixtures');
  await config({reset:true}); await inversion(fixtures.AAPL);
  await config({reset:true,disableStaleGuard:true}); await navigate(); await config({reset:true,disableStaleGuard:true});
  await inversion(fixtures.AAPL,true);
  await config({reset:true}); await navigate();
  console.log('PASS response inversion and removed-guard negative control');
  await config({reset:true,holdSymbol:'005930.KS'});
  await ev('window.__lateDaily=false;refreshLive({reason:"manual"}).finally(()=>window.__lateDaily=true);void 0');
  await until(async()=> (await trace()).events.some(e=>e.kind==='received'&&e.symbol==='005930.KS'),'held daily request');
  await config({holdSymbol:null});
  await ev('setTF("W");refreshLive({reason:"manual"});void 0');
  await until(()=>ev('S.tf==="W"&&!S.refreshing'),'weekly response before daily');
  const weeklyBefore=await screen();
  await config({release:true});await until(()=>ev('__lateDaily'),'late daily released');
  assert.equal((await screen()).timeframe,'W');
  sameSnapshot(stable(await screen()),stable(weeklyBefore));
  evidence.push({scenario:'timeframe response inversion',timeframe:'W',entry:(await screen()).entry});

  const tabs=await cli(['tabs']); assert.equal(tabs.code,0); assert.equal(tabs.data.tabs.filter(t=>t.snapshot?.sourceKind==='live').length>=1,true);
  for(const [period,from] of [['1M','2026-08-07'],['3M','2026-06-08']]) {
    const result=await view('005930.KS',period);
    assert.equal(result.symbol,'005930.KS');assert.equal(result.timeframe,'D');assert.equal(result.period,period);
    assert.equal(result.selectedAsOf,'2026-08-20'); assert.equal(result.observation.observationAsOf,'2026-08-20');
    assert.deepEqual(result.visibleRange,{from,to:'2026-09-07'});
    const actual=await screen(); sameSnapshot(stable(result),stable(actual));assert.deepEqual(result.visibleRange,actual.visibleRange);
  }
  const prior=await inspect();
  const bad=await cli(['view','--as-of','2026-08-22']);
  assert.equal(bad.code,2);assert.equal(bad.data.status,'failed'); assert.match(bad.data.error,/date-not-in-data/);
  sameSnapshot(stable(bad.data.result),stable(prior)); sameSnapshot(stable(await screen()),stable(prior));
  // This is a real queued CLI request: no delivered command may produce a done result.
  await config({blockDelivery:true});
  const blocked=await cli(['view','--period','1M'],2500);
  assert.throws(()=>done(blocked));assert.equal((await screen()).period,'3M');
  await config({blockDelivery:false}); await until(()=>ev('S.preset === "1M"'),'released mailbox command');
  await view(); console.log('PASS CLI round trip, exact ranges, failed actual state, blocked delivery');

  const before=await inspect();validProfile(before);await tableMatches(before);
  await ev('document.getElementById("chart").scrollIntoView();void 0');
  const box=await ev('(()=>{const r=document.getElementById("chart").getBoundingClientRect();return {x:Math.round(r.left+r.width*.5),y:Math.round(r.top+r.height*.4)}})()');
  await ev('window.__hoverCount=0;chart.subscribeCrosshairMove(p=>{if(p.time)window.__hoverCount++});void 0');
  await cmd('/actions','POST',{actions:[{type:'wheel',id:'wheel',actions:[{type:'scroll',origin:'viewport',x:box.x,y:box.y,deltaX:0,deltaY:-300,duration:300}]}]});
  await pause(400); const zoom=await screen(); assert.notDeepEqual(zoom.visibleRange,before.visibleRange);sameSnapshot(stable(zoom),stable(before));
  await pointer([{type:'pointerMove',origin:'viewport',x:box.x,y:box.y},{type:'pointerDown',button:0},{type:'pointerMove',origin:'viewport',x:box.x+150,y:box.y,duration:600},{type:'pointerUp',button:0}]);
  await pause(400);const pan=await screen();assert.notDeepEqual(pan.visibleRange,zoom.visibleRange);sameSnapshot(stable(pan),stable(before));
  await pointer([{type:'pointerMove',origin:'viewport',x:box.x-80,y:box.y+25,duration:200}]);
  await until(()=>ev('__hoverCount > 0'),'real crosshair hover');sameSnapshot(stable(await screen()),stable(before));await tableMatches(await inspect());
  const future=fixtures['005930.KS'].candles.filter(c=>c.time>'2026-08-20');assert(future.length>0);
  await config({futureVolumeAfter:'2026-08-20',futureVolumeFactor:999});
  await ev('window.__reloadDone=false;refreshLive({force:true}).finally(()=>window.__reloadDone=true);void 0');
  await until(()=>ev('__reloadDone && !S.refreshing'),'future volume reload');
  const changed=await ev('__CF.frameNow().candles.filter(c=>c.time>"2026-08-20")');
  assert.deepEqual(changed.map(c=>c.volume),future.map(c=>c.volume*999));
  sameProfile((await inspect()).volumeProfile,before.volumeProfile);
  await view('AAPL','3M','latest'); await tableMatches(await inspect());
  console.log('PASS real zoom/pan/hover, complete profile, KR/US table precision, future volume isolation');
  // 9. Monthly timeframe: UI select, CLI round trip, month-end labels,
  // in-progress provisional + prior confirmed basis, VP agreement, zoom keep.
  await ev('document.getElementById("tM").click();void 0');
  await until(()=>ev('S.tf==="M" && !S.refreshing'),'monthly UI select');
  assert.equal(await ev('document.getElementById("tM").getAttribute("aria-pressed")'),'true');
  assert.equal((await screen()).period,'ALL');
  const mlabels=await ev('__CF.frameNow().candles.map(c=>c.time)');
  assert(mlabels.length>0);
  assert(mlabels.every(t=>{const d=new Date(t+"T00:00:00");return d.getMonth()===new Date(d.getFullYear(),d.getMonth()+1,0).getMonth()&&d.getDate()===new Date(d.getFullYear(),d.getMonth()+1,0).getDate();}),'all monthly labels are month-end');
  const mview=await view('005930.KS','ALL','latest','M');
  assert.equal(mview.symbol,'005930.KS');assert.equal(mview.timeframe,'M');assert.equal(mview.period,'ALL');
  assert.equal(mview.selectedAsOf,null);
  sameSnapshot(stable(await screen()),stable(mview));
  const mframe=await ev("({confirmed:__CF.frameNow().confirmed,lastConfirmed:__CF.frameNow().lastConfirmedTime,entry:entryEvaluation(currentObs()),obs:currentObs().model})");
  assert.equal(mframe.confirmed,false);
  assert.equal(mframe.lastConfirmed,mlabels[mlabels.length-2]);
  assert.equal(mframe.obs.observationAsOf,mlabels[mlabels.length-1]);
  assert.equal(mframe.entry.basis,mlabels[mlabels.length-1]);
  assert.match((await screen()).basisText,/월봉 \d+개 확보/);
  await tableMatches(await inspect());
  assert.deepEqual(mview.entry,(await screen()).entry);
  assert.equal((await screen()).visibleRange.from,mlabels[0]);
  await ev('document.getElementById("chart").scrollIntoView();void 0');
  await until(()=>ev('Date.now() >= progUntil'),'program range settled');
  const mbox=await ev('(()=>{const r=document.getElementById("chart").getBoundingClientRect();return {x:Math.round(r.left+r.width*.5),y:Math.round(r.top+r.height*.4)}})()');
  await cmd('/actions','POST',{actions:[{type:'wheel',id:'wheel',actions:[{type:'scroll',origin:'viewport',x:mbox.x,y:mbox.y,deltaX:0,deltaY:-300,duration:300}]}]});
  await pause(400);
  const zoomed=(await screen()).visibleRange;
  assert.notDeepEqual(zoomed,{from:mlabels[0],to:mlabels[mlabels.length-1]});
  await ev('window.__reloadDone=false;refreshLive({force:true}).finally(()=>window.__reloadDone=true);void 0');
  await until(()=>ev('__reloadDone && !S.refreshing'),'monthly refresh');
  assert.deepEqual((await screen()).visibleRange,zoomed);
  const badMonth=await cli(['view','--symbol','005930.KS','--tf','M','--as-of','2026-08-20']);
  assert.equal(badMonth.code,2);assert.equal(badMonth.data.status,'failed');assert.match(badMonth.data.error,/month-end-label/);
  await view('005930.KS','3M','latest');
  assert.equal((await screen()).timeframe,'D');
  console.log('PASS monthly selection, month-end labels, provisional/confirmed basis, VP agreement, zoom keep, label rejection');

  await config({reset:true}); await view('005930.KS','3M','latest');
  async function reload() {
    await ev('window.__reloadDone=false;refreshLive({force:true}).finally(()=>window.__reloadDone=true);void 0');
    await until(()=>ev('__reloadDone && !S.refreshing'),'source refreshed');
    return inspect();
  }
  async function setClock(iso) {
    await config({now:iso});
    const fixture=await request(URL,'/api/test/state');
    await ev(`__setClock(${JSON.stringify(fixture.clock)});void 0`);
  }
  let state=await reload();
  assert.equal(state.entry.judgmentMode,'live-snapshot');
  assert.equal(state.entry.label,'봉 확정 대기');
  assert.equal(state.observation.timeliness.realtimeReady,false);
  assert.equal(await ev('__CF.frameNow().barAsOf'),null);
  // No SSE and no direct EntryModel/quote injection: mutate source OHLCV, wait for polling.
  const firstClose=await ev('__CF.frameNow().candles.at(-1).close');
  await config({priceMode:'wait'});
  await setClock('2026-09-07T06:01:01+00:00'); // 일봉 자동 조회 60초 경계를 넘긴다.
  await until(()=>ev('entryEvaluation().code==="wait"&&!entryEvaluation().matched'),'automatic OHLCV wait transition',16000);
  assert.notEqual(await ev('__CF.frameNow().candles.at(-1).close'),firstClose);
  for(const mode of ['avoid','chase','candidate']){
    await config({priceMode:mode});state=await reload();
    assert.equal(state.entry.code,mode==='candidate'?'wait':mode);
    assert.equal(state.entry.judgmentMode,'live-snapshot');
    assert.deepEqual(state.entry,(await screen()).entry);
    evidence.push({scenario:'production source '+mode,entry:state.entry});
  }
  await config({restError:true});state=await reload();
  assert.equal(state.entry.code,'blocked');assert.equal(state.entry.judgmentMode,'blocked');
  assert.equal(await ev('__CF.frameNow().candles.at(-1).close'),firstClose);
  await config({restError:false});await reload();
  await ev('document.getElementById("btnAuto").click();void 0');
  assert.equal((await inspect()).entry.code,'blocked');
  await ev('document.getElementById("btnAuto").click();void 0');await until(()=>ev('!S.refreshing'),'auto resume');
  await config({keepSource:true,holdSymbol:'005930.KS'});await setClock('2026-09-07T06:03:00+00:00');
  await until(()=>ev('document.getElementById("entryPanel").dataset.state==="blocked"&&currentObs().model.timeliness.reason==="snapshot-expired"'),'one-second expiry without completed lookup');
  await config({release:true});state=await reload();
  assert.equal(state.entry.code,'blocked');assert.equal(state.observation.timeliness.reason,'snapshot-expired');
  await config({keepSource:false});await reload();
  await config({calendarError:true});state=await reload();
  assert.equal(state.entry.code,'blocked');assert.equal(state.observation.timeliness.reason,'session-unknown');
  await config({calendarError:false});await reload();
  // Closing the clock without collecting a post-buffer source must not finalize today's bar.
  await config({keepSource:true});await setClock('2026-09-07T11:31:00+00:00');state=await reload();
  assert.equal(state.entry.basis,'2026-09-04');
  assert.equal(state.entry.judgmentMode,'closed-confirmed');
  await config({restError:true});state=await reload();assert.equal(state.entry.code,'blocked');
  await config({restError:false,keepSource:false});state=await reload();
  assert.equal(state.entry.basis,'2026-09-07');assert.equal(state.entry.code,'candidate');
  assert.equal(state.entry.judgmentMode,'closed-confirmed');
  assert.match(await ev('document.getElementById("entryDataDetails").textContent'),/확정봉 기준 · 다음 거래 시점 가격 미반영/);
  evidence.push({scenario:'post-close fresh source',entry:state.entry});
  await config({sourceThrough:'2026-09-09'});await setClock('2026-09-09T12:00:00+00:00');
  await view('005930.KS','3M','latest','W');state=await reload();
  assert.equal(state.entry.basis,'2026-09-04');assert.equal(state.entry.observationBasis,'2026-09-11');
  assert.equal(state.entry.judgmentMode,'closed-confirmed');
  assert.equal(state.observation.currentBarProvisional,true);
  assert.equal(state.observation.timeliness.judgmentReady,false,'latest chart week is not the confirmed entry week');
  assert.deepEqual(state.entry,(await screen()).entry);
  assert.match(await ev('document.getElementById("entrySetup").textContent'),/2026-09-04.*2026-09-11/);
  evidence.push({scenario:'Wednesday closed weekly CLI and panel',entry:state.entry});
  await captureSection('entryPanel','firefox-weekly-confirmed');
  await config({reset:true});await setClock('2026-09-07T06:00:00+00:00');await view('005930.KS','3M','latest');await reload();
  await reveal('signalStrategy');
  for(const k of 'ABCF') {
    const element=(await cmd('/element','POST',{using:'css selector',value:'#signalStrategy'})).value;
    const id=element['element-6066-11e4-a52e-4f735466cecf'];assert(id,JSON.stringify(element));
    await cmd(`/element/${id}/click`,'POST',{});
    await cmd(`/element/${id}/value`,'POST',{text:k,value:[k]});
    await cmd(`/element/${id}/value`,'POST',{text:'\uE007',value:['\uE007']});
    const actual=await ev('({selected:document.getElementById("signalStrategy").value,state:S.signalStrategy,rule:document.getElementById("activeExitRule").textContent,markers:markersPlugin.markers().filter(m=>m.shape!=="circle"),raw:__CF.frameNow().marks[S.signalStrategy]})');
    assert.equal(actual.selected,k);assert.equal(actual.state,k);
    for(const m of actual.markers){
      const raw=actual.raw.find(r=>r.time===m.time && (r.side==='entry'?'arrowUp':'arrowDown')===m.shape);
      assert(raw,'displayed marker has original signal');
      if(m.text)assert.equal(m.text,(m.time==='2026-09-07'?'잠정 ':'')+k+(raw.side==='entry'?' 진입 조건':' 이탈 조건'));
    }
    assert.match(await ev('document.getElementById("readSignalKey").textContent'),new RegExp(k));
  }
  await closeWorkspaceDialog();
  console.log('PASS production OHLCV transitions, freshness/failure gates, closed daily and weekly CLI agreement');

  // Watchlist scenarios
  await config({reset:true});
  await setClock('2026-09-07T06:00:00+00:00');
  await view('005930.KS','3M','latest');
  await reload();

  async function wlRows() {
    return ev('(() => { const rows = document.getElementById("wlRows"); return [...rows.children].map(r => ({symbol: r.dataset.symbol, name: r.querySelector(".wl-row-name").textContent, state: r.querySelector(".wl-row-state").textContent, title: r.title, tone: r.querySelector(".wl-tone").dataset.tone})); })()');
  }
  async function wlGroups() {
    return ev('(() => { const strip = document.getElementById("wlGroupStrip"); return [...strip.children].map(b => ({name: b.textContent, pressed: b.getAttribute("aria-pressed")})); })()');
  }

  // 1. Group creation
  await ev('Watchlist.addGroup("반도체");void 0');
  await ev('Watchlist.addGroup("미국 관심");void 0');
  let groups = await wlGroups();
  assert.equal(groups.length, 3);
  assert.equal(groups[1].name, '반도체');
  assert.equal(groups[2].name, '미국 관심');
  assert.equal(groups[2].pressed, 'true');

  // 2. Symbol registration
  await ev('Watchlist.addSymbol("005930.KS", "삼성전자");void 0');
  await ev('Watchlist.addSymbol("AAPL", "Apple");void 0');
  let rows = await wlRows();
  assert.equal(rows.length, 2);
  assert.equal(rows[0].symbol, '005930.KS');
  assert.equal(rows[1].symbol, 'AAPL');

  // 3. Duplicate registration
  await ev('Watchlist.addSymbol("005930.KS", "삼성전자");void 0');
  assert.equal(await ev('document.getElementById("wlSymbolErr").hidden'), false);
  assert.match(await ev('document.getElementById("wlSymbolErr").textContent'), /이미 등록된 종목/);

  // 4. Multiple symbol entry states (perSymbol priceMode)
  await config({perSymbol: {'005930.KS': {priceMode: 'candidate'}, 'AAPL': {priceMode: 'wait'}}});
  await until(async () => {
    const rows = await wlRows();
    return rows.length === 2 && rows[0].state !== '조회 대기' && rows[1].state !== '조회 대기';
  }, 'background lookup complete', 30000);
  rows = await wlRows();
  assert.match(rows[0].state, /진입 검토|봉 확정 대기/);
  assert.match(rows[1].state, /조건 대기|관망/);
  assert(rows.every(r => ['entry','exit','neutral'].includes(r.tone)),'tone box per row');
  assert.equal(rows[0].tone,rows[0].state.startsWith('진입 검토')?'entry':'neutral');
  assert.equal(rows[1].tone,'neutral');

  // 5. Row click and detail agreement
  await ev('document.querySelector(\'.wl-row[data-symbol="AAPL"]\').click();void 0');
  await until(() => ev('S.symbol === "AAPL" && !S.refreshing'), 'row click switches chart and finishes its lookup');
  const aaplEntry = await ev('entryEvaluation(currentObs())');
  const aaplRow = (await wlRows()).find(r => r.symbol === 'AAPL');
  assert.equal(aaplEntry.label, aaplRow.state.replace(' (잠정)', ''));
  assert.deepEqual(aaplEntry, (await screen()).entry);

  // 6. Chart context isolation
  await ev('S.selectedAsOf = "2026-08-20";void 0');
  await config({perSymbol: {'005930.KS': {priceMode: 'chase'}, 'AAPL': {priceMode: 'wait'}}});
  await ev('Watchlist.refresh();void 0');
  await until(async () => {
    const rows = await wlRows();
    return /추격/.test(rows.find(r => r.symbol === '005930.KS').state);
  }, 'background lookup after source change', 30000);
  assert.equal(await ev('S.selectedAsOf'), '2026-08-20');
  rows = await wlRows();
  assert.match(rows.find(r => r.symbol === '005930.KS').state, /추격/);
  assert.equal(rows.find(r => r.symbol === '005930.KS').tone,'exit');

  // 7. Error handling
  await config({perSymbol: {'005930.KS': {restError: true}, 'AAPL': {priceMode: 'wait'}}});
  await ev('Watchlist.refresh();void 0');
  await until(async () => {
    const rows = await wlRows();
    return rows.find(r => r.symbol === '005930.KS').state === '조회 실패 · 판단 보류';
  }, 'error row', 30000);
  rows = await wlRows();
  assert.equal(rows.find(r => r.symbol === '005930.KS').state, '조회 실패 · 판단 보류');
  assert.match(rows.find(r => r.symbol === 'AAPL').state, /조건 대기|관망/);

  // 8. Responsive viewport
  // W/M list rows must use the same frame and confirmed basis as the chart.
  await config({perSymbol:{},sourceThrough:'2026-09-11',priceMode:'candidate'});
  await setClock('2026-09-12T01:00:00+00:00');
  for(const tf of ['W','M']) {
    await ev(`setTF(${JSON.stringify(tf)});void 0`);
    await until(()=>ev('!S.refreshing'),'selected frame refreshed');
    await ev('Watchlist.refresh();void 0');
    const expected=await request(URL,'/api/lookup?code=005930.KS');
    const frame=tf==='W'?expected.weekly:expected.monthly;
    const basis=frame.lastConfirmedTime;
    assert(basis,'fixture must have a confirmed '+tf+' bar');
    await until(()=>ev(`document.querySelector('.wl-row[data-symbol="005930.KS"]').dataset.basis === ${JSON.stringify(String(basis))}`),'watchlist '+tf+' basis',30000);
    const row=await ev('({basis:document.querySelector(\'.wl-row[data-symbol="005930.KS"]\').dataset.basis, state:document.querySelector(\'.wl-row[data-symbol="005930.KS"] .wl-row-state\').textContent})');
    await ev('document.querySelector(\'.wl-row[data-symbol="005930.KS"]\').click();void 0');
    await until(()=>ev('S.symbol === "005930.KS" && !S.refreshing'),'row-selected chart');
    const entry=await ev('entryEvaluation(currentObs())');
    assert.equal(String(entry.basis),row.basis);
    assert.equal(entry.label,row.state.replace(' (잠정)',''));
    const field=tf==='W'?'weekly':'monthly';
    await ev(`window.__savedPeriod=LIVE_D[S.symbol][${JSON.stringify(field)}];delete LIVE_D[S.symbol][${JSON.stringify(field)}];renderAll(false);void 0`);
    assert.equal(await ev('candles.data().length'),0,'missing period must clear old candles');
    assert.equal(await ev('document.getElementById("entryPanel").dataset.state'),'blocked','missing period must clear old entry status');
    await ev(`LIVE_D[S.symbol][${JSON.stringify(field)}]=window.__savedPeriod;renderAll(false);void 0`);
    await ev('document.querySelector(\'.wl-row[data-symbol="AAPL"]\').click();void 0');
    await until(()=>ev('S.symbol === "AAPL" && !S.refreshing'),'restore non-selected row');
    evidence.push({scenario:'watchlist timeframe agreement',tf,basis:row.basis,label:entry.label});
  }
  await ev('setTF("D");void 0');
  await until(()=>ev('!S.refreshing'),'restore daily');
  console.log('PASS watchlist weekly/monthly frame and selected-chart agreement');

  // Main pane must contain chart pixels, not merely axes/canvas elements.
  await cmd('/window/rect','POST',{width:1280,height:900});
  await ev('document.getElementById("chart").scrollIntoView();void 0');
  await until(()=>ev(`Array.from(document.querySelectorAll('#chart canvas')).some(c=>c.clientWidth>document.getElementById('chart').clientWidth*.8)`),'chart resize settled');
  await until(()=>ev(`(() => {
    let red=0,blue=0;
    for(const c of document.querySelectorAll('#chart canvas')) {
      if(c.clientWidth<200||c.clientHeight<100)continue;
      const p=c.getContext('2d').getImageData(0,0,c.width,c.height).data;
      for(let i=0;i<p.length;i+=4){if(p[i+3]<100)continue;
        if(p[i]>190&&p[i+1]<170&&p[i+2]<180&&p[i]-p[i+1]>60)red++;
        if(p[i]<170&&p[i+1]>90&&p[i+1]<210&&p[i+2]>200&&p[i+2]-p[i]>65)blue++;
      }
    }return red>50&&blue>50;
  })()`),'rendered main-pane pixels');
  await screenshot('firefox-chart-p0');
  await cmd('/window/rect','POST',{width:1280,height:900});
  assert.equal(await ev('window.innerWidth'), 1280);
  await ev('document.getElementById("watchlistPanel").scrollIntoView();void 0');
  await screenshot('watchlist-1280');
  await cmd('/window/rect','POST',{width:1280,height:900});
  assert.equal(await ev('window.innerWidth'), 1280);
  await until(() => ev(`(() => {
    const fits=document.documentElement.scrollWidth<=window.innerWidth&&document.body.scrollWidth<=window.innerWidth;
    if(!fits)window.__pageOverflow=Array.from(document.querySelectorAll('body *')).filter(el=>{
      const r=el.getBoundingClientRect();return r.width&&r.right>innerWidth+1;
    }).map(el=>({tag:el.tagName,id:el.id,classes:el.className,right:el.getBoundingClientRect().right,width:el.getBoundingClientRect().width})).slice(0,30);
    return fits;
  })()`), 'watchlist page fits viewport', 10000);
  assert.equal(await ev('document.documentElement.scrollWidth <= window.innerWidth && document.body.scrollWidth <= window.innerWidth'),true,'watchlist page fits viewport');
  await screenshot('watchlist-desktop');

  console.log('PASS watchlist groups, multi-symbol states, row click, context isolation, errors, desktop layout');

  for(const width of [1280]) {
    await cmd('/window/rect','POST',{width,height:900});
    await until(()=>ev('Math.abs(document.querySelector("#chart > div").getBoundingClientRect().height-document.getElementById("chart").clientHeight)<2'),'chart canvas fills its box');
    await ev('paintSelLine();void 0');await reveal('selline');
    assert(await ev('document.getElementById("selline").getBoundingClientRect().height>0'),'readout is actually visible');
    const getGeometry=()=>ev(`Array.from(document.querySelectorAll('#selline .readout'),el=>{const r=el.getBoundingClientRect();return [r.x,r.y,r.width,r.height]})`);
    const geometry=await getGeometry();
    const state=await ev('({observation:document.getElementById("readObservation").textContent,signal:document.getElementById("readSignal").textContent,asOf:S.selectedAsOf})');
    await ev('paintCandleReadout({time:"2026-09-01",open:999999999,high:9999999999,low:1,close:99999999,volume:9999999999999},"미리보기");void 0');
    assert.deepEqual(await getGeometry(),geometry,'text length cannot move price cells or controls');
    assert.deepEqual(await ev('({observation:document.getElementById("readObservation").textContent,signal:document.getElementById("readSignal").textContent,asOf:S.selectedAsOf})'),state,'hover preserves fixed observation and signal');
    await screenshot('chart-readout-dialog-'+width);await closeWorkspaceDialog();
    await ev('paintSelLine();document.getElementById("chart").scrollIntoView();zoom(1.8);void 0');await pause(200);
    const layout=await ev(`({boxes:markerLayout.boxes,icons:markerLayout.icons,width:chart.timeScale().width(),
      ratio:document.getElementById("chart").clientWidth/document.getElementById("chart").clientHeight,
      signal:document.getElementById("readSignal").textContent,asOf:S.selectedAsOf,
      primary:document.querySelector(".workspacePrimary").getBoundingClientRect().width,
      side:document.querySelector(".workspaceSide").getBoundingClientRect().width,
      sideLeft:document.querySelector(".workspaceSide").getBoundingClientRect().left,
      chartRight:document.getElementById("chartWrap").getBoundingClientRect().right,
      chartTop:document.getElementById("chartWrap").getBoundingClientRect().top,
      indicatorTop:document.getElementById("indicatorPanel").getBoundingClientRect().top,
      watchInSide:document.querySelector(".workspaceSide").contains(document.getElementById("watchlistPanel")),
      settingsInSide:document.querySelector(".workspaceSide").contains(document.getElementById("settingsPanel"))})`);
    assert(layout.ratio>1.5&&layout.ratio<3,'wide chart fills its row');
    assert(Math.abs(layout.side-260)<2,'fixed desktop watchlist width');
    assert(layout.sideLeft>=layout.chartRight-1,'side column starts after chart');
    assert(layout.indicatorTop>layout.chartTop,'indicators below chart');
    assert.equal(layout.watchInSide,true,'watchlist stays in side column');
    assert.equal(layout.settingsInSide,false,'settings leave the side column');
    assert(await ev('document.getElementById("settingsDialog").contains(document.getElementById("settingsPanel")) && document.getElementById("settingsDialog").contains(document.getElementById("monitorPanel"))'),'settings and monitor move to settings dialog');
    assert.equal(layout.signal,state.signal);assert.equal(layout.asOf,state.asOf);
    for(const b of layout.boxes){
      assert(b.left>=4 && b.right<=layout.width-4);
      assert(!layout.boxes.some(o=>o!==b && o.lane===b.lane && b.left<o.right+8 && b.right>o.left-8),'text boxes do not overlap');
    }
    assert.equal(await ev('document.documentElement.scrollWidth<=window.innerWidth'),true,'desktop page fits');
    await screenshot('chart-readout-'+width);
  }
  evidence.push({scenario:'visible dialog readout and fixed watchlist column',widths:[1280]});
  console.log('PASS fixed readout geometry, preview isolation, zoom collision spacing, desktop viewport');

  // Use WebDriver window rect as the source of truth, then verify DOM overflow.
  await cmd('/window/rect','POST',{width:1280,height:900});
  let rect = (await cmd('/window/rect')).value;
  assert.equal(rect.width, 1280);
  assert.equal(await ev('document.documentElement.scrollWidth <= window.innerWidth && document.body.scrollWidth <= window.innerWidth'),true,'unmodified page fits viewport');
  assert.equal(await ev('window.innerWidth'), 1280, 'actual desktop viewport');
  await checkErrors();
  await captureSection('entryPanel','firefox-final');
  console.log('PASS initial-script errors, actual desktop viewport, decoded PNG');
}
async function screenshot(name) {
  const value=(await cmd('/screenshot')).value;
  assert.equal(typeof value,'string');const png=Buffer.from(value,'base64');
  assert(png.subarray(0,8).equals(Buffer.from([137,80,78,71,13,10,26,10])));
  fs.writeFileSync(path.join(SHOTS,name+'.png'),png);
  const chunks=[];let width,height,bpp,ended=false;
  for(let p=8;p<png.length;) {
    const n=png.readUInt32BE(p),type=png.toString('ascii',p+4,p+8);assert(p+12+n<=png.length);
    const data=png.subarray(p+8,p+8+n);
    if(type==='IHDR'){width=data.readUInt32BE(0);height=data.readUInt32BE(4);assert.equal(data[8],8);assert([2,6].includes(data[9]));bpp=data[9]===6?4:3;assert.equal(data[12],0);}
    if(type==='IDAT')chunks.push(data);
    if(type==='IEND'){ended=true;assert.equal(p+n+12,png.length);}
    p+=n+12;
  }
  assert(ended&&width>0&&height>0);const raw=zlib.inflateSync(Buffer.concat(chunks));const stride=width*bpp;
  assert.equal(raw.length,(stride+1)*height);let previous=Buffer.alloc(stride);
  for(let y=0;y<height;y++){const filter=raw[y*(stride+1)];assert(filter<=4);const row=Buffer.from(raw.subarray(y*(stride+1)+1,(y+1)*(stride+1)));
    for(let x=0;x<stride;x++){const a=x>=bpp?row[x-bpp]:0,b=previous[x],c=x>=bpp?previous[x-bpp]:0;let predictor=0;
      if(filter===1)predictor=a;if(filter===2)predictor=b;if(filter===3)predictor=Math.floor((a+b)/2);
      if(filter===4){const p=a+b-c,pa=Math.abs(p-a),pb=Math.abs(p-b),pc=Math.abs(p-c);predictor=pa<=pb&&pa<=pc?a:pb<=pc?b:c;}
      row[x]=(row[x]+predictor)&255;
    }previous=row;
  }
  evidence.push({scenario:'PNG decode',width,height,decodedBytes:stride*height});
}
async function stopChild(p) {
  if(!p || p.exitCode!==null || p.signalCode!==null)return;
  try {process.kill(p.pid,'SIGTERM');} catch(e) {
    if(!['EPERM','EACCES'].includes(e.code))throw e;
    // Snap confinement permits signaling only from the same verified driver snap.
    assert.equal(p,driver);assert(fs.readFileSync(`/proc/${p.pid}/cmdline`,'utf8').includes('geckodriver'));
    const r=spawnSync('snap',['run','--shell','firefox.geckodriver','-c',`kill -TERM ${p.pid}`],{timeout:5000});assert.equal(r.status,0,'owned Snap driver cleanup');
  }
  const end=Date.now()+7000;while(p.exitCode===null&&p.signalCode===null&&Date.now()<end)await pause(100);
  if(p.exitCode===null&&p.signalCode===null){p.kill('SIGKILL');await pause(500);}
  assert(p.exitCode!==null||p.signalCode!==null,'owned child still running');
}
async function patternScenario() {
  // 이전 관심목록 시나리오의 저장 목록이 사건 읽기 전용 검사 중 수집하지 않게 격리한다.
  await ev('if(window.Watchlist)Watchlist.reset();void 0').catch(()=>{});
  await config({reset:true,patterns:true,priceMode:'chase',now:'2026-09-07T06:00:00+00:00'});
  await navigate();
  await ev('S.symbol="005930.KS";S.tf="D";S.selectedAsOf=null;S.autoRef=true;void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing && Boolean(__CF.frameNow()?.patternAnalysis)'), 'pattern fixture loaded');
  let pending=await ev('PatternPanel.current()');
  assert(pending.levels.some(x=>x.status==='breakout-pending'));
  assert(!pending.events.some(x=>x.confirmedBarTime==='2026-09-07'&&x.eventType==='confirmed'));
  await config({now:'2026-09-07T12:00:00+00:00'});
  await ev('__setClock("2026-09-07T12:00:00+00:00");void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing && PatternPanel.current().levels.some(x=>x.status==="confirmed")'), 'confirmed P2 crossing');
  let state=await ev('PatternPanel.current()');
  const event=state.events.find(x=>x.eventType==='confirmed'&&x.confirmedBarTime==='2026-09-07');assert(event);
  await ev('void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing'), 'repeat P2 source read');
  state=await ev('PatternPanel.current()');
  assert.equal(state.events.filter(x=>x.eventId===event.eventId).length,1,'duplicate event after source re-read');
  const captured=done(await cli(['inspect']));assert.deepEqual(captured.patterns,state);
  const sourceCalls=(await trace()).events.filter(e=>e.kind==='received').length;
  const shown=await cli(['events','show','--id',event.eventId]);assert.equal(shown.code,0,shown.error);
  assert.equal(shown.data.event.eventId,event.eventId);
  assert.equal((await trace()).events.filter(e=>e.kind==='received').length,sourceCalls,'event CLI fetched source');
  await ev(`void PatternPanel.openEvent(${JSON.stringify(event)})`);
  await until(()=>ev('document.getElementById("patternDialog").open && Boolean(PatternPanel.snapshot())'), 'frozen basis dialog');
  samePatternSnapshot(await ev('PatternPanel.snapshot()'),shown.data);
  assert.equal(await ev('PatternPanel.snapshot().candles.at(-1).time'),'2026-09-07');
  await until(()=>ev(`Array.from(document.querySelectorAll('#patternSnapshotChart canvas')).some(canvas=>{
    if(!canvas.width||!canvas.height)return false;
    const data=canvas.getContext('2d').getImageData(0,0,canvas.width,canvas.height).data;let colored=0;
    for(let i=0;i<data.length;i+=4)if((data[i]>150&&data[i+1]<100)||(data[i+1]>100&&data[i]<80))colored++;
    return colored>20;
  })`), 'frozen snapshot candle pixels');
  await screenshot('pattern-confirmed-basis');
  await ev('document.getElementById("patternClose").click();__CF.setRange("2026-08-03","2026-09-07");void 0');
  assert.deepEqual(await ev('PatternPanel.current()'),state,'zoom changed pattern basis');
  await ev('__CF.setTF("W");void 0');
  assert.equal(await ev('PatternPanel.current().status'),'unsupported');
  await ev('__CF.setTF("D");S.lastErr={kind:"provider"};PatternPanel.render();void 0');
  assert.equal(await ev('PatternPanel.current().status'),'paused');
  await ev('S.lastErr=null;__CF.select("2026-09-04");void 0');
  assert(!(await ev('PatternPanel.current()')).events.some(e=>e.confirmedBarTime==='2026-09-07'),'historical view leaked event');
  await ev('__CF.select(null);void 0');
  for(const width of [1280]){
    await cmd('/window/rect','POST',{width,height:1000});
    await ev('PatternPanel.render();void 0');
    assert.equal(await ev('document.documentElement.scrollWidth<=window.innerWidth'),true,'P2 page overflow');
    await captureSection('patternPanel','pattern-panel-'+width);
  }
  await checkErrors();
  evidence.push({scenario:'P2 provisional/confirmed UI, CLI frozen snapshot, zoom and historical guards',eventId:event.eventId});
}

async function flagScenario(){
  await config({reset:true,flags:true,now:'2026-09-07T06:00:00+00:00'});
  await navigate();await view('005930.KS','3M','latest','D');
  await ev('S.autoRef=true;void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing && Boolean(curSym()?.flagAnalysis)'), 'flag fixture loaded');
  assert((await ev('FlagPanel.current()')).patterns.some(p=>p.status==='breakout-pending'));
  await ev('document.getElementById("btnAuto").click();void 0');
  assert.equal(await ev('FlagPanel.current().status'),'paused');
  assert((await ev('document.getElementById("flagState").textContent')).includes('자료 보류'));
  await ev('document.getElementById("btnAuto").click();void 0');
  await until(()=>ev('!S.refreshing'),'Flag auto resume');
  await config({holdSymbol:'005930.KS'});
  await ev('__setClock(new Date(Date.parse(curSym().flagAnalysis.sourceFetchedAt)+91000).toISOString());renderSummary();void 0');
  assert.equal(await ev('FlagPanel.current().status'),'paused','expired intraday Flag remained live');
  assert((await ev('document.getElementById("flagState").textContent')).includes('자료 보류'));
  const actualClock=(await trace()).clock;
  await ev(`__setClock(${JSON.stringify(actualClock)});renderSummary();void 0`);
  await config({release:true});await until(()=>ev('!S.refreshing'),'release expired source request');
  await config({now:'2026-09-07T12:00:00+00:00'});
  await ev('__setClock("2026-09-07T12:00:00+00:00");void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing && FlagPanel.current().patterns.some(p=>p.status==="confirmed")'),'Flag confirmed');
  const model=await ev('FlagPanel.current()');assert.equal(model.patterns[0].type,'bull-flag');
  sameComputedModel(done(await cli(['inspect'])).flags,model);
  await until(()=>ev('document.querySelector("#chart .patternUnderlay polygon[data-pattern]")?.getAttribute("fill")===ChartTheme.colors.patternUpFill'),'opaque flag area');
  assert.equal(await ev('getComputedStyle(document.querySelector("#chart .patternUnderlay")).pointerEvents'),'none');
  const before=await ev('FlagPanel.overlay().element.querySelector("polygon[data-pattern]").getAttribute("points")');
  await ev('__CF.setRange("2026-08-17","2026-09-07");void 0');
  await until(()=>ev(`FlagPanel.overlay().element.querySelector('polygon[data-pattern]')?.getAttribute('points')!==${JSON.stringify(before)}`),'flag zoom coordinates');
  assert.deepEqual(await ev('FlagPanel.current()'),model,'zoom changed flag evidence');
  await ev('document.getElementById("chart").scrollIntoView({block:"start"});void 0');await pause(300);
  await screenshot('flag-channel-overlay');
  await clickControl('flagOverlayToggle');
  await until(()=>ev('!document.querySelector("#chart .patternUnderlay polygon[data-pattern]")'),'overlay off');
  assert.deepEqual(await ev('FlagPanel.current()'),model,'hide changed model');
  await clickControl('flagOverlayToggle');
  const event=model.events.find(e=>e.eventType==='confirmed');assert(event);
  const shown=await cli(['events','show','--id',event.eventId]);assert.equal(shown.code,0,shown.error);
  await ev(`void PatternPanel.openEvent(${JSON.stringify(event)})`);
  await until(()=>ev('document.querySelector("#patternSnapshotChart .patternUnderlay polygon[data-pattern]")'),'frozen flag polygon');
  samePatternSnapshot(await ev('PatternPanel.snapshot()'),shown.data);
  await pause(300);await screenshot('flag-snapshot-overlay');
  await ev('document.getElementById("patternClose").click();void 0');
  // Renderer-only triangle contract. Triangle detection remains the planned later engine.
  await ev(`window.__triangleModel={patternId:'fixture-triangle',direction:'up',status:'forming',geometry:{kind:'triangle',points:[{time:'2026-08-17',price:114},{time:'2026-08-17',price:110},{time:'2026-09-07',price:112}]}};FlagPanel.overlay().set(__triangleModel);void 0`);
  await until(()=>ev('document.querySelector("#chart polygon[data-pattern=fixture-triangle]")?.getAttribute("points").split(" ").length===3'),'filled triangle renderer');
  await pause(200);await screenshot('triangle-overlay-renderer');
  await ev('FlagPanel.update();__CF.setTF("W");void 0');
  await until(()=>ev('!document.querySelector("#chart .patternUnderlay polygon[data-pattern]")'),'clear on timeframe');
  await ev('__CF.setTF("D");__CF.select("2026-08-03");void 0');
  assert.equal((await ev('FlagPanel.current()')).patterns.length,0,'past selection leaked future flag');
  await config({now:'2026-09-08T01:00:00+00:00'});
  await ev('__setClock("2026-09-08T01:00:00+00:00");void 0');
  await view('AAPL','3M','latest','D');await ev('void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing && FlagPanel.current().patterns.some(p=>p.type==="bear-flag")'),'bear flag');
  await until(()=>ev('document.querySelector("#chart polygon[data-pattern]")?.getAttribute("fill")===ChartTheme.colors.patternDownFill'),'bear area rendered');
  for(const width of [1280]){
    await cmd('/window/rect','POST',{width,height:1000});
    await ev('FlagPanel.render();void 0');await reveal('flagPanel');
    assert.equal(await ev('document.documentElement.scrollWidth<=innerWidth'),true,'Flag overflow');
    await captureSection('flagPanel','flag-panel-'+width);
  }
  await checkErrors();evidence.push({scenario:'Bull/Bear causal Flag with opaque channel, triangle renderer, zoom/TF/as-of guards and frozen snapshot'});
}

async function monitorScenario(){
  await config({reset:true,monitor:true,patterns:true,flags:true,now:'2026-09-07T06:00:00+00:00'});
  await cmd('/window/rect','POST',{width:1280,height:1000});await navigate();
  await until(()=>ev('MonitorPanel.state()?.workerState==="paused"'),'monitor initially paused');
  assert.equal(await ev('Array.from(document.querySelector("#flagPanel h2").childNodes).filter(n=>n.nodeType===Node.TEXT_NODE).map(n=>n.textContent).join("").trim()'),'플래그');
  await ev(`Watchlist.reset();Watchlist.addSymbol('005930.KS','삼성전자');Watchlist.addGroup('다른 그룹');Watchlist.addSymbol('005930.KS','삼성전자');Watchlist.addSymbol('AAPL','애플');Watchlist.addSymbol('BTC-USD','비트코인');window.__originalWatch=localStorage.getItem('cf_watchlists_v1');document.getElementById('monitorImport').click();void 0`);
  await until(()=>ev('!document.getElementById("monitorPreview").hidden'),'import preview');
  assert.match(await ev('document.getElementById("monitorPreviewText").textContent'),/저장 후 2종목.*중복 1.*BTC-USD/);
  assert.equal((await request(URL,'/api/monitor/status')).items.length,0,'preview wrote settings');
  await ev('document.getElementById("monitorImportSave").click();void 0');
  await until(()=>ev('MonitorPanel.state()?.items.length===2'),'persist imported list');
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")===__originalWatch'),true,'import destroyed local list');
  assert.equal(await ev('document.getElementById("monitorImport").disabled'),true,'one time import');
  await ev('document.querySelector("#monitorRows select").value="focus";document.querySelector("#monitorRows select").dispatchEvent(new Event("change"));void 0');
  await until(()=>ev('MonitorPanel.state()?.items[0].profile==="focus"'),'focus profile');
  const paused=await cli(['monitor','status']);assert.equal(paused.code,0,paused.error);assert.equal(paused.data.enabled,false);
  await ev('document.getElementById("monitorToggle").click();void 0');
  await until(async()=>{const s=await request(URL,'/api/monitor/status');return s.enabled&&s.items.every(r=>r.lastSuccessAt);},'server collection');
  await ev('void MonitorPanel.poll();if(S.autoRef)document.getElementById("btnAuto").click();void 0');
  assert.equal((await request(URL,'/api/monitor/status')).enabled,true,'screen auto disabled server monitoring');
  for(const width of [1280]){
    await cmd('/window/rect','POST',{width,height:1000});await reveal('monitorPanel');
    assert.equal(await ev('document.documentElement.scrollWidth<=innerWidth'),true,'monitor overflow');await captureSection('monitorPanel','monitor-panel-'+width);
  }
  // Navigate away: server still receives a close job and stores an event.
  await cmd('/url','POST',{url:URL+'/api/health'});
  await config({now:'2026-09-07T12:00:00+00:00'});
  await until(async()=>{const s=await request(URL,'/api/monitor/status');return s.items.find(r=>r.symbol==='005930.KS')?.status==='confirmed-history';},'headless close confirmation');
  const events=await request(URL,'/api/monitor/events');assert(events.events.some(e=>e.symbol==='005930.KS'&&e.eventType==='confirmed'));
  const one=events.events.find(e=>e.symbol==='005930.KS'&&e.type==='bull-flag'&&e.eventType==='confirmed');assert(one);
  const shown=await cli(['events','show','--id',one.eventId]);assert.equal(shown.code,0,shown.error);assert.equal(shown.data.event.geometry.kind,'channel');
  const p=await cli(['monitor','pause']);assert.equal(p.code,0,p.error);assert.equal(p.data.enabled,false);
  await cmd('/url','POST',{url:'about:blank'});await navigate();await ev('void MonitorPanel.poll();void 0');
  await until(()=>ev('MonitorPanel.state()?.enabled===false'),'paused view restoration');
  await until(()=>ev('document.querySelectorAll("#monitorEvents button").length>0'),'stored events shown');
  await checkErrors();evidence.push({scenario:'Grouped Flag category; server monitor preview/merge, separate controls, headless close event, cached CLI and desktop layout'});
}

async function triangleScenario(){
  await config({reset:true,triangles:true,triangleBreakout:false,now:'2026-09-07T06:00:00+00:00'});await navigate();await ev('if(!S.autoRef)document.getElementById("btnAuto").click();void 0');
  // Earlier watchlist scenarios persist AAPL, whose session is closed at this
  // fixture time. Select the KR session explicitly for provisional assertions.
  await view('005930.KS','3M','latest','D');
  await until(()=>ev('TrianglePanel.current().patterns.some(p=>p.status==="forming")'),'neutral forming triangle');
  await until(()=>ev('document.querySelector("#chart polygon[data-pattern]")?.getAttribute("fill")===ChartTheme.colors.patternNeutralFill'),'neutral triangle fill');
  await config({reset:true,triangles:true,now:'2026-09-07T06:00:00+00:00'});await ev('void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('TrianglePanel.current().patterns.some(p=>p.status==="breakout-pending")'),'provisional triangle');
  assert.equal(await ev('TrianglePanel.current().events.length'),0,'provisional event');
  await ev('document.getElementById("btnAuto").click();renderSummary();void 0');
  assert.equal((await ev('TrianglePanel.current()')).status,'paused');
  await ev('document.getElementById("btnAuto").click();void 0');await until(()=>ev('!S.refreshing'),'resume triangle');
  await config({now:'2026-09-07T12:00:00+00:00'});await ev('__setClock("2026-09-07T12:00:00+00:00");void __CF.refreshLive({reason:"manual"})');
  await until(()=>ev('!S.refreshing&&TrianglePanel.current().patterns.some(p=>p.status==="confirmed")'),'triangle confirmed');
  let model=await ev('TrianglePanel.current()');assert.equal(model.patterns[0].type,'ascending-triangle');assert.equal(model.patterns[0].direction,'up');
  sameComputedModel(done(await cli(['inspect'])).triangles,model);
  const cached=await cli(['patterns','--symbol','005930.KS','--kind','triangle']);assert.equal(cached.code,0,cached.error);assert.equal(cached.data.ruleVersion,'triangle-d-v2');
  await clickControl('triangleFit');await ev('document.getElementById("chart").scrollIntoView({block:"start"});void 0');
  await until(()=>ev('document.querySelector("#chart polygon[data-pattern]")?.getAttribute("points").split(" ").length===3'),'three projected vertices');
  assert.equal(await ev('document.querySelectorAll("#chart .patternUnderlay").length'),1,'multiple chart overlays');
  const before=await ev('document.querySelector("#chart polygon[data-pattern]").getAttribute("points")');
  await ev('__CF.setRange("2026-08-10","2026-09-07");void 0');
  await until(()=>ev(`document.querySelector('#chart polygon[data-pattern]')?.getAttribute('points')!==${JSON.stringify(before)}`),'triangle zoom coordinates');
  assert.deepEqual(await ev('TrianglePanel.current()'),model,'zoom changed triangle evidence');
  await clickControl('triangleFit');await pause(250);
  const diag=await ev('({model:TrianglePanel.selected(),range:chart.timeScale().getVisibleLogicalRange(),bars:frameOf(curSym()).candles.length,points:document.querySelector("#chart polygon[data-pattern]").getAttribute("points")})');
  fs.writeFileSync(path.join(LOGS,'triangle-coordinates.json'),JSON.stringify(diag,null,2));
  const vertices=diag.points.split(' ').map(p=>p.split(',').map(Number));
  const plotWidth=await ev('document.getElementById("chart").clientWidth-chart.priceScale("right").width()');
  assert(vertices[1][0]-vertices[0][0]>plotWidth*.7,'future apex collapsed at chart edge');
  await screenshot('triangle-auto-overlay');
  // The apex can move inside the available history after several new bars.
  // v5 then returns 0 for a fractional index; interpolate integer neighbors.
  const interior=await ev(`(()=>{
    const p=structuredClone(TrianglePanel.selected()),rows=frameOf(curSym()).candles;
    const base=rows.findIndex(r=>r.time===p.geometry.points[1].anchorTime),idx=rows.length-1.5;
    p.patternId='interior-apex-regression';p.geometry.points[1].logicalOffset=idx-base;
    FlagPanel.overlay().set(p);
    const x=chart.timeScale().logicalToCoordinate(Math.floor(idx)),next=chart.timeScale().logicalToCoordinate(Math.ceil(idx));
    return {raw:chart.timeScale().logicalToCoordinate(idx),expected:x+.5*(next-x)};
  })()`);
  assert.equal(interior.raw,0,'regression must reproduce integer-only library coordinates');
  await until(()=>ev('Boolean(document.querySelector("#chart polygon[data-pattern=interior-apex-regression]"))'),'interior fractional apex');
  const interiorX=await ev('Number(document.querySelector("#chart polygon[data-pattern=interior-apex-regression]").getAttribute("points").split(" ")[1].split(",")[0])');
  assert(Math.abs(interiorX-interior.expected)<.001,'interior apex collapsed to screen left');
  await screenshot('triangle-interior-apex');await ev('FlagPanel.update();void 0');
  await ev('document.getElementById("patternAreaFamily").value="flag";document.getElementById("patternAreaFamily").dispatchEvent(new Event("change"));void 0');
  await until(()=>ev('!document.querySelector("#chart polygon[data-pattern]")'),'category flag clears triangle');
  await ev('FlagPanel.selectArea("triangle");void 0');
  const event=model.events.find(e=>e.eventType==='confirmed');assert(event);
  const shown=await cli(['events','show','--id',event.eventId]);assert.equal(shown.code,0,shown.error);
  await ev(`void PatternPanel.openEvent(${JSON.stringify(event)})`);await until(()=>ev('document.querySelector("#patternSnapshotChart polygon[data-pattern]")'),'frozen triangle');
  samePatternSnapshot(await ev('PatternPanel.snapshot()'),shown.data);await pause(200);await screenshot('triangle-snapshot');await ev('document.getElementById("patternClose").click();__CF.select("2026-07-20");void 0');
  assert.equal((await ev('TrianglePanel.current()')).patterns.length,0,'historical triangle leak');
  await ev('__CF.setTF("W");void 0');assert.equal((await ev('TrianglePanel.current()')).status,'unsupported');
  await ev('__CF.setTF("D");__CF.select(null);void 0');
  for(const kind of ['descending','symmetrical']){
    await config({reset:true,triangles:true,triangleKind:kind,triangleDirection:'down',now:'2026-09-07T12:00:00+00:00'});
    await ev('void __CF.refreshLive({reason:"manual"})');
    await until(()=>ev(`!S.refreshing&&TrianglePanel.current().patterns.some(p=>p.type==='${kind}-triangle'&&p.direction==='down')`),'actual '+kind);
  }
  for(const width of [1280]){
    await cmd('/window/rect','POST',{width,height:1000});await reveal('trianglePanel');
    assert.equal(await ev('document.documentElement.scrollWidth<=innerWidth'),true,'triangle overflow');await captureSection('trianglePanel','triangle-panel-'+width);
  }
  await checkErrors();evidence.push({scenario:'Actual ascending/descending/symmetrical triangle, both directions, fractional apex, one overlay, historical/TF/freshness guards and immutable UI/CLI basis'});
}

async function indicatorScenario(){
  await config({reset:true,triangles:true,now:'2026-09-07T12:00:00+00:00'});await navigate();await view('005930.KS','3M','latest','D');
  await ev('Watchlist.reset();if(S.autoRef)document.getElementById("btnAuto").click();void 0');
  await cmd('/window/rect','POST',{width:1280,height:1100});
  assert.equal(await ev('document.querySelectorAll("#chartLegend [data-status]").length'),7);
  assert(await ev('document.getElementById("analysisDialog").contains(document.getElementById("chartLegend"))'),'legend belongs to analysis dialog');
  assert.match(await ev('document.getElementById("chartLegend").textContent'),/상승 흐름.*최근 10봉 저점 아래.*고점 접근/);
  let baseline=await ev('IndicatorPanel.current()');assert.equal(baseline.kind,'rsi');
  assert.equal(baseline.value,await ev('frameOf(curSym()).state[asOfIdx()].rsi14'));assert.equal(baseline.status,'ready');
  sameComputedModel(done(await cli(['inspect'])).indicator,baseline);
  const count=(await trace()).events.filter(e=>e.kind==='received').length;
  for(const kind of ['atr','volume','rsi']){
    await ev(`document.getElementById('indicatorChoice').value='${kind}';document.getElementById('indicatorChoice').dispatchEvent(new Event('change'));void 0`);
    const data=await ev('IndicatorPanel.current()');assert.equal(data.kind,kind);
    assert.equal(data.value,await ev(kind==='volume'?'frameOf(curSym()).candles[asOfIdx()].volume':`frameOf(curSym()).state[asOfIdx()].${kind}14`));
    await until(()=>ev('Math.abs(IndicatorPanel.chart().timeScale().getVisibleLogicalRange().from-chart.timeScale().getVisibleLogicalRange().from)<.001'),'range alignment');
  }
  assert.equal((await trace()).events.filter(e=>e.kind==='received').length,count,'indicator selection fetched candles');
  await pause(200); // Let the final series replacement complete its layout frame.
  const before=await ev('IndicatorPanel.current()');await ev('__CF.setRange("2026-08-10","2026-09-07");void 0');
  await until(()=>ev('Math.abs(IndicatorPanel.chart().timeScale().getVisibleLogicalRange().from-chart.timeScale().getVisibleLogicalRange().from)<.001'),'main to indicator zoom');
  assert.deepEqual(await ev('IndicatorPanel.current()'),before,'zoom altered indicator basis');
  await ev('chart.timeScale().setVisibleLogicalRange({from:34,to:59});void 0');
  await until(()=>ev('Math.abs(IndicatorPanel.chart().timeScale().getVisibleLogicalRange().from-34)<.001'),'indicator follows main pan');
  const historic=await ev('frameOf(curSym()).candles[45].time');await ev(`__CF.select(${JSON.stringify(historic)});void 0`);
  assert.equal((await ev('IndicatorPanel.current()')).basisTime,historic);assert.equal((await ev('IndicatorPanel.current()')).value,await ev('frameOf(curSym()).state[45].rsi14'));
  await ev('__CF.select(null);void 0');
  const window=await ev('TrianglePanel.current().window');assert.deepEqual(window,{months:3,start:'2026-06-07',end:'2026-09-07'});
  // Old structure must not reappear on a six-month chart, even from an older server.
  await ev('window.__triSaved=structuredClone(curSym().triangleAnalysis);curSym().triangleAnalysis.timeline.at(-1).patterns[0].structureStartTime="2026-06-06";TrianglePanel.render();void 0');
  assert.equal(await ev('TrianglePanel.current().patterns.length'),0);await until(()=>ev('!document.querySelector("#chart polygon[data-pattern]")'),'old geometry cleared');
  await ev('curSym().triangleAnalysis=__triSaved;TrianglePanel.render();void 0');await clickControl('triangleFit');
  for(const width of [1280]){
    await cmd('/window/rect','POST',{width,height:1100});await captureSection('chartLegend','indicator-legend-detail-'+width);await pause(300);
    await until(()=>ev('Math.abs(IndicatorPanel.chart().timeScale().getVisibleLogicalRange().from-chart.timeScale().getVisibleLogicalRange().from)<.001'),'responsive indicator period');
    fs.writeFileSync(path.join(LOGS,'indicator-range-'+width+'.json'),JSON.stringify(await ev('({main:chart.timeScale().getVisibleLogicalRange(),indicator:IndicatorPanel.chart().timeScale().getVisibleLogicalRange(),mainX:chart.timeScale().logicalToCoordinate(66),indicatorX:IndicatorPanel.chart().timeScale().logicalToCoordinate(66)})'),null,2));
    assert(await ev('document.documentElement.scrollWidth<=innerWidth'),'indicator/legend overflow');
    const ratio=await ev('document.getElementById("chart").clientWidth/document.getElementById("chart").clientHeight');assert(ratio>1.5&&ratio<3,'wide chart row');
    await screenshot('indicator-legend-'+width);
    await ev('document.getElementById("indicatorPanel").scrollIntoView({block:"start"});void 0');await screenshot('indicator-panel-'+width);
  }
  await ev('document.getElementById("indicatorChoice").value="none";document.getElementById("indicatorChoice").dispatchEvent(new Event("change"));void 0');
  assert.equal(await ev('IndicatorPanel.current().status'),'hidden');assert(await ev('document.getElementById("indicatorBody").hidden'));
  assert.equal(await ev('getComputedStyle(document.getElementById("indicatorBody")).display'),'none','hidden wins over flex layout');
  await ev('document.getElementById("indicatorChoice").value="rsi";document.getElementById("indicatorChoice").dispatchEvent(new Event("change"));__CF.setTF("W");void 0');
  assert.equal((await ev('IndicatorPanel.current()')).basisTime,await ev('frameOf(curSym()).candles.at(-1).time'));
  await ev('__CF.setTF("M");void 0');assert.equal((await ev('IndicatorPanel.current()')).status,'insufficient-data');assert.equal((await ev('IndicatorPanel.current()')).value,null);
  await checkErrors();evidence.push({scenario:'Three-month pattern window and circle legend; RSI/ATR/volume, cached values, fixed basis, shared viewport, TF guards and desktop layout'});
}

async function technicalScenario(){
  await config({reset:true,triangles:true,now:'2026-09-07T12:00:00+00:00'});await navigate();await view('005930.KS','3M','latest','D');
  await ev('S.autoRef=false;void 0');
  await until(()=>ev('!S.refreshing'),'initial indicator requests settled');
  const original=await ev('JSON.stringify([frameOf(curSym()).candles,frameOf(curSym()).marks,currentObs().model,TrianglePanel.current()])');
  const count=(await trace()).events.filter(e=>e.kind==='received').length;
  const choosePrice=kind=>ev(`document.getElementById('priceIndicatorChoice').value='${kind}';document.getElementById('priceIndicatorChoice').dispatchEvent(new Event('change'));void 0`);
  const chooseAux=kind=>ev(`document.getElementById('indicatorChoice').value='${kind}';document.getElementById('indicatorChoice').dispatchEvent(new Event('change'));void 0`);
  for(const kind of ['ema','bollinger','sma','none','ema','bollinger']){
    await choosePrice(kind);const s=await ev('PriceIndicators.current()');assert.equal(s.kind,kind);assert.equal(s.status,kind==='none'?'hidden':kind==='bollinger'?'ready':'partial-data');
    sameComputedModel(done(await cli(['inspect'])).priceIndicators,s);
    if(kind!=='none')assert.equal(await ev('PriceIndicators.series().filter(s=>s.options().visible).length'),kind==='bollinger'?3:4);
    else assert.equal(await ev('getComputedStyle(document.getElementById("priceIndicatorReadout")).display'),'none','hidden price values stay hidden in the new layout');
  }
  await chooseAux('macd');const macd=await ev('IndicatorPanel.current()');assert.equal(macd.status,'ready');
  sameComputedModel(done(await cli(['inspect'])).indicator,macd);
  assert.equal(await ev('IndicatorPanel.series().signal.options().visible'),true);assert.equal(await ev('IndicatorPanel.series().histogram.options().visible'),true);
  await until(()=>ev('Math.abs(IndicatorPanel.series().line.priceToCoordinate(IndicatorPanel.current().value)-IndicatorPanel.series().line.priceToCoordinate(0))>20'),'MACD must release RSI fixed 0–100 scale');
  assert.equal(await ev('document.getElementById("indicatorSignal").textContent'),macd.signalValue.toLocaleString('ko-KR',{maximumFractionDigits:4}));
  assert.equal((await trace()).events.filter(e=>e.kind==='received').length,count,'indicator selection requested candles');
  assert.equal(await ev('JSON.stringify([frameOf(curSym()).candles,frameOf(curSym()).marks,currentObs().model,TrianglePanel.current()])'),original,'display changed original strategy or pattern judgment');
  await pause(200);
  const basis=await ev('[PriceIndicators.current(),IndicatorPanel.current()]');
  await ev('chart.timeScale().setVisibleLogicalRange({from:40,to:66});void 0');
  await until(()=>ev('Math.abs(IndicatorPanel.chart().timeScale().getVisibleLogicalRange().from-40)<.001'),'MACD range follows main');
  assert.deepEqual(await ev('[PriceIndicators.current(),IndicatorPanel.current()]'),basis,'zoom changed indicator basis');
  await ev('__CF.select(frameOf(curSym()).candles[40].time);void 0');
  assert.equal(await ev('PriceIndicators.current().basisTime'),await ev('IndicatorPanel.current().basisTime'));
  assert(await ev('PriceIndicators.series().every(s=>s.data().slice(41).every(p=>p.value===undefined))'),'future price overlay values');
  assert(await ev('Object.values(IndicatorPanel.series()).every(s=>s.data().slice(41).every(p=>p.value===undefined))'),'future MACD values');
  await choosePrice('ema');assert.equal(await ev('PriceIndicators.current().status'),'partial-data');
  await ev('__CF.select(null);window.__savedConfirmed=frameOf(curSym()).confirmed;frameOf(curSym()).confirmed=false;__CF.render(false);void 0');
  assert.equal(await ev('PriceIndicators.current().status'),'paused');assert.equal(await ev('IndicatorPanel.current().status'),'paused');
  await ev('frameOf(curSym()).confirmed=__savedConfirmed;S.lastErr={kind:"fixture"};__CF.render(false);void 0');
  assert.equal(await ev('PriceIndicators.current().status'),'paused');assert.equal(await ev('IndicatorPanel.current().status'),'paused');
  await ev('S.lastErr=null;__CF.render(false);void 0');
  const geometry=[];
  for(const width of [1280]){
    await cmd('/window/rect','POST',{width,height:1100});
    for(const kind of ['ema','bollinger']){
      await choosePrice(kind);await reveal('priceIndicatorPanel');await pause(250);
      assert(await ev('document.documentElement.scrollWidth<=innerWidth'),'price indicator overflow');await captureSection('priceIndicatorPanel','technical-'+kind+'-'+width);
      await captureSection('priceIndicatorReadout','technical-readout-'+kind+'-'+width);
    }
    await ev('document.getElementById("indicatorPanel").scrollIntoView({block:"start"});void 0');await pause(200);
    await until(()=>ev('Math.abs(IndicatorPanel.chart().timeScale().getVisibleLogicalRange().from-chart.timeScale().getVisibleLogicalRange().from)<.001'),'MACD responsive range');
    assert(await ev('document.documentElement.scrollWidth<=innerWidth'),'MACD overflow');
    const g=await ev('({main:chart.timeScale().getVisibleLogicalRange(),aux:IndicatorPanel.chart().timeScale().getVisibleLogicalRange(),mainX:chart.timeScale().logicalToCoordinate(50),auxX:IndicatorPanel.chart().timeScale().logicalToCoordinate(50),ratio:document.getElementById("chart").clientWidth/document.getElementById("chart").clientHeight})');
    assert(Math.abs(g.mainX-g.auxX)<.1,'MACD candle alignment: '+JSON.stringify(g));assert(g.ratio>1.5&&g.ratio<3,'wide chart row');geometry.push({width,...g});await screenshot('technical-macd-'+width);
  }
  fs.writeFileSync(path.join(LOGS,'technical-ranges.json'),JSON.stringify(geometry,null,2));
  for(const kind of ['rsi','volume','atr','macd']){await chooseAux(kind);assert.equal(await ev('IndicatorPanel.series().signal.options().visible'),kind==='macd');}
  await choosePrice('none');assert.equal(await ev('getComputedStyle(document.getElementById("priceIndicatorReadout")).display'),'none');
  await choosePrice('ema');await ev('__CF.setTF("M");void 0');await until(()=>ev('!S.refreshing'),'monthly indicators');
  assert.equal(await ev('PriceIndicators.current().status'),'insufficient-data');assert.equal(await ev('IndicatorPanel.current().status'),'insufficient-data');
  await checkErrors();evidence.push({scenario:'EMA/MACD/Bollinger selection, fixed basis and future masks, no collection or strategy mutation, pause states, one auxiliary chart and desktop alignment'});
}

async function cachedTriangleReplay(){
  const payload=JSON.parse(fs.readFileSync(process.env.CACHED_TRIANGLE_REPLAY,'utf8'));
  assert(payload.symbol&&payload.triangleAnalysis&&payload.candles.length>30);
  await cmd('/window/rect','POST',{width:1280,height:1100});
  await ev(`S.autoRef=false;LIVE_D[${JSON.stringify(payload.symbol)}]=${JSON.stringify(payload)};S.symbol=${JSON.stringify(payload.symbol)};S.tf='D';S.selectedAsOf=null;S.preset='3M';S.lastErr=null;buildSymList('');__CF.render(true);FlagPanel.selectArea('triangle');document.getElementById('chart').scrollIntoView({block:'start'});void 0`);
  await until(()=>ev('Boolean(document.querySelector("#chart polygon[data-pattern]"))'),'cached triangle replay');
  const result=await ev(`(()=>{
    const f=frameOf(curSym()),p=TrianglePanel.selected(),point=p.geometry.points[1],i=f.candles.findIndex(r=>r.time===point.anchorTime)+point.logicalOffset;
    const x=chart.timeScale().logicalToCoordinate(Math.floor(i)),next=chart.timeScale().logicalToCoordinate(Math.ceil(i));
    return {symbol:S.symbol,bars:f.candles.length,apex:i,lastIndex:f.candles.length-1,raw:chart.timeScale().logicalToCoordinate(i),
      expected:x+(i-Math.floor(i))*(next-x),actual:Number(document.querySelector('#chart polygon[data-pattern]').getAttribute('points').split(' ')[1].split(',')[0]),
      circles:markerLayout.markers.filter(m=>m.shape==='circle').length,
      originalTransitions:obsTransitions(buildObservationSeries(f)).filter(({i})=>f.candles[i].time>=visibleTimes().from).length,
      markers:JSON.stringify(markerLayout.markers)};
  })()`);
  assert(result.apex<result.lastIndex&&!Number.isInteger(result.apex));assert.equal(result.raw,0);
  assert(Math.abs(result.actual-result.expected)<.001);assert(result.circles<result.originalTransitions);
  await ev('for(let i=0;i<50;i++)renderMarkers();void 0');
  assert.equal(await ev('JSON.stringify(markerLayout.markers)'),result.markers,'cached replay accumulated markers');
  await screenshot('cached-triangle-replay');await checkErrors();
  delete result.markers;fs.writeFileSync(path.join(LOGS,'cached-triangle-replay.json'),JSON.stringify(result,null,2));
  evidence.push({scenario:'Cached real bars: interior fractional apex and bounded stable observation dots',...result});
}

async function uiScenario(){
  await config({reset:true,now:'2026-09-07T12:00:00+00:00'});await navigate();
  await view('AAPL','3M','latest','D');
  await ev('S.autoRef=false;void 0');
  await until(()=>ev('!S.refreshing'),'initial requests settled');
  // 종합판단: 허용된 다섯 상태 중 하나이고, 사유와 기준이 함께 표시된다.
  const verdict=await ev(`(()=>{const p=document.getElementById('verdictPanel');
    return {code:p.dataset.verdict,tone:p.dataset.tone,label:document.getElementById('verdictLabel').textContent.trim(),
      reason:document.getElementById('verdictReason').textContent.trim(),
      meta:document.getElementById('verdictMeta').textContent.trim(),
      inPrimary:document.querySelector('.workspacePrimary').contains(p),
      aboveChart:document.getElementById('verdictPanel').getBoundingClientRect().top<document.getElementById('chartWrap').getBoundingClientRect().top};})()`);
  assert(['buy','sell','hold','wait','blocked'].includes(verdict.code),'verdict code');
  assert(['매수','매도','홀드','관망','판단 보류','돌파 대기','관망 · 저점 매수 기회','목표 여유 없음'].includes(verdict.label),'verdict label');
  assert(verdict.reason.length>0,'verdict reason');
  assert(verdict.meta.includes('확정봉')||verdict.meta.includes('잠정'),'verdict meta');
  assert.equal(verdict.inPrimary,true,'verdict lives in the primary column');
  assert.equal(verdict.aboveChart,true,'verdict sits above the chart');
  await until(()=>ev('document.fonts.status==="loaded" && document.fonts.check("14px Pretendard")'),'local font ready');
  const fonts=await ev(`({body:getComputedStyle(document.body).fontFamily,main:chart.options().layout.fontFamily,
    aux:IndicatorPanel.chart().options().layout.fontFamily,
    faces:Array.from(document.fonts).filter(f=>f.family.replaceAll('"','')==='Pretendard').map(f=>f.status),
    local:performance.getEntriesByType('resource').filter(r=>/Pretendard.*\\.woff2/.test(r.name)).map(r=>r.name)})`);
  assert(fonts.body.includes('Pretendard')&&fonts.main.includes('Pretendard')&&fonts.aux.includes('Pretendard'),'UI and both charts use Pretendard');
  assert(fonts.faces.includes('loaded')&&fonts.local.length>0,'actual local font loaded');
  assert(fonts.local.every(url=>new globalThis.URL(url).origin===URL),'font stays on local origin');
  assert(await ev('!document.getElementById("analysisDialog").open && !document.getElementById("settingsDialog").open'),'dialogs start closed');
  assert.equal(await ev('document.getElementById("entryPanel").getBoundingClientRect().height'),0,'analysis stays out of the default screen');
  for(const width of [1280,1440]) {
    await cmd('/window/rect','POST',{width,height:900});await ev('window.scrollTo(0,0);void 0');await pause(250);
    assert(await ev('document.documentElement.scrollWidth<=innerWidth'),'clean desktop width');
    await screenshot('ui-after-'+width);
  }
  await cmd('/window/rect','POST',{width:1280,height:900});
  const roundtripBefore=await screen(),requestsBefore=(await trace()).events.filter(e=>e.kind==='received').length;
  const inputBefore=await ev('document.getElementById("q").value');
  const settingsBefore=await ev('JSON.stringify({auto:S.autoRef,signal:S.signalStrategy,strategies:S.entryStrategies,mode:S.entryMode,showObs:S.showObs,showSig:S.showSig,watchlist:localStorage.getItem("cf_watchlists_v1")})');
  await openWorkspaceDialog('settingsDialog');
  assert(await ev('document.getElementById("settingsDialog").contains(document.activeElement)'),'focus enters settings');
  await reveal('signalStrategy');
  await clickElement('#signalStrategy');
  const selection=await ev('document.getElementById("signalStrategy").value');
  const select=(await cmd('/element','POST',{using:'css selector',value:'#signalStrategy'})).value['element-6066-11e4-a52e-4f735466cecf'];
  await cmd(`/element/${select}/value`,'POST',{text:selection,value:[selection]});
  await cmd(`/element/${select}/value`,'POST',{text:'\uE007',value:['\uE007']});
  await screenshot('ui-after-settings-1280');await closeWorkspaceDialog(true);
  assert.equal(await ev('document.activeElement.id'),'openSettings','Escape restores settings trigger');
  await openWorkspaceDialog('analysisDialog');
  assert(await ev('document.getElementById("analysisDialog").contains(document.activeElement)'),'focus enters analysis');

  // 세부항목은 기본으로 접혀 있고, 펼치면 내용이 보인다.
  const collapsed=await ev(`Array.from(document.querySelectorAll('details.detailGroup')).map(d=>({id:d.id,open:d.open}))`);
  assert(collapsed.length>=3,'detail groups exist');
  assert(collapsed.every(d=>d.open===false),'detail groups start collapsed');
  assert(await ev(`['groupEntry','groupPatterns','groupEvidence'].every(id=>{const el=document.getElementById(id);return el.parentElement===document.querySelector('#analysisDialog > .dialogBody')&&!el.parentElement.closest('details');})`),'detail groups are independent siblings');
  await ev(`document.querySelectorAll('details.detailGroup').forEach(d=>{d.open=true});void 0`);
  await pause(300);
  const expanded=await ev(`(()=>{const box=document.getElementById('priceZonesBody');
    return {open:Array.from(document.querySelectorAll('details.detailGroup')).every(d=>d.open),
      entryVisible:document.getElementById('entryPanel').getBoundingClientRect().height>0,
      zonesText:document.getElementById('priceZonesSummary').textContent,
      zoneItems:box.querySelectorAll('.zoneList li').length,
      groups:box.querySelectorAll('.zoneGroup').length,
      overflow:document.documentElement.scrollWidth>window.innerWidth};})()`);
  assert.equal(expanded.open,true,'all detail groups open');
  assert.equal(expanded.entryVisible,true,'entry detail renders when opened');
  const zones=await ev(`(()=>{const f=frameOf(curSym()),o=currentObs();
    let built=null,err=null;try{built=PriceZones.build(f.candles,o?o.oi:f.candles.length-1);}catch(e){err=String(e);}
    return {summary:document.getElementById('priceZonesSummary').textContent,
      obsIndex:o?o.oi:null,candles:f.candles.length,built:built?{gaps:built.gaps.length,levels:built.levels.length,clusters:built.clusters.length}:null,err};})()`);
  assert(expanded.zonesText.length>0,'price zones summary');
  assert(expanded.groups>=1,'price zone groups '+JSON.stringify(zones));
  // 합성 봉으로 실제 브라우저에서 갭·지지저항 계산까지 확인한다(모의 자료는 추세가 매끄러워 0건일 수 있다).
  const synth=await ev(`(()=>{const cs=[];for(let i=0;i<60;i++){const t=Date.UTC(2026,0,1)/1000+i*86400;
      let c=100+Math.sin(i/2.4)*5;if(i===20)c=118;if(i===21)c=120;
      cs.push({time:t,open:c-1,high:c+1.5,low:c-1.5,close:c,volume:i===5?8000:1000});}
    const out=PriceZones.build(cs,59);const g=out.gaps.find(x=>x.dir==='up');
    return {gaps:out.gaps.length,levels:out.levels.length,clusters:out.clusters.length,
      gapLow:g?g.low:null,gapHigh:g?g.high:null};})()`);
  assert(synth.gaps>=1&&synth.levels>=1&&synth.clusters>=1,'synthetic zones '+JSON.stringify(synth));
  assert(synth.gapHigh>synth.gapLow,'gap bounds ordered');
  assert.equal(expanded.overflow,false,'expanded page fits desktop width');
  await ev('document.getElementById("priceZonesPanel").scrollIntoView({block:"start"});void 0');
  await pause(200);
  await screenshot('ui-after-details-1280');

  // 표시 선택이 실제 목록에 반영되고, 끄면 계산 결과는 유지된다.
  const before=await ev('document.querySelectorAll("#priceZonesBody .zoneList li").length');
  await reveal('zoneShowGaps');await clickElement('#zoneShowGaps');
  const after=await ev(`({items:document.querySelectorAll('#priceZonesBody .zoneList li').length,groups:document.querySelectorAll('#priceZonesBody .zoneGroup').length})`);
  assert(after.items<before||after.groups<expanded.groups,'turning off gaps changes the list');
  await clickElement('#zoneShowGaps');
  assert.equal(await ev('document.querySelectorAll("#priceZonesBody .zoneGroup").length'),expanded.groups,'toggling back restores groups');
  await closeWorkspaceDialog(true);
  assert.equal(await ev('document.activeElement.id'),'openAnalysis','Escape restores analysis trigger');
  const roundtripAfter=await screen();sameSnapshot(stable(roundtripAfter),stable(roundtripBefore));
  assert.deepEqual(roundtripAfter.entry,roundtripBefore.entry,'dialog roundtrip preserves judgment');
  assert.deepEqual(roundtripAfter.visibleRange,roundtripBefore.visibleRange,'dialog roundtrip preserves chart range');
  assert.equal(roundtripAfter.period,roundtripBefore.period,'dialog roundtrip preserves period');
  assert.equal(await ev('JSON.stringify({auto:S.autoRef,signal:S.signalStrategy,strategies:S.entryStrategies,mode:S.entryMode,showObs:S.showObs,showSig:S.showSig,watchlist:localStorage.getItem("cf_watchlists_v1")})'),settingsBefore,'dialog roundtrip preserves settings and saved watchlist');
  assert.equal(await ev('document.getElementById("q").value'),inputBefore,'dialog roundtrip preserves search input');
  assert.equal((await trace()).events.filter(e=>e.kind==='received').length,requestsBefore,'dialogs do not collect prices');
  const duplicateIds=await ev('(()=>{const ids=Array.from(document.querySelectorAll("[id]"),el=>el).filter(el=>!el.closest(".tv-lightweight-charts")).map(el=>el.id);return ids.filter((id,i)=>ids.indexOf(id)!==i);})()');
  assert.deepEqual(duplicateIds,[],'moved controls have unique IDs');
  await ev('paintNet("종목 검색 실패 · 잠시 후 다시 조회하세요");void 0');
  assert(await ev('!document.getElementById("lookupFeedback") && document.getElementById("signalDot").dataset.state==="error" && document.getElementById("signalDot").title.includes("검색 실패")'),'검색 실패는 배너 없이 종목 옆 점과 설명에 표시');
  await ev('paintNet("서버 연결됨");void 0');
  assert(await ev('!document.getElementById("lookupFeedback")'),'조회 상태 가로 배너는 생성하지 않는다');
  await clickElement('#openAnalysis');await closeWorkspaceDialog();
  assert.equal(await ev('document.activeElement.id'),'openAnalysis','close button restores analysis trigger');
  await ev('document.getElementById("chartWrap").focus();void 0');
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE007'},{type:'keyUp',value:'\uE007'}]}]});
  await cmd('/actions','DELETE');
  const keyboardGrounds=await ev('({open:document.getElementById("analysisDialog").open,group:document.getElementById("groupEvidence").open,focus:document.activeElement.id})');
  assert(keyboardGrounds.open&&keyboardGrounds.group,'chart Enter opens visible analysis grounds '+JSON.stringify(keyboardGrounds));
  await closeWorkspaceDialog(true);
  assert.equal(await ev('document.activeElement.id'),'chartWrap','chart Enter then Escape restores chart focus');
  await openWorkspaceDialog('settingsDialog');
  await clickElement('#priceIndicatorPanel [data-help="priceHelp"]');
  assert(await ev('document.getElementById("priceHelp").classList.contains("isOpen") && document.getElementById("priceHelp").getBoundingClientRect().height>0'),'moved price help is visible in settings');
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE00C'},{type:'keyUp',value:'\uE00C'}]}]});await cmd('/actions','DELETE');
  assert(await ev('document.getElementById("settingsDialog").open && !document.getElementById("priceHelp").classList.contains("isOpen")'),'Escape closes help before its parent dialog');
  await closeWorkspaceDialog();
  await checkErrors();
  evidence.push({scenario:'verdict header, collapsed detail groups and price zone toggles',verdict:{code:verdict.code,label:verdict.label},zoneItems:expanded.zoneItems});
  console.log('PASS verdict header, detail group collapse, price zone listing and toggles');
}

async function sellReasonScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  let payload;
  if(process.env.SELL_REASON_REPLAY)payload=JSON.parse(fs.readFileSync(process.env.SELL_REASON_REPLAY,'utf8'));
  else payload=await ev(`(()=>{const f=JSON.parse(JSON.stringify(curSym()));f.symbol='BTC-USD';f.name='비트코인';const n=f.candles.length-1;f.candles[n].close=67138.0938;f.candles[n].low=66535;f.candles[n].open=68238;f.candles[n].high=68360;f.state[n].don_lo=67653.07;f.state[n].sigF='exit';f.state[n].sigC='exit';f.lastConfirmedTime=f.candles[n].time;f.confirmed=true;f.snapshotEligible=true;return f;})()`);
  const at=payload.fetchedAt||'2026-09-07T12:00:00+00:00';
  await config({now:at});
  await ev(`__setClock(${JSON.stringify(at)});S.autoRef=true;LIVE_D['BTC-USD']=${JSON.stringify(payload)};S.symbol='BTC-USD';S.tf='D';S.entryFamily='legacy';S.entryStrategies=['F'];S.selectedAsOf=null;S.lastErr=null;S.preset='3M';buildSymList('');renderAll(true);void 0`);
  await until(()=>ev('document.getElementById("verdictPanel").dataset.verdict==="sell"'),'bitcoin sell verdict');
  const actual=await ev('entryEvaluation(currentObs())'),reason=await ev('document.getElementById("verdictReason").textContent');
  assert(reason.includes('기대가 깨져')&&reason.includes('추가 하락 위험'),'매도 조건이 전략의 기대를 왜 깨는지 설명한다');
  const evidence=await ev('document.getElementById("verdictEvidence").textContent');
  assert(evidence.includes('F 매도 조건:')&&evidence.includes('직전 10봉 저점')&&evidence.includes('<'),'수치 비교는 보조 근거로 표시한다');
  assert(!reason.includes('충돌')&&!reason.includes('거래량'),'not generic collision or invented volume exit');
  const e=actual.exitEvidence.find(x=>x.id==='prior-10-low'&&x.status==='met');assert(e);assert(e.observed<e.reference);
  assert(evidence.includes(await ev(`fmtP(${e.observed})`))&&evidence.includes(await ev(`fmtP(${e.reference})`)),'same price formatter and actual evidence');
  await screenshot('bitcoin-sell-reason-1280');
  const before=await ev('JSON.stringify(frameOf(curSym()))'),range=await ev('chart.timeScale().getVisibleLogicalRange()');
  await ev('VerdictPanel.render(currentObs());void 0');assert.equal(await ev('JSON.stringify(frameOf(curSym()))'),before);assert.deepEqual(await ev('chart.timeScale().getVisibleLogicalRange()'),range);
  const savedVerdict=await ev('document.getElementById("verdictPanel").dataset.verdict');
  await ev('S.lastErr={kind:"provider"};renderAll(false);void 0');
  assert.equal(await ev('document.getElementById("verdictPanel").dataset.verdict'),savedVerdict,'일봉은 저장 봉으로 판단을 유지한다');
  assert((await ev('document.getElementById("verdictMeta").textContent')).includes('저장 봉 기준'));assert(!(await ev('document.getElementById("verdictEvidence").hidden')),'저장 봉 판단의 보조 근거는 유지된다');
  console.log('PASS Bitcoin sell explains selected exit logic and actual values with blocked-state isolation',JSON.stringify({basis:actual.basis,reason}));await checkErrors();
}

async function researchPanelScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  // 호출을 예약한 순간이 아니라 800ms 뒤 서버가 받은 스냅샷을 검사한다.
  const snapshot=await until(()=>request(URL,'/api/signal-snapshot?code=AAPL&tf=D').catch(()=>false),'현재 AAPL 일봉 판단 게시');
  const signature=await ev('window.SignalPublisher && SignalPublisher.last()');
  assert.equal(signature,[snapshot.ticker,snapshot.timeframe,snapshot.as_of,snapshot.verdict.code].join('|'),'차트 판단 스냅샷 게시 서명');
  const basis=await ev('entryEvaluation(currentObs()).basis');assert.equal(snapshot.basis,basis);assert.equal(snapshot.as_of,basis+'T00:00:00Z');
  const sample={available:true,ticker:'AAPL',as_of:'2026-11-14T00:00:00Z',
    coverage:{documents:7,facts:101,events:15},
    metrics:[{id:'revenue-ttm',label:'최근 4분기 매출',value:478834000000,unit:'USD',method:'latest-fiscal-year',period:null},
             {id:'gross-margin-ttm',label:'최근 4분기 매출총이익률',value:48.79,unit:'%',method:'ttm-ratio',period:null}],
    filings:[{form:'10-K',published_at:'2026-10-30T00:00:00Z'}],
    market:{vix:{date:'2026-11-13',close:19.3,change_20d:-3.45,percentile_1y:77.4},
      short_interest:{settlement:'2026-10-30',shares:144791472,days_to_cover:3.36},
      relative:{benchmark:'SPY',sector_etf:'XLK',excess:{63:9.2,252:16.29},sector_excess:{63:21.86,252:22.02}},
      valuation:{price:{date:'2026-11-13',close:356.27},metrics:[{id:'pe-ttm',label:'주가수익비율',value:39.7,unit:'ratio'},{id:'fcf-yield-ttm',label:'잉여현금흐름 수익률',value:2.63,unit:'%'},{id:'market-cap',label:'시가총액(근사)',value:5177380321484.68,unit:'USD'}]}},
    limitations:[],
    chart:{available:true,ticker:'AAPL',timeframe:'D',as_of:'2026-11-14T00:00:00Z',
      verdict:{code:'wait',label:'조건 대기',ruleVersion:'entry-model-v1'},note:'기술적 분석 · 펀더멘털 미반영'},
    analysis:{run_id:'run-test',as_of:'2026-11-14T00:00:00Z',created_at:'2026-11-14T00:10:00Z',
      headline:'매출 기반과 현금창출이 함께 확인됨',summary:'최근 12개월 매출과 현금흐름이 같은 방향임을 확인했습니다.',
      warnings:[],limitations:['시장 기대 자료 없음'],verification:{ok:true},
      history:{run_count:2,due_paths:[{id:'hyp-1',claim:'검증할 경로',verify_by:'2026-10-01'}],
        compare:{previous_run_id:'run-old',current_run_id:'run-test',new_event_count:1,
          new_events:[{headline:'10-Q 공시',published_at:'2026-10-30T00:00:00Z'}],
          metric_changes:[{id:'revenue-ttm',label:'최근 4분기 매출',unit:'USD',previous:400,current:440,delta:40}]}},
      paths:[{claim:'매출 자료가 네 분기 연속 존재한다',status:'candidate',
        steps:[{step:'공시에서 매출 확인',status:'confirmed',note:''},{step:'현금흐름 확인',status:'assumed',note:''}],
        assumptions:['설비투자가 유지된다'],verify_by:'2027-02-01',invalidation:'자료가 사라지면 무효',evidence_count:2}]}};
  sample.analysis.scenarios={status:'ready',reason:'사업 동인별 예시 가정',cases:['bear','base','bull'].map((id,i)=>({
    id,title:['성장 둔화','점진 개선','전환 가속'][i],horizon:'2027-11-14',method:'ev-sales',
    narrative:'매출 전환과 현금 소요를 달리 가정합니다.',drivers:['수주 전환 → 예상 매출 → 자금 소요 → 주당 가치'],
    inputs:{revenue:1e9,multiple:i+2,shares:1e8,net_cash:-1e8},
    assumptions:[{name:'shares',value:1e8,unit:'shares',kind:'assumed',rationale:'자금 조달에 따른 희석 가정',evidence:['fact-test']}],
    evidence:['fact-test'],invalidation:'수주 전환이 두 분기 지연',
    rerating:{direction:i===0?'flat':'expand',rationale:'수주 전환과 반복 매출 비중 변화로 미래 배수를 달리 가정',catalysts:['반복 매출 비중 상승'],risks:['증자와 개발 지연'],evidence:['fact-test']},
    computed:{price:19+i*10,equity_value:1.9e9+i*1e9,enterprise_value:2e9+i*1e9,upside_pct:null,
      current_multiple:2,future_multiple:i+2,counterfactual_price:19,multiple_effect_price:i*10,rerating_note:'과거 실적 배수와 미래 실적 적용을 구분합니다.'}}))};
  await ev('ResearchPanel.load();void 0');
  await until(()=>ev('!ResearchPanel.state.loading'),'기존 자동 요약 읽기 완료');
  await ev(`ResearchPanel.render(${JSON.stringify(sample)});void 0`);
  const state=await ev(`(()=>{const g=document.getElementById('groupResearch');return {inDialog:!!g.closest('#analysisDialog'),body:!document.getElementById('researchBody').hidden,status:document.getElementById('researchStatus').textContent,headline:document.getElementById('researchHeadline').textContent,metrics:document.querySelectorAll('#researchMetrics .researchMetric').length,paths:document.querySelectorAll('#researchPaths .researchPath').length}})()`);
  assert(state.inDialog,'분석 그룹은 상세 창에 있어야 한다');
  assert(state.body,'자료가 있으면 본문을 연다');
  assert(state.status.includes('공시 7건'),'수집 근거 수를 표시한다');
  assert(state.headline.includes('매출 기반')&&state.metrics===2&&state.paths===1,'분석·지표·경로를 그린다');
  assert.equal(await ev('document.querySelectorAll(".researchScenario").length'),3,'하락·기준·상승 금액 시나리오 3개 표시');
  assert((await ev('document.getElementById("researchScenarios").textContent')).includes('희석'));
  assert((await ev('document.getElementById("researchScenariosNote").textContent')).includes('서버가 재계산'));
  assert.equal(await ev(`document.querySelectorAll('#researchMarket .researchMarketItem').length`),8,'VIX·공매도·상대 성과·가치 칩을 표시한다');
  assert.equal(await ev(`document.getElementById('researchHistory').hidden`),false,'이전 분석 비교를 표시한다');
  assert((await ev(`document.getElementById('researchHistoryBody').textContent`)).includes('검증 시점이 지난 경로'));
  assert((await ev(`document.getElementById('verdictMeta').textContent`)).includes('AI 매출 기반과 현금창출'),'상세 메타에 AI 분석 요약');
  const integrated=await ev('document.getElementById("integratedSummary").textContent');
  for(const text of ['매출 기반','조건부 금액','미래 배수','2027-11-14'])assert(integrated.includes(text),'메인 통합 요약 '+text);
  assert(await ev('document.getElementById("integratedSummary").getBoundingClientRect().height>0 && !document.getElementById("integratedSummary").closest("dialog")'),'통합 해석은 상세 밖 메인 카드에 표시');
  assert((await ev('document.getElementById("researchScenarios").textContent')).includes('배수 변화 기여'),'미래 배수 가격 기여 표시');
  await ev('window.scrollTo(0,0);void 0');await screenshot('integrated-summary-main');
  const technicalCode=await ev('document.getElementById("verdictPanel").dataset.verdict');
  await ev('S.lastErr={kind:"provider"};VerdictPanel.render(currentObs());void 0');
  assert.equal(await ev('document.getElementById("integratedSummary").textContent'),integrated,'조회 오류로 차트 판단 유지 중에도 AI 통합 표시');
  assert.equal(await ev('document.getElementById("verdictPanel").dataset.verdict'),technicalCode,'AI는 기술 신호 변경하지 않음');
  await ev('S.lastErr=null;void 0');
  assert.equal(await ev(`!!document.getElementById('researchQuick')`),true,'메인 화면에 AI 분석 버튼이 있어야 한다');
  assert.equal(await ev(`!!document.getElementById('researchRun')`),true,'패널에 AI 분석 실행 버튼이 있어야 한다');
  assert.equal(await ev(`!!document.getElementById('researchImportPath')`),true,'경로 가져오기 버튼이 있어야 한다');
  assert.equal(await ev(`!!document.getElementById('researchForce')`),true,'자료 새로 수집 선택이 있어야 한다');
  assert.equal(await ev(`!!document.getElementById('researchRoot')`),true,'경로 입력이 있어야 한다');
  await ev(`ResearchPanel.renderJob({id:'job-1',ticker:'AAPL',status:'running',steps:[{id:'filings',label:'공시·재무 수집',status:'done'},{id:'analysis',label:'AI 분석·검증',status:'running'}]});void 0`);
  assert((await ev(`document.getElementById('researchJobStatus').textContent`)).includes('분석 중'));
  assert.equal(await ev(`document.getElementById('researchRun').disabled`),true,'실행 중 버튼 잠금');
  await ev(`ResearchPanel.renderJob({id:'job-1',ticker:'AAPL',status:'done',runId:'run-1',steps:[{id:'filings',label:'공시·재무 수집',status:'done'},{id:'analysis',label:'AI 분석·검증',status:'done'}]});void 0`);
  assert((await ev(`document.getElementById('researchJobStatus').textContent`)).includes('분석 완료'));
  await ev(`document.getElementById('researchQuick').click();void 0`);
  await until(()=>ev(`document.getElementById('analysisDialog').open===true`),'analysis dialog open');
  assert.equal(await ev(`document.getElementById('groupResearch').open`),true,'AI 분석 그룹이 열려야 한다');
  await until(()=>ev('!ResearchPanel.state.loading'),'상세 열기 저장 조회 완료');
  await ev(`ResearchPanel.render(${JSON.stringify(sample)});document.getElementById('researchScenarios').scrollIntoView({block:'start'});void 0`);
  assert(await ev('!document.getElementById("researchBody").hidden && document.querySelector(".researchScenario").getBoundingClientRect().height>0'),'시나리오 실제 표시');
  await screenshot('research-panel-1280');
  await ev(`ResearchPanel.render({available:false,ticker:'AAPL',reason:'no-evidence'});void 0`);
  assert(await ev(`document.getElementById('researchBody').hidden`),'자료 없으면 본문을 숨긴다');
  assert((await ev(`document.getElementById('researchStatus').textContent`)).includes('자료'));
  const saved=await ev('document.getElementById("verdictPanel").dataset.verdict');
  await ev('S.lastErr={kind:"provider"};renderAll(false);void 0');
  assert.equal(await ev('document.getElementById("verdictPanel").dataset.verdict'),saved,'일봉 오류는 저장 봉 판단 유지');
  assert((await ev('document.getElementById("verdictMeta").textContent')).includes('저장 봉 기준'));
  console.log('PASS AI 중장기 분석 패널 렌더링·상세 창 배치·자료 없음 상태');await checkErrors();
}

async function intradayLoadingScenario(){
  await config({reset:true});await navigate();
  const payload=await request(URL,'/api/intraday?code=005930.KS&tf=H4');
  await ev(`(()=>{
    window.__intraFetch=window.fetch;window.__intraPayload=${JSON.stringify(payload)};window.__intraMode='hold';
    S.intraProvider='auto';delete LIVE_H4[S.symbol];try{localStorage.removeItem('cf_h4_auto_'+S.symbol);}catch(e){}
    window.fetch=function(input,options){const url=String(input);
      if(url.includes('api/intraday-status?'))return Promise.resolve(new Response(JSON.stringify({symbol:S.symbol,timeframe:'H4',status:'collecting',pages:120,rows:24000,bars:95,targetBars:260}),{status:200,headers:{'Content-Type':'application/json'}}));
      if(url.includes('api/intraday?')){
        if(window.__intraMode==='hold')return new Promise(resolve=>window.__releaseIntra=()=>resolve(new Response(JSON.stringify(window.__intraPayload),{status:200,headers:{'Content-Type':'application/json'}})));
        if(window.__intraMode==='error')return Promise.resolve(new Response(JSON.stringify({error:'provider',message:'fixture failure'}),{status:502,headers:{'Content-Type':'application/json'}}));
        return Promise.resolve(new Response(JSON.stringify(window.__intraPayload),{status:200,headers:{'Content-Type':'application/json'}}));
      }
      return window.__intraFetch(input,options);
    };
    __CF.setTF('H4');
  })()`);
  await until(()=>ev('document.getElementById("intraProgress")?.textContent.includes("120페이지")'),'수집 진행량 표시');
  assert.equal(await ev('S.preset'),'3M','빈 차트 자동 범위 이벤트는 사용자 지정으로 바꾸지 않음');
  await ev('window.__oldQuote=window.__tossQuote;window.__tossQuote=()=>({symbol:S.symbol,price:78123,timestamp:"2026-11-14T09:59:58+09:00"});paintBasis();void 0');
  assert.equal(await ev('document.getElementById("symbolPrice").textContent'),'—','토스 일봉과 만료 시세는 확정 일봉 대체 가격이 아님');
  assert.equal(await ev('document.getElementById("priceChange").textContent'),'','가격 근거 없으면 등락률도 비움');
  await ev('window.__tossQuote=()=>({symbol:"OTHER",price:999,timestamp:"2026-11-14"});paintBasis();void 0');
  assert.equal(await ev('document.getElementById("symbolPrice").textContent'),'—','다른 종목 시세 혼입 차단');
  await ev('window.__tossQuote=window.__oldQuote;paintBasis();void 0');
  assert(await ev('!frameOf(curSym()) && !document.getElementById("chartOverlay").hidden'),'다른 주기 봉을 대신 표시하지 않음');
  await screenshot('intraday-collection-progress');
  await ev('__CF.setTF("D");window.__releaseIntra();void 0');
  await until(()=>ev('!S.refreshing'),'이전 4시간 요청 종료');
  assert.equal(await ev('S.tf'),'D');assert(await ev('document.getElementById("chartOverlay").hidden'),'늦은 응답이 다른 주기 화면을 덮지 않음');
  await ev('window.__intraMode="success";__CF.setTF("H4");void 0');
  await until(()=>ev('!S.refreshing && !!LIVE_H4[S.symbol]'),'정상 H4 표시');
  await ev('window.__intraMode="hold";refreshLive({reason:"manual"});void 0');
  assert(await ev('!!frameOf(curSym()) && document.getElementById("chartOverlay").hidden'),'완성 봉 갱신 중 차트를 덮지 않음');
  await ev('window.__releaseIntra();void 0');await until(()=>ev('!S.refreshing'),'H4 갱신 완료');
  await ev('window.__intraMode="error";refreshLive({reason:"manual"});void 0');await until(()=>ev('!S.refreshing'),'오류 결과');
  assert(await ev('!!frameOf(curSym()) && document.getElementById("chartOverlay").hidden'),'갱신 실패도 저장 차트 보존');
  await ev('window.fetch=window.__intraFetch;IntradayLoading.stop();void 0');await checkErrors();
  console.log('PASS 4시간봉 수집 진행량·빈 범위·늦은 응답·저장 봉 갱신/실패 화면');
}

async function quoteSourceScenario(){
  await config({reset:true});await navigate({liveFixture:true});
  await view('005930.KS','3M','latest','D');
  const price=()=>ev('document.getElementById("symbolPrice").textContent');
  const title=()=>ev('document.getElementById("symbolPrice").title');
  const change=()=>ev('document.getElementById("priceChange").textContent');
  await until(()=>ev('__liveFixture.streams.some(s=>!s.closed&&s.messages.length===4)'),'결정적 SSE 응답 수신');
  await until(async()=>await price()==='100원','확정 일봉 표시');
  assert((await title()).includes('Yahoo 확정 일봉 종가'));
  assert.equal(await change(),'+2.04%');
  for(const kind of ['quote','trade','status']) {
    assert.equal(await ev('__liveFixture.step()'),kind);
    await pause(1100);
    assert.equal(await price(),'100원','REST 가격·캐시·승인은 상단 체결이 아님');
  }
  assert.equal(await ev('__liveFixture.step()'),'trade');
  await until(async()=>await price()==='102원','새 체결 상단 반영');
  assert((await title()).includes('토스 체결'));
  assert.equal(await change(),'+2.00%');
  assert((await ev('document.getElementById("dataHealth").textContent')).includes('실시간 체결'));
  const streamCount=await ev('__liveFixture.streams.length');
  const candles=await ev('JSON.stringify(curSym().candles)');
  for(const tf of ['W','M']) {
    await ev(`__CF.setTF(${JSON.stringify(tf)});void 0`);
    await until(()=>ev(`S.tf===${JSON.stringify(tf)}&&!S.refreshing`),'주기 전환 완료');
    assert.equal(await price(),'102원','주·월봉 전환에도 같은 일봉 기준 체결');
    assert.equal(await change(),'+2.00%');
  }
  assert.equal(await ev('__liveFixture.streams.length'),streamCount,'같은 종목 주기 전환 구독 유지');
  await ev('__liveFixture.setAge(14999);void 0');await pause(1100);
  assert.equal(await price(),'102원','14.999초 허용');
  await ev('__liveFixture.setAge(15000);void 0');
  await until(async()=>await price()==='100원','15.000초 확정 일봉 복귀');
  assert.equal(await change(),'+2.04%');
  assert((await title()).includes('Yahoo 확정 일봉 종가'));
  assert.equal(await ev('JSON.stringify(curSym().candles)'),candles,'체결·만료는 판단 봉 불변');
  // 새 구독으로 새 체결을 받은 뒤 실제 과거 선택 경로를 밟는다.
  await view('AAPL','3M','latest','D');
  await until(()=>ev('__liveFixture.streams.some(s=>!s.closed&&s.messages.length===4)'),'다른 종목 SSE');
  assert.equal(await price(),'$200','종목 전환에 이전 102 혼입 없음');
  await ev('__liveFixture.setAge(0);for(let i=0;i<4;i++)__liveFixture.step();void 0');
  await until(async()=>await price()==='$202','새 종목 새 체결');
  await view('AAPL','3M','2026-08-20','D');
  assert.notEqual(await price(),'$202','과거 선택은 실시간 숫자를 제거');
  assert((await title()).includes('선택 봉 가격'));
  assert((await ev('document.getElementById("dataHealth").textContent')).includes('과거 선택 봉'));
  const events=(await trace()).events;
  assert(events.some(e=>e.kind==='stream'&&e.symbol==='005930.KS')&&events.some(e=>e.kind==='stream'&&e.symbol==='AAPL'),'실제 SSE 시험 응답 경로 통과');
  await checkErrors();
  evidence.push({scenario:'가격 원천: REST→캐시→승인→새 체결, 14999/15000ms, 일·주·월, 과거·다른 종목 격리'});
  console.log('통과: 결정적 SSE 가격 원천·분모·15초 경계·과거·주기·종목 격리');
}

async function priceObservationScenario(){
  await config({reset:true});
  // basisFixture 는 시험 전용 쿼리에서만 계약을 바꾼다. 같은 자료의 state 는 건드리지 않는다.
  const plain=await request(URL,'/api/lookup?code=AAPL');
  const patched=await request(URL,'/api/lookup?code=AAPL&liveFixture=1&basisFixture=1');
  const last=patched.candles.at(-1),prev=patched.candles.at(-2);
  assert.equal(plain.source,'toss');assert.equal(plain.marketSession.state,'closed');
  assert.equal(plain.dailyBasisMeta.reason,'toss-basis-not-supported');assert.equal(plain.dailyBasisMeta.priceScaleVerified,false);
  assert.equal(patched.source,'yfinance');assert.equal(patched.lastConfirmedTime,prev.time);assert.equal(patched.confirmed,false);
  assert.deepEqual(patched.marketSession,{state:'open',scope:'regular',source:'exchange-calendar',sessionDate:last.time});
  const meta=patched.dailyBasisMeta;
  assert.equal(meta.version,1);assert.equal(meta.basisTime,last.time);assert.equal(meta.previousSessionDate,prev.time);
  assert.equal(meta.currency,'USD');assert.deepEqual(meta.session,{calendar:'regular',tz:'America/New_York',state:'open',sessionDate:last.time});
  assert.equal(meta.adjustment.method,'adj_close');assert.equal(meta.adjustment.basisFactor,1);assert.deepEqual(meta.adjustment.actionsSince,[]);
  assert.equal(meta.priceScaleVerified,true);assert.equal(meta.reason,null);
  assert.deepEqual(patched.state,plain.state,'basisFixture 는 state 값을 바꾸지 않는다');
  assert.equal(patched.weekly.dailyBasisMeta,undefined);assert.equal(patched.monthly.dailyBasisMeta,undefined);
  await navigate({liveFixture:true,basisFixture:true});await view('AAPL','3M','latest','D');
  const line=()=>ev(`(()=>{const el=document.getElementById('priceObservationLine');return el?{hidden:el.hidden,text:el.textContent,state:el.dataset.state||null,basis:el.dataset.basis||null}:null;})()`);
  const current=()=>ev('PriceObservationPanel.current()');
  const artifacts=()=>ev(`(()=>{const e=entryEvaluation();if(e)delete e.fetchedAt;return JSON.stringify({candles:frameOf(curSym()).candles,marks:frameOf(curSym()).marks,entry:e});})()`);
  const geometry=()=>ev(`(()=>{const box=id=>{const r=document.getElementById(id).getBoundingClientRect();return {y:Math.round((r.y+scrollY)*100)/100,height:Math.round(r.height*100)/100};};return {chartWrap:box('chartWrap'),indicatorPanel:box('indicatorPanel'),watchlistPanel:box('watchlistPanel')};})()`);
  const step=async kind=>{assert.equal(await ev('__liveFixture.step()'),kind);await pause(150);};
  const newStream=label=>until(()=>ev(`(()=>{const ss=__liveFixture.streams,last=ss.at(-1);return Boolean(last&&!last.closed&&last.messages.length===6&&ss.slice(0,-1).every(s=>s.closed));})()`),label,20000);
  const observed=async label=>{
    await until(async()=>{const c=await current();return Boolean(c&&c.kind==='observed');},label,10000);
    const c=await current();
    await until(async()=>(await line()).text===c.summary,label+' 줄 문구 일치');
    return c;
  };
  const hidden=async label=>{
    await until(async()=>(await line()).hidden,label+' 관찰 줄 숨김',10000);
    const c=await current();
    assert(c===null||c.kind==='unsupported',label+' 관찰 없음/미지원: '+JSON.stringify(c));
    return c;
  };
  await until(()=>ev('S.symbol==="AAPL" && !S.refreshing'),'관찰 기준 종목 적용',20000);
  await newStream('관찰용 결정적 SSE 준비');
  const context=await ev('({symbol:S.symbol,tf:S.tf,selectedAsOf:S.selectedAsOf,family:S.entryFamily,checked:Array.from(document.querySelectorAll("[name=entryStrategy]:checked"),x=>x.value),auto:S.autoRef})');
  assert.deepEqual(context,{symbol:'AAPL',tf:'D',selectedAsOf:null,family:'legacy',checked:['F'],auto:true},'일봉·최신·추세추종·F 단독 문맥');
  const slot=await ev(`(()=>{const el=document.querySelector('.workspaceStatus'),c=getComputedStyle(el);return {height:c.height,minHeight:c.minHeight,rows:c.gridTemplateRows,line:getComputedStyle(document.getElementById('priceObservationLine')).height};})()`);
  assert.equal(slot.height,'72px');assert.equal(slot.minHeight,'72px');assert.equal(slot.rows,'24px 24px 24px');assert.equal(slot.line,'24px');
  evidence.push({scenario:'관찰 어댑터 문맥',windowCurSym:await ev('typeof window.curSym'),bareCurSym:await ev('typeof curSym'),line:await line(),current:await current()});
  // 7·8) 표시 설정의 유리 끄기·켜기와 적용 경계. 유리는 배치와 무관하므로 먼저 확인한다.
  await cmd('/window/rect','POST',{width:1280,height:900});await pause(250);await ev('window.scrollTo(0,0);void 0');
  await openWorkspaceDialog('settingsDialog');
  assert(await ev('document.getElementById("settingsDialog").open'),'표시 설정 열림');
  if(!(await ev('document.getElementById("glassToggle").checked'))){
    await clickElement('#glassToggle');await until(()=>ev('document.getElementById("glassToggle").checked===true'),'유리 켜기');
  }
  await clickElement('#glassToggle');
  await until(()=>ev('document.documentElement.dataset.glass==="off"'),'유리 끄기');
  const off=await ev(`(()=>{const f=getComputedStyle(document.querySelector('.mainTfBar'));return {glass:document.documentElement.dataset.glass||'',filter:f.backdropFilter,stored:localStorage.getItem('cf_glass'),checked:document.getElementById('glassToggle').checked};})()`);
  assert.equal(off.checked,false);assert.equal(off.glass,'off');assert.equal(off.filter,'none');assert.equal(off.stored,'off');
  await closeWorkspaceDialog();
  await ev('window.scrollTo(0,0);void 0');await pause(250);
  assert.equal(await ev('getComputedStyle(document.querySelector(".mainTfBar")).backdropFilter'),'none','유리 끔 조작부 필터 제거');
  await screenshot('glass-off-1280');
  await openWorkspaceDialog('settingsDialog');
  await clickElement('#glassToggle');
  await until(()=>ev('!document.documentElement.dataset.glass && document.getElementById("glassToggle").checked'),'유리 켜기');
  const on=await ev(`(()=>{const f=getComputedStyle(document.querySelector('.mainTfBar'));return {glass:document.documentElement.dataset.glass||'',filter:f.backdropFilter,stored:localStorage.getItem('cf_glass')};})()`);
  assert.equal(on.glass,'');assert.equal(on.stored,'on');assert(on.filter!=='none'&&on.filter.includes('blur'),'유리 복원: '+on.filter);
  await closeWorkspaceDialog();
  await ev('Watchlist.reset();Watchlist.addSymbol("AAPL","Apple");Watchlist.addSymbol("005930.KS","삼성전자");void 0');
  await until(()=>ev('document.querySelectorAll(".wl-row").length>=2'),'관심목록 행');
  const glass=await ev(`(()=>{
    const node=s=>document.querySelector(s);
    const style=s=>getComputedStyle(node(s));
    const surface=s=>{let n=node(s);for(;n;n=n.parentElement){const c=getComputedStyle(n).backgroundColor;const m=c.match(/^rgba?\\(([^)]+)\\)$/);if(!m)continue;const p=m[1].split(',').map(Number);const a=p.length>3?p[3]:1;if(a>0)return {color:c,alpha:a,node:n.id?('#'+n.id):(n.className?String(n.className).split(' ')[0]:n.tagName)};}return null;};
    return {controls:['.mainTfBar','.strategyFamilySwitch'].map(s=>({s,filter:style(s).backdropFilter})),
      content:['#chart','#verdictPanel','#entryPanel','#indicatorChart','#watchlistPanel','.wl-row'].map(s=>({s,filter:style(s).backdropFilter,bg:style(s).backgroundColor,surface:surface(s)}))};
  })()`);
  assert(glass.controls.every(x=>x.filter!=='none'&&x.filter.includes('blur')),'조작부 유리 필터: '+JSON.stringify(glass.controls));
  const plainHeader=await ev(`(()=>{const h=document.querySelector('.appHeader'),s=getComputedStyle(h);return {bg:s.backgroundColor,image:s.backgroundImage,shadow:s.boxShadow,filter:s.backdropFilter};})()`);
  assert.equal(plainHeader.image,'none','상단 헤더 그라데이션 박스 없음');
  assert.equal(plainHeader.shadow,'none','상단 헤더 링·그림자 없음');
  assert.equal(plainHeader.filter,'none','상단 헤더 블러 없음');
  for(const x of glass.content){
    assert.equal(x.filter,'none',x.s+' 스크롤 콘텐츠 필터 없음: '+JSON.stringify(x));
    assert(x.surface&&x.surface.alpha===1,x.s+' 불투명 표면: '+JSON.stringify(x));
  }
  await ev('Watchlist.reset();void 0');
  await until(()=>ev('document.querySelectorAll(".wl-row").length===0'),'관심목록 비움');
  evidence.push({scenario:'가격 관찰 유리',off,on,glass});
  // 9) 72px 상태 슬롯의 시작 위치를 세 폭에서 기록하고, 관찰 줄 표시/숨김에도 같은지 본다.
  const start={};
  for(const width of [1024,1280,1440]){
    await cmd('/window/rect','POST',{width,height:900});await pause(250);
    await ev('window.scrollTo(0,0);void 0');start[width]=await geometry();
  }
  const layout=[];
  for(const width of [1024,1280,1440]){
    await cmd('/window/rect','POST',{width,height:900});await pause(250);await ev('window.scrollTo(0,0);void 0');
    assert.deepEqual(await geometry(),start[width],width+'px 관찰 줄 표시 상태 영역 고정');
    await ev('__CF.setTF("W");void 0');await until(()=>ev('S.tf==="W"&&!S.refreshing'),width+'px 주봉');
    await hidden('주봉');
    assert.deepEqual(await geometry(),start[width],width+'px 관찰 줄 숨김 상태 영역 고정');
    await ev('__CF.setTF("D");void 0');await until(()=>ev('S.tf==="D"&&!S.refreshing'),width+'px 일봉');
    assert.deepEqual(await geometry(),start[width],width+'px 관찰 복귀 영역 고정');
    layout.push({width,start:start[width]});
  }
  await cmd('/window/rect','POST',{width:1280,height:900});await pause(250);await ev('window.scrollTo(0,0);void 0');
  // 4) 주기·전략군·과거 선택에서는 관찰 줄을 만들지 않는다.
  await ev('__CF.setTF("M");void 0');await until(()=>ev('S.tf==="M"&&!S.refreshing'),'월봉 전환');await hidden('월봉');
  await ev('__CF.setTF("D");void 0');await until(()=>ev('S.tf==="D"&&!S.refreshing'),'일봉 복귀');
  await clickElement('[data-entry-family="low"]');
  await until(()=>ev('S.entryFamily==="low"'),'저점 매수 전환');await hidden('저점 매수');
  await clickElement('[data-entry-family="legacy"]');
  await until(()=>ev('S.entryFamily==="legacy"'),'추세추종 복귀');
  await ev('__CF.select(frameOf(curSym()).candles.at(-20).time);void 0');
  await until(()=>ev('S.selectedAsOf!==null'),'과거 봉 선택');await hidden('과거 선택');
  await ev('__CF.select(null);void 0');await until(()=>ev('S.selectedAsOf===null'),'최신 복귀');
  evidence.push({scenario:'가격 관찰 문맥·영역 고정',layout});
  // 과거 선택은 구독을 닫으므로 새 결정적 SSE를 다시 소비한다.
  await newStream('과거 선택 해제 후 SSE');
  const before=await artifacts();
  const preLine=await line(),preCurrent=await current();
  // 상세 창 관찰 표는 체결 전에도 기준 행을 그린다. 지금 상태를 먼저 기록·캡처한다.
  await openWorkspaceDialog('analysisDialog');
  await ev('document.getElementById("groupEvidence").open=true;void 0');
  await ev('document.getElementById("basisObservation").scrollIntoView({block:"center"});void 0');
  await pause(350);
  const preDetail=await ev(`(()=>{const body=document.getElementById('basisObservationBody');return {inDialog:!!body.closest('#analysisDialog'),table:!!body.querySelector('table.basisObservationTable'),visible:body.getBoundingClientRect().height>0,rows:Array.from(body.querySelectorAll('tr'),tr=>[tr.cells[0].textContent,tr.cells[1].textContent])};})()`);
  assert(preDetail.inDialog&&preDetail.table&&preDetail.visible,'관찰 표는 상세 창 안에 실제로 그려진다');
  await screenshot('basis-observation-1280');
  await closeWorkspaceDialog();await ev('window.scrollTo(0,0);void 0');
  // 1·3·6) 같은 배선에서 온 체결만 관찰로 인정하고, 표시는 봉·표식·판단을 바꾸지 않는다.
  for(const kind of ['quote','trade','status','trade'])await step(kind);
  assert.equal(await artifacts(),before,'관찰 단계가 봉·표식·EntryModel 출력을 바꾸지 않는다');
  assert(preLine&&!preLine.hidden&&preLine.text==='가격 관찰 보류 · 새 체결 대기',`대기 문구 불일치: "${preLine&&preLine.text}" · current=${JSON.stringify(preCurrent)}`);
  assert.equal(preLine.state,'waiting');
  assert.equal(preCurrent.kind,'no-trade');assert.equal(preCurrent.summary,'체결 확인 대기');
  const below=await observed('고점 아래 관찰');
  assert.equal(below.summary,'가격만 관찰 · 직전 20일 고점 아래');
  assert.equal(below.position,'below');assert.equal(below.price,202);
  assert.equal(await ev('document.getElementById("priceObservationLine").dataset.state'),'observed');
  const high=below.basis.high20Next;
  assert(Number.isFinite(high)&&high>0,'모델이 계산한 20봉 고점: '+high);
  // 2) 상세 기준표를 사람이 읽는 문구로 확인한다.
  await openWorkspaceDialog('analysisDialog');
  await ev('document.getElementById("groupEvidence").open=true;void 0');
  await ev('document.getElementById("basisObservation").scrollIntoView({block:"center"});void 0');
  await pause(350);
  const detail=await ev(`(()=>{const body=document.getElementById('basisObservationBody');return {inDialog:!!body.closest('#analysisDialog'),table:!!body.querySelector('table.basisObservationTable'),visible:body.getBoundingClientRect().height>0,rows:Array.from(body.querySelectorAll('tr'),tr=>[tr.cells[0].textContent,tr.cells[1].textContent])};})()`);
  assert(detail.inDialog&&detail.table&&detail.visible,'관찰 표는 상세 창 안에 실제로 그려진다');
  const findRow=key=>detail.rows.find(([k])=>k.includes(key));
  const basisRow=findRow('기준 거래일');
  assert(basisRow&&basisRow[1].includes('2026-09-04')&&basisRow[1].includes('2026-09-03'),'기준 거래일 행: '+JSON.stringify(basisRow));
  const highRow=findRow('20일 고점');
  assert(highRow&&highRow[1]===await ev(`fmtP(${high})`),'20일 고점 행: '+JSON.stringify(highRow));
  const shownRow=detail.rows.find(([k])=>k==='관찰');
  assert(shownRow&&shownRow[1]==='가격만 관찰 · 직전 20일 고점 아래','관찰 행: '+JSON.stringify(shownRow));
  assert.equal(findRow('기존 F 신호')[1],'직전 F 신호 없음');
  const cautionRow=findRow('주의');
  assert(cautionRow&&cautionRow[1].includes('확정되지 않았어요'),'주의 행: '+JSON.stringify(cautionRow));
  assert.equal(findRow('상한 판정'),undefined,'직전 F 신호가 없으면 상한 행이 없다');
  const priceRow=findRow('관찰 가격');
  assert(priceRow&&priceRow[1].includes(await ev(`fmtP(${below.price})`)),'관찰 가격 행: '+JSON.stringify(priceRow));
  await screenshot('basis-observation-1280');
  await closeWorkspaceDialog();await ev('window.scrollTo(0,0);void 0');
  // 5) 자동갱신 OFF: 일시정지 문구만 남기고 가격 비교를 계속하지 않는다.
  await clickElement('#btnAuto');
  await until(()=>ev('S.autoRef===false'),'자동갱신 OFF');
  await until(async()=>{const l=await line();return !l.hidden&&l.text.includes('일시정지');},'관찰 일시정지 문구',5000);
  const paused=await current();
  assert.equal(paused.kind,'paused');assert.equal(paused.summary,'가격 관찰 일시정지');
  assert.equal(paused.price,null);assert.equal(paused.checks.length,0);
  assert.equal((await line()).state,'paused');
  await clickElement('#btnAuto');
  await until(()=>ev('S.autoRef===true'),'자동갱신 ON');
  await until(()=>ev('!S.refreshing'),'자동갱신 재조회');
  await newStream('자동갱신 재개 SSE');
  for(const kind of ['quote','trade','status','trade'])await step(kind);
  await observed('자동갱신 재개 관찰');
  // 6) 경계: 고점과 같음 → 고점 위. 기존 F 신호가 없어 상한 비교는 만들 수 없다.
  await step('trade');
  const equal=await observed('고점 경계 관찰');
  assert.equal(equal.summary,'가격만 관찰 · 직전 20일 고점과 같음');
  assert.equal(equal.position,'equal');
  await step('trade');
  const above=await observed('고점 돌파 관찰');
  assert.equal(above.summary,'가격만 관찰 · 직전 20일 고점 위');
  assert.equal(above.position,'above');assert.equal(above.widthOk,true);
  assert.equal(above.signal,null);assert.equal(above.limit,null);assert.equal(above.aboveLimit,null);
  assert.equal(await artifacts(),before,'가격 단계 변화도 봉·표식·EntryModel 출력 불변');
  const finalLayout=[];
  for(const width of [1024,1280,1440]){
    await cmd('/window/rect','POST',{width,height:900});await pause(250);await ev('window.scrollTo(0,0);void 0');
    const shown=await geometry();
    assert.deepEqual(shown,start[width],width+'px 관찰 표시 후 영역 고정');
    await ev('__CF.setTF("W");void 0');await until(()=>ev('S.tf==="W"&&!S.refreshing'),width+'px 주봉');
    const gone=await geometry();
    assert.deepEqual(gone,start[width],width+'px 관찰 숨김에도 영역 고정');
    await ev('__CF.setTF("D");void 0');await until(()=>ev('S.tf==="D"&&!S.refreshing'),width+'px 일봉');
    assert.deepEqual(await geometry(),start[width],width+'px 관찰 복귀 영역 고정');
    finalLayout.push({width,shown,gone});
  }
  await cmd('/window/rect','POST',{width:1280,height:900});await pause(250);await ev('window.scrollTo(0,0);void 0');
  evidence.push({scenario:'가격만 관찰 UI',preDetail:preDetail.rows,below:below.summary,equal:equal.summary,above:above.summary,paused:paused.summary,detail:detail.rows,finalLayout});
  await checkErrors();console.log('PASS 가격 관찰 줄·상세 기준표·문맥 차단·일시정지·고점 경계·72px 고정·유리 토글/경계');
}

async function detailStatusScenario(){
  await config({reset:true});await navigate();
  await openWorkspaceDialog('analysisDialog');await ev('document.getElementById("groupEntry").open=true;void 0');
  const results=await ev(`(()=>{
    const panel=document.getElementById('entryPanel'),styles=[];
    for(const decision of ['wait','blocked','chase']){
      panel.dataset.decision=decision;
      const css=getComputedStyle(panel);styles.push({decision,bg:css.backgroundColor,border:css.borderLeftColor});
    }
    return styles;
  })()`);
  assert(results.every(s=>s.bg===results[0].bg && s.border===results[0].border),'상세 대기·보류·추격은 노란 박스 없이 같은 중립 배경과 경계선');
  const reason=await ev('({display:getComputedStyle(document.getElementById("entryReason")).display,setup:getComputedStyle(document.getElementById("entrySetup")).display})');
  assert.notEqual(reason.display,'inline');assert.notEqual(reason.setup,'inline','이유와 기준이 붙지 않도록 분리');
  await ev('renderEntryPanel(currentObs());document.getElementById("entryPanel").scrollIntoView({block:"center"});void 0');
  await screenshot('detail-neutral-status');await closeWorkspaceDialog();await checkErrors();
  console.log('PASS 상세 판단 대기·보류·추격 중립 박스와 문단 분리');
}

async function researchCacheScenario() {
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  await until(()=>ev('!ResearchPanel.state.loading'),'초기 분석 조회 완료');
  await ev(`(()=>{
    window.__cacheFetch=window.fetch;window.__cacheReads=[];window.__cachePosts=[];
    window.__cacheHold=false;window.__cacheResolve=null;
    const sample=code=>({contract:'momentum-v1',available:true,ticker:code,as_of:'2026-09-07T00:00:00Z',
      coverage:{documents:1,facts:4,events:0,excerpts:0},metrics:[],filings:[],limitations:[],
      analysis:{run_id:'cached-'+code,headline:code+' 저장 분석',summary:code+' 사업 변화',paths:[],limitations:['예시 근거'],warnings:[],verification:{ok:true}}});
    window.fetch=(url,opts)=>{
      const u=new URL(String(url),location.href),code=u.searchParams.get('code');
      if(u.pathname==='/analyze'){__cachePosts.push(code);throw Error('자동 실행 금지');}
      if(u.pathname==='/analysis-jobs')return Promise.resolve({ok:true,status:200,json:async()=>({ticker:code,job:null})});
      if(u.pathname==='/summary'){
        __cacheReads.push(code);
        if(__cacheHold&&code==='005930.KS')return new Promise(resolve=>{__cacheResolve=()=>resolve({ok:true,status:200,json:async()=>sample(code)});});
        return Promise.resolve({ok:true,status:200,json:async()=>sample(code)});
      }
      return __cacheFetch(url,opts);
    };
  })()`);
  await ev('ResearchPanel.load();void 0');
  await until(()=>ev('document.getElementById("researchHeadline").textContent==="AAPL 저장 분석"'),'저장 AAPL 자동 조회');
  await view('005930.KS','3M','latest','D');
  await until(()=>ev('document.getElementById("researchHeadline").textContent==="005930.KS 저장 분석"'),'종목 전환으로 삼성 저장 분석 조회');
  await ev('window.__cacheHold=true;void 0');
  await view('AAPL','3M','latest','D');
  assert.equal(await ev('document.getElementById("researchHeadline").textContent'),'AAPL 저장 분석');
  await view('005930.KS','3M','latest','D');
  await until(()=>ev('typeof __cacheResolve==="function"'),'늦은 삼성 분석 응답 보류');
  assert.equal(await ev('document.getElementById("researchHeadline").textContent'),'005930.KS 저장 분석','읽기 응답 전 같은 종목 캐시 즉시 사용');
  await view('AAPL','3M','latest','D');
  await ev('__cacheResolve();void 0');
  await until(()=>ev('!ResearchPanel.state.loading'),'현재 AAPL 분석 읽기 완료');
  assert.equal(await ev('document.getElementById("researchHeadline").textContent'),'AAPL 저장 분석','늦은 타 종목 응답은 현재 화면을 덮지 않음');
  assert.equal(await ev('__researchSummary.ticker'),'AAPL');
  assert.deepEqual(await ev('__cachePosts'),[],'저장 분석 읽기와 종목 전환은 AI 실행하지 않음');
  assert((await ev('__cacheReads')).includes('005930.KS'));
  await ev('window.fetch=__cacheFetch;void 0');await checkErrors();
  console.log('PASS 종목별 저장 분석 자동 조회·캐시 즉시 복원·늦은 응답 격리·AI 자동실행 없음');
}

async function lowPriceScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  let payload;
  if(process.env.LOW_PRICE_REPLAY)payload=JSON.parse(fs.readFileSync(process.env.LOW_PRICE_REPLAY,'utf8'));
  else payload=await ev(`(()=>{const f=JSON.parse(JSON.stringify(curSym()));for(const frame of [f,f.weekly,f.monthly].filter(Boolean)){const n=frame.candles.length;frame.candles.forEach((c,i)=>{const k=(n-i)/n*8+.1;c.open=k;c.close=k*.9;c.high=k*1.2;c.low=k*.7;});for(const points of Object.values(frame.lines||{}))if(Array.isArray(points))points.forEach((p,i)=>{if(Number.isFinite(p.value))p.value=10-i/Math.max(1,points.length)*2;});}return f;})()`);
  await ev(`S.autoRef=false;LIVE_D[${JSON.stringify(payload.symbol)}]=${JSON.stringify(payload)};S.symbol=${JSON.stringify(payload.symbol)};S.tf='W';S.entryFamily='low';S.selectedAsOf=null;S.preset='3M';S.lastErr=null;buildSymList('');renderAll(true);void 0`);
  await until(()=>ev('candles.priceScale().options().scaleMargins.bottom<.25'),'adaptive low-price padding');
  const weeklyEntry=await ev('entryEvaluation()');
  assert.notEqual(weeklyEntry.code,'blocked','주봉 저점 매수는 더 이상 미지원 보류가 아니다');

  const before=await ev('JSON.stringify(frameOf(curSym()))'),range=await ev('chart.timeScale().getVisibleLogicalRange()');
  const result=await ev(`(()=>{const H=chart.panes()[0].getHeight(),o=candles.options();return {bottom:candles.coordinateToPrice(H-1),margins:candles.priceScale().options().scaleMargins,auto:candles.priceScale().options().autoScale,borders:[o.upColor===o.borderUpColor,o.downColor===o.borderDownColor],tf:S.tf,close:frameOf(curSym()).candles.at(-1).close};})()`);
  assert(result.auto);assert(result.borders.every(Boolean));assert.equal(result.tf,'W');
  assert(result.margins.bottom>=0&&result.margins.bottom<.25);
  await ev('PriceScaleGuard.current.sync();void 0');await pause(200);
  assert.equal(await ev('JSON.stringify(frameOf(curSym()))'),before);assert.deepEqual(await ev('chart.timeScale().getVisibleLogicalRange()'),range);
  await ev('document.getElementById("chart").scrollIntoView({block:"start"});void 0');await screenshot('low-price-weekly-display');
  console.log('PASS low-price weekly display, source immutability, adaptive padding, candle borders and unsupported explanation',JSON.stringify(result));
  await checkErrors();
}

async function darkStyleScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  await ev('S.autoRef=false;Watchlist.reset();Watchlist.addSymbol("AAPL","Apple");Watchlist.addSymbol("005930.KS","삼성전자");void 0');
  const before=await screen(),range=await ev('chart.timeScale().getVisibleLogicalRange()');
  const contrast=(fg,bg)=>{const rgb=s=>s.match(/[\d.]+/g).slice(0,3).map(Number).map(n=>{n/=255;return n<=.04045?n/12.92:((n+.055)/1.055)**2.4;}),lum=s=>rgb(s).reduce((v,n,i)=>v+n*[.2126,.7152,.0722][i],0),a=lum(fg),b=lum(bg);return (Math.max(a,b)+.05)/(Math.min(a,b)+.05);};
  for(const width of [1024,1280,1440]){
    await cmd('/window/rect','POST',{width,height:1000});await pause(150);
    const style=await ev(`(()=>{const s=getComputedStyle(document.body),p=chart.options(),i=IndicatorPanel.chart().options();return {scheme:s.colorScheme,fg:s.color,bg:s.backgroundColor,sub:getComputedStyle(document.getElementById('symbolCode')).color,overflow:document.documentElement.scrollWidth>innerWidth,chart:p.layout.background.color,chartHost:getComputedStyle(document.getElementById('chart')).backgroundColor,grid:p.grid.vertLines.color,indicator:i.layout.background.color,hasIcon:!!document.getElementById('openSettings').dataset.uiIcon};})()`);
    assert.equal(style.scheme,'dark');assert.equal(style.overflow,false);assert(style.hasIcon);assert(contrast(style.fg,style.bg)>=7,'body contrast');assert(contrast(style.sub,style.bg)>=4.5,'secondary contrast');assert(['#151a22','rgba(0,0,0,0)','rgba(255,255,255,0)','rgba(21,26,34,0)'].includes(style.chart));assert.equal(style.chartHost,'rgb(21, 26, 34)');assert.equal(style.indicator,'#151a22');assert.notEqual(style.grid,'#E5EAF0');
    assert(await ev(`['chartWrap','indicatorChart','patternSnapshotChart'].every(id=>{const e=document.getElementById(id),s=getComputedStyle(e),edge=getComputedStyle(e,'::after');return s.borderRadius==='14px'&&s.overflow==='hidden'&&edge.pointerEvents==='none'&&edge.borderTopWidth==='1px';})`),'rounded clipped chart boundaries with non-interactive outline');
    assert.equal(await ev('getComputedStyle(document.getElementById("chart")).borderRadius'),'14px','main canvas host inherits rounded clipping');
    if(width===1280||width===1440)await screenshot('dark-workspace-'+width);
  }
  await cmd('/window/rect','POST',{width:1280,height:1000});
  for(const [id,shot] of [['settingsDialog','dark-settings-1280'],['analysisDialog','dark-analysis-1280']]){
    await openWorkspaceDialog(id);
    const colors=await ev(`(()=>{const e=document.getElementById(${JSON.stringify(id)}),s=getComputedStyle(e);return {fg:s.color,bg:s.backgroundColor};})()`);assert(contrast(colors.fg,colors.bg)>=7,'dialog contrast');await screenshot(shot);await closeWorkspaceDialog();
  }
  await clickElement('#wlAddSymbol');await screenshot('dark-search-1280');await clickElement('#wlSymbolClose');
  await clickElement('#btnHelp');await screenshot('dark-help-1280');await clickElement('#helpClose');
  const states=await ev(`(()=>{const p=document.getElementById('verdictPanel'),out={};for(const c of ['buy','hold','sell','wait','blocked']){p.dataset.verdict=c;p.dataset.tone=({buy:'up',hold:'accent',sell:'down',wait:'neutral',blocked:'warn'})[c];out[c]=getComputedStyle(document.getElementById('verdictLabel')).color;}VerdictPanel.render(currentObs());return out;})()`);
  assert.equal(new Set(Object.values(states)).size,5,'five semantic verdict states are distinct');
  sameSnapshot(stable(await screen()),stable(before));assert.deepEqual(await ev('chart.timeScale().getVisibleLogicalRange()'),range);
  await checkErrors();console.log('PASS dark desktop surfaces, live chart palette, contrast, semantic verdict colors and unchanged chart');
}

async function asyncPatternScenario(){
  await config({reset:true,asyncPatterns:true,holdPatterns:true});await navigate();
  await until(()=>ev('!S.refreshing && curSym()?.patternJob?.state==="pending"'),'chart response before pattern completion');
  await ev('if(S.autoRef)document.getElementById("btnAuto").click();void 0');
  assert(await ev('frameOf(curSym()).candles.length>100 && document.querySelector("#chart canvas")'),'candles visible while worker held');
  await until(()=>ev('document.getElementById("patternComputeStatus")?.textContent.includes("계산")'),'visible computing status');
  const first=await screen(),range=await ev('chart.timeScale().getVisibleLogicalRange()');
  const job=await ev('curSym().patternJob.id');
  assert.equal(await ev('PatternPanel.current().status'),'computing');
  assert.equal(await ev('PatternPanel.current().levels.length'),0);
  await screenshot('async-pattern-chart-first-1280');
  await config({releasePatterns:true});
  await until(()=>ev('curSym()?.patternJob?.state==="ready" && curSym()?.patternAnalysis?.timeline?.length>0'),'patterns arrive independently');
  assert.equal(await ev('curSym().patternJob.id'),job);
  sameSnapshot(stable(await screen()),stable(first));assert.deepEqual(await ev('chart.timeScale().getVisibleLogicalRange()'),range);
  // 새 소스는 다른 작업이며 이전 작업 결과로 덮이지 않는다.
  await config({holdPatterns:true});
  await ev('requestNewTicker("AAPL");void 0');await until(()=>ev('S.symbol==="AAPL"&&!S.refreshing&&curSym()?.patternJob?.state==="pending"'),'new symbol pending');
  const nextJob=await ev('curSym().patternJob.id');assert.notEqual(nextJob,job);
  await config({releasePatterns:true});await until(()=>ev('curSym()?.patternJob?.state==="ready"'),'new symbol async ready');
  assert.equal(await ev('curSym().patternAnalysis.symbol'),'AAPL');
  // 계산 실패는 가격 오류로 바꾸지 않고, 과거 패턴도 재사용하지 않는다.
  await config({patternJobError:true});await ev('requestNewTicker("AAPL");void 0');
  await until(()=>ev('!S.refreshing&&curSym()?.patternJob?.state==="error"'),'separate calculation error');
  assert(await ev('S.lastErr===null && frameOf(curSym()).candles.length>100 && curSym().patternAnalysis.sourceStatus==="error"'),'chart remains usable after pattern error');
  assert.equal(await ev('PatternPanel.current().levels.length'),0);
  await screenshot('async-pattern-error-1280');
  await config({patternJobError:false,asyncPatterns:false});
  await checkErrors();console.log('PASS chart-first response, async ready without chart reset and isolated calculation errors');
}

async function appleStyleScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  await ev('S.autoRef=false;Watchlist.reset();Watchlist.addSymbol("AAPL","Apple");Watchlist.addSymbol("005930.KS","삼성전자");void 0');
  const before=await screen(),calls=(await trace()).events.filter(e=>e.kind==='received').length;
  for(const width of [1024,1280,1440]){
    await cmd('/window/rect','POST',{width,height:1000});await pause(200);
    const style=await ev(`(()=>{const ids=['btnLookup','btnRefresh','btnAuto','btnHelp','openSettings','openAnalysis','wlAddSymbol','zoomIn','zoomOut'];return {theme:document.documentElement.dataset.uiStyle,overflow:document.documentElement.scrollWidth>innerWidth,icons:ids.map(id=>{const el=document.getElementById(id),p=getComputedStyle(el,'::before');return {id,icon:el.dataset.uiIcon,mask:p.maskImage||p.webkitMaskImage,width:parseFloat(p.width),name:el.getAttribute('aria-label')||el.textContent,bounded:el.scrollWidth<=el.clientWidth+2};}),font:getComputedStyle(document.body).fontFamily};})()`);
    assert.equal(style.theme,'apple');assert.equal(style.overflow,false,'no desktop overflow '+width);assert(style.font.includes('Pretendard'));
    for(const icon of style.icons){assert(icon.icon&&icon.mask.includes('data:image/svg+xml')&&icon.width>0&&icon.name,'local labeled icon '+JSON.stringify(icon));assert(icon.bounded,'icon control fits '+width+' '+JSON.stringify(icon));}
    if(width===1280||width===1440)await screenshot('apple-workspace-'+width);
  }
  await cmd('/window/rect','POST',{width:1280,height:1000});
  await ev('setBusy(true);void 0');assert.equal(await ev('document.getElementById("btnRefresh").dataset.uiIcon'),'refresh');
  assert(await ev('getComputedStyle(document.getElementById("btnRefresh"),"::before").maskImage.includes("data:image/svg+xml")'),'icon survives dynamic text');
  await ev('setBusy(false);void 0');
  await clickElement('#openSettings');await screenshot('apple-settings-1280');await closeWorkspaceDialog();
  await clickElement('#openAnalysis');await screenshot('apple-analysis-1280');await closeWorkspaceDialog();
  await clickElement('#wlAddSymbol');await screenshot('apple-search-1280');await clickElement('#wlSymbolClose');
  await clickElement('.watchManage>summary');await screenshot('apple-management-1280');await ev('document.body.click();void 0');
  const same=stable(await screen());sameSnapshot(same,stable(before));
  assert.equal((await trace()).events.filter(e=>e.kind==='received').length,calls,'styling and dialogs do not collect prices');
  assert(await ev('!performance.getEntriesByType("resource").some(e=>/https?:/.test(e.name)&&new URL(e.name).origin!==location.origin&&(e.initiatorType!=="fetch" || !["127.0.0.1","localhost","[::1]"].includes(new URL(e.name).hostname)))'),'외부 아이콘·글꼴 요청 없음, 별도 로컬 분석 서비스 읽기만 허용');
  await checkErrors();console.log('PASS Apple desktop surfaces, local icons, dynamic labels, dialog states and unchanged chart');
}

async function refinementScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  await ev('S.autoRef=false;Watchlist.reset();void 0');
  const original=await screen();
  for(const width of [1024,1280,1440]){
    await cmd('/window/rect','POST',{width,height:1000});
    await ev(`window.__refineAsOf=S.selectedAsOf;S.selectedAsOf=frameOf(curSym()).candles.at(-1).time;window.__refineName=curSym().name;window.__refineClose=frameOf(curSym()).candles.at(-1).close;curSym().name='매우긴종목이름'.repeat(35);frameOf(curSym()).candles.at(-1).close=123456789.123;paintBasis();void 0`);
    const g=await ev(`(()=>{const p=document.getElementById('symbolPrice'),n=document.getElementById('symTitle'),r=p.getBoundingClientRect();return {price:p.textContent,expected:fmtP(123456789.123),full:p.scrollWidth<=p.clientWidth+1,nameFull:n.title===curSym().name,nameClipped:n.scrollWidth>n.clientWidth,inside:r.right<=innerWidth,overflow:document.documentElement.scrollWidth>innerWidth};})()`);
    assert.equal(g.price,g.expected);assert(g.full&&g.inside&&g.nameFull&&g.nameClipped&&!g.overflow,'large price and long name '+width+' '+JSON.stringify(g));
    if(width===1280)await screenshot('ui-refined-long-name-1280');
    await ev('curSym().name=__refineName;frameOf(curSym()).candles.at(-1).close=__refineClose;S.selectedAsOf=__refineAsOf;paintBasis();void 0');
  }
  await cmd('/window/rect','POST',{width:1280,height:1000});
  // 표시 회귀: fresh 플래그가 아니라 실제 자격·시각을 검사하고 원천 없는 백업을 만들지 않는다.
  await ev('window.__oldQ=window.__tossQuote;window.__refineLast=frameOf(curSym()).candles.at(-1).close;S.autoRef=true;window.__tossQuote=()=>({symbol:S.symbol,price:__refineLast+7.25,kind:"trade",connection:"subscribed",enabled:true,timestamp:new Date(Date.now()).toISOString()});paintBasis();void 0');
  const live=await ev(`(()=>{const p=document.getElementById('symbolPrice'),c=document.getElementById('priceChange');return {price:p.textContent,expected:fmtP(__refineLast+7.25),title:p.title,changeTitle:c.title};})()`);
  assert.equal(live.price,live.expected,'적격 실시간 체결이 상단 가격을 덮는다');
  assert(live.title.includes('토스 체결'),'상단 가격의 실제 출처 표시');
  assert(live.changeTitle.includes('직전 확정 일봉 종가 대비'),'등락률 기준 표시');
  await ev('window.__tossQuote=()=>({symbol:S.symbol,price:__refineLast+7.25,kind:"trade",connection:"subscribed",enabled:true,fresh:true,timestamp:new Date(Date.now()-15000).toISOString()});paintBasis();void 0');
  assert.equal(await ev('document.getElementById("symbolPrice").textContent'),'—','토스 일봉에는 Yahoo 확정 종가 라벨이나 만료 체결을 대입하지 않는다');
  assert(!(await ev('document.getElementById("dataHealth").textContent')).includes('Yahoo 확정'),'실제 원천과 다른 확정 표기 없음');
  await ev('S.autoRef=false;window.__tossQuote=window.__oldQ;paintBasis();void 0');
  await ev(`Watchlist.addGroup('반도체');Watchlist.addSymbol('AAPL','Apple');Watchlist.addSymbol('LONG','아주 긴 관심종목 이름 '.repeat(25));Watchlist.render();void 0`);
  assert(await ev('document.querySelector(".wl-row[data-symbol=AAPL]").getAttribute("aria-current")==="true"'),'selected row distinguished');
  assert.equal(await ev('document.querySelector(".wl-row[data-symbol=LONG] .wl-row-code").textContent'),'LONG');
  assert(await ev('document.documentElement.scrollWidth<=innerWidth'),'long row stays bounded');
  await screenshot('ui-refined-watchlist-1280');
  await ev(`window.__refineGroup=Watchlist.state.activeGroupId;for(let i=0;i<18;i++)Watchlist.addGroup('아주 긴 카테고리 이름 '+i+' '.repeat(2)+'카테고리'.repeat(8));Watchlist.state.activeGroupId=__refineGroup;Watchlist.render();void 0`);
  assert(await ev('document.getElementById("wlGroupStrip").clientHeight<=112 && document.getElementById("wlGroupStrip").scrollHeight>112 && document.documentElement.scrollWidth<=innerWidth'),'many long categories stay in bounded scroll');
  await clickElement('.watchManage>summary');
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE00C'},{type:'keyUp',value:'\uE00C'}]}]});await cmd('/actions','DELETE');
  assert(await ev('!document.querySelector(".watchManage").open && document.activeElement===document.querySelector(".watchManage>summary")'),'menu Escape and focus');
  await clickElement('.watchManage>summary');await ev('document.body.click();void 0');
  assert(await ev('!document.querySelector(".watchManage").open'),'menu outside click');
  await clickElement('#wlAddSymbol');
  assert(await ev('document.getElementById("wlSymbolGroup").textContent.includes("반도체")'),'search identifies target group');
  const input=async text=>ev(`document.getElementById('wlSymbolQ').value=${JSON.stringify(text)};document.getElementById('wlSymbolQ').dispatchEvent(new Event('input'));void 0`);
  await input('AAPL');
  await until(()=>ev('document.querySelector("#wlSymbolList button")?.disabled'),'existing result is disabled');
  await input('삼성');await until(()=>ev('Array.from(document.querySelectorAll("#wlSymbolList li")).some(x=>x.textContent.includes("005930.KS"))'),'new symbol result');
  await screenshot('ui-refined-search-1280');
  const result=await ev('Array.from(document.querySelectorAll("#wlSymbolList li")).findIndex(x=>x.textContent.includes("005930.KS"))');
  await clickElement('#wlSymbolList li:nth-child('+(result+1)+') button');
  assert(await ev('document.querySelectorAll("#wlSymbolList button:disabled").length>0 && document.getElementById("wlSymbolStatus").textContent.includes("추가")'),'added status and duplicate guard');
  await ev(`window.__refineFetch=window.fetch;window.fetch=(url,opts)=>String(url).includes('api/search?')?Promise.resolve({ok:true,json:async()=>({results:[]})}):__refineFetch(url,opts);void 0`);
  await input('AAPL');await until(()=>ev('document.getElementById("wlSymbolStatus").dataset.state==="results"'),'local result survives empty remote response');
  assert(await ev('document.getElementById("wlSymbolList").textContent.includes("AAPL")'),'local candidate retained');
  await input('ZZZZ_NOT_FOUND');await until(()=>ev('document.getElementById("wlSymbolStatus").dataset.state!=="searching"'),'empty search settled');
  const emptySearch=await ev('({status:document.getElementById("wlSymbolStatus").textContent,error:document.getElementById("wlSymbolErr").textContent,items:document.getElementById("wlSymbolList").textContent})');
  assert(emptySearch.status.includes('없'),'empty result feedback '+JSON.stringify(emptySearch));
  // 실패·늦은 응답은 시세 API가 아닌 검색 응답만 모의한다.
  await ev(`window.fetch=(url,opts)=>String(url).includes('api/search?')?Promise.reject(new Error('fixture search failure')):__refineFetch(url,opts);void 0`);
  await input('FAIL_TEST');await until(()=>ev('!document.getElementById("wlSymbolErr").hidden && document.getElementById("wlSymbolErr").textContent.includes("실패")'),'search error feedback');
  await ev(`window.fetch=(url,opts)=>String(url).includes('api/search?')?new Promise(resolve=>{window.__lateSearch=()=>resolve({ok:true,json:async()=>({results:[{symbol:'LATE',name:'늦은 검색 결과'}]})});}):__refineFetch(url,opts);void 0`);
  await input('LATE_TEST');await until(()=>ev('typeof window.__lateSearch==="function"'),'delayed search received');
  await clickElement('#wlSymbolClose');await clickElement('#wlAddSymbol');
  await ev('window.__lateSearch();window.fetch=__refineFetch;void 0');await pause(200);
  assert.equal(await ev('document.getElementById("wlSymbolQ").value'),'');
  assert(await ev('!Array.from(document.querySelectorAll("#wlSymbolList li")).some(x=>x.textContent.includes("LATE"))'),'closed search response cannot overwrite new session');
  await clickElement('#wlSymbolClose');
  sameSnapshot(stable(await screen()),stable(original));
  await checkErrors();console.log('PASS separate full price, long names, selected rows, management keyboard and search feedback');
}

async function watchlistQuickAddScenario(){
  await config({reset:true});await navigate();await ev('S.autoRef=false;Watchlist.reset();Watchlist.addGroup("반도체");void 0');
  await ev('window.scrollTo(0,0);void 0');
  const layout=await ev(`(()=>{const add=document.getElementById('wlAddSymbol'),groups=document.getElementById('wlGroupStrip');
    return {count:document.querySelectorAll('#wlAddSymbol').length,after:groups.nextElementSibling===add,
    visible:add.getBoundingClientRect().height>0,managed:Boolean(add.closest('.watchManage')),open:document.querySelector('.watchManage').open,
    group:Watchlist.state.activeGroupId,chart:JSON.stringify([S.symbol,S.tf,S.selectedAsOf,__CF.visible()])};})()`);
  assert.equal(layout.count,1);assert(layout.after&&layout.visible&&!layout.managed&&!layout.open,'add is visible below categories without management');
  await screenshot('watchlist-quick-add-1280');
  await clickElement('#wlAddSymbol');
  assert(await ev('document.getElementById("wlSymbolDlg").open && document.activeElement.id==="wlSymbolQ"'),'direct click opens focused search');
  const input=(await cmd('/element','POST',{using:'css selector',value:'#wlSymbolQ'})).value['element-6066-11e4-a52e-4f735466cecf'];
  await cmd(`/element/${input}/value`,'POST',{text:'삼성',value:Array.from('삼성')});
  await until(()=>ev('Array.from(document.querySelectorAll("#wlSymbolList li")).some(li=>li.textContent.includes("005930.KS"))'),'symbol search results');
  const result=await ev('Array.from(document.querySelectorAll("#wlSymbolList li")).findIndex(li=>li.textContent.includes("005930.KS"))');
  await clickElement('#wlSymbolList li:nth-child('+(result+1)+') button');
  assert(await ev(`Watchlist.state.groups.find(g=>g.id===${JSON.stringify(layout.group)}).symbols.some(s=>s.symbol==='005930.KS')`),'added to selected category');
  assert(await ev(`JSON.parse(localStorage.getItem('cf_watchlists_v1')).groups.find(g=>g.id===${JSON.stringify(layout.group)}).symbols.some(s=>s.symbol==='005930.KS')`),'saved to existing watchlist key');
  await clickElement('#wlSymbolClose');
  await until(()=>ev('document.activeElement.id==="wlAddSymbol"'),'focus returns to direct add');
  assert.equal(await ev('JSON.stringify([S.symbol,S.tf,S.selectedAsOf,__CF.visible()])'),layout.chart,'adding does not switch chart');
  await clickElement('#wlAddSymbol');
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE00C'},{type:'keyUp',value:'\uE00C'}]}]});await cmd('/actions','DELETE');
  await until(()=>ev('!document.getElementById("wlSymbolDlg").open && document.activeElement.id==="wlAddSymbol"'),'Escape returns to add');
  await clickElement('.watchManage>summary');
  assert(await ev('document.querySelector(".watchManage").contains(document.getElementById("wlAddGroup")) && document.querySelector(".watchManage").contains(document.getElementById("wlManageGroup"))'),'group administration stays in management');
  await checkErrors();console.log('PASS direct category symbol add, search, selected-group persistence, unchanged chart and focus return');
}

async function strategyFamilyScenario(){
  await config({reset:true,now:'2026-09-07T12:00:00+00:00'});await navigate();
  await view('AAPL','3M','latest','D');await ev('S.autoRef=false;Watchlist.reset();void 0');
  const before=await screen(),calls=(await trace()).events.filter(e=>e.kind==='received').length;
  const baseline=await ev('JSON.stringify({marks:frameOf(curSym()).marks,strategies:S.entryStrategies,low:S.lowStrategies,signal:S.signalStrategy,mode:S.entryMode,showObs:S.showObs,showSig:S.showSig})');
  const selection=()=>ev(`({family:S.entryFamily,select:document.getElementById('entryFamily').value,
    buttons:Array.from(document.querySelectorAll('[data-entry-family]'),b=>[b.dataset.entryFamily,b.getAttribute('aria-pressed')]),
    verdict:document.getElementById('verdictPanel').dataset.family,tag:document.getElementById('verdictTag').textContent,
    entry:entryEvaluation().family,settings:document.getElementById('settingsDialog').open,
    above:document.getElementById('strategyFamilySwitch').getBoundingClientRect().bottom<=document.getElementById('verdictPanel').getBoundingClientRect().top,
    markers:markerLayout.markers.map(m=>m.text||'')})`);
  assert.deepEqual((await selection()).buttons,[['legacy','true'],['low','false']]);
  await clickElement('[data-entry-family="low"]');
  let current=await selection();assert.equal(current.family,'low');assert.equal(current.select,'low');assert.equal(current.entry,'low');assert.equal(current.verdict,'low');
  assert.deepEqual(current.buttons,[['legacy','false'],['low','true']]);assert(current.tag.includes('저점 매수'));assert(current.above&&!current.settings);
  assert(!current.markers.some(t=>/^[ABCF] (진입|이탈)/.test(t)),'legacy arrows do not mix into low-entry chart');
  assert.equal(await ev('document.getElementById("legacyStrategies").hidden && !document.getElementById("lowStrategies").hidden'),true);
  const low=await screen();sameSnapshot(stable(low),stable(before));assert.deepEqual(low.visibleRange,before.visibleRange);
  await screenshot('strategy-low-1280');
  await clickElement('[data-entry-family="legacy"]');
  assert.deepEqual((await selection()).buttons,[['legacy','true'],['low','false']]);
  assert.deepEqual((await screen()).entry,before.entry,'strategy roundtrip restores exact entry judgment');
  assert.equal(await ev('JSON.stringify({marks:frameOf(curSym()).marks,strategies:S.entryStrategies,low:S.lowStrategies,signal:S.signalStrategy,mode:S.entryMode,showObs:S.showObs,showSig:S.showSig})'),baseline,'strategy details and raw marks preserved');
  assert.equal((await trace()).events.filter(e=>e.kind==='received').length,calls,'switch does not fetch prices');
  await screenshot('strategy-trend-1280');
  // 기존 설정 경로에서 바꿔도 상단 선택 상태는 같은 값을 가리킨다.
  await ev('document.getElementById("entryFamily").value="low";document.getElementById("entryFamily").dispatchEvent(new Event("change"));void 0');
  assert.equal((await selection()).buttons[1][1],'true');
  await ev('__CF.select(frameOf(curSym()).candles[80].time);void 0');
  const historical=await screen();await clickElement('[data-entry-family="legacy"]');await clickElement('[data-entry-family="low"]');
  assert.equal((await screen()).selectedAsOf,historical.selectedAsOf);assert.equal(await ev('entryEvaluation().code'),'historical');
  assert.equal(await ev('document.getElementById("verdictPanel").dataset.verdict'),'blocked','historical stays blocked');
  await ev('__CF.select(null);S.lastErr={kind:"provider"};renderEntryPanel(currentObs());void 0');
  await clickElement('[data-entry-family="legacy"]');await clickElement('[data-entry-family="low"]');
  assert.notEqual(await ev('document.getElementById("verdictPanel").dataset.verdict'),'blocked','일봉 오류는 저장 봉으로 판단');
  assert((await ev('document.getElementById("verdictMeta").textContent')).includes('저장 봉 기준'));
  await ev('S.lastErr=null;__CF.setTF("W");void 0');
  await clickElement('[data-entry-family="legacy"]');await clickElement('[data-entry-family="low"]');
  assert.notEqual(await ev('entryEvaluation().code'),'blocked','주봉 저점 매수도 계산된다');
  // 알려진 저점 상승 표본으로 실제 선/표식과 근거의 전환을 확인한다. 공급처는 호출하지 않는다.
  const bars=require('../low_entry_sample').sample('H').slice(0,27);
  await ev(`(()=>{const bars=${JSON.stringify(bars)},f=LIVE_D.AAPL;
    window.__familyFrame=structuredClone(f);Object.assign(f,{candles:bars,state:[],lines:{},marks:{F:[{time:bars[26].time,side:'entry'}]},
    marketSession:{state:'closed'},lastConfirmedTime:bars[26].time,confirmed:true});S.tf='D';S.selectedAsOf=null;__CF.render(true);})()`);
  await until(()=>ev('LowStructurePanel.markers().length>0 && document.querySelector(".lowStructureOverlay polyline")'),'low-entry structure rendered');
  assert.equal(await ev('entryEvaluation().family'),'low');
  assert.equal(await ev('document.getElementById("readSignalKey").textContent'),'저점 매수 판단 · 선택 기준');
  await clickElement('[data-entry-family="legacy"]');
  await until(()=>ev('!document.querySelector(".lowStructureOverlay polyline")'),'low geometry hidden in trend mode');
  assert(await ev('markerLayout.markers.some(m=>m.shape==="arrowUp" && m.time===frameOf(curSym()).candles[26].time)'),'trend arrows restored');
  await ev('LIVE_D.AAPL=__familyFrame;S.entryFamily="legacy";__CF.render(true);void 0');
  await checkErrors();console.log('PASS visible strategy switch, exact roundtrip, historical/error/unsupported guards, family markers and zero extra price requests');
}

async function topbarStability(){
  await config({reset:true});await navigate();
  await ev('if(S.autoRef)document.getElementById("btnAuto").click();void 0');
  const geometry=()=>ev(`(()=>{
    const ids=['q','sym','btnLookup','btnRefresh','btnAuto','btnHelp','openSettings','openAnalysis'];
    const rect=el=>{const r=el.getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height};};
    return {items:Object.fromEntries(ids.map(id=>[id,rect(document.getElementById(id))])),
      header:rect(document.querySelector('.topbar')),title:rect(document.querySelector('.titleline')),
      overflow:document.querySelector('.topbar').scrollWidth>document.querySelector('.topbar').clientWidth};
  })()`);
  for(const width of [1440,1280,1024]){
    await cmd('/window/rect','POST',{width,height:1000});
    await ev('setBusy(false);S.lastErr=null;paintBasis();window.scrollTo(0,0);void 0');
    if(width===1440||width===1280){await pause(250);await screenshot('workspace-top-'+width);}
    const columns=await ev('getComputedStyle(document.querySelector(".workspace")).gridTemplateColumns.split(" ").length');
    assert.equal(columns,2,`workspace columns at ${width}px`);
    const side=await ev('document.querySelector(".workspaceSide").getBoundingClientRect().width');
    assert(Math.abs(side-(width<=1180?220:260))<2,`fixed watchlist width at ${width}px`);
    assert(await ev('["tH","tD","tW","tM"].every(id=>document.querySelector(".chartToolbar").contains(document.getElementById(id)))'),'main timeframes live above the chart');
    const before=await geometry();assert.equal(before.overflow,false);
    const stable=async label=>{const after=await geometry();
      if(JSON.stringify(after)!==JSON.stringify(before))console.error('header geometry '+width+': '+JSON.stringify({before,after}));
      assert.deepEqual(after,before,label);};
    await config({holdSymbol:'AAPL'});
    await ev('window.__headerDone=false;requestNewTicker("AAPL").finally(()=>window.__headerDone=true);void 0');
    await until(()=>ev('S.refreshing'),'held lookup busy');
    await stable(`header moved during lookup at ${width}px`);
    assert.equal(await ev('document.getElementById("btnRefresh").textContent'),'조회 중…');
    await config({release:true});await until(()=>ev('window.__headerDone && !S.refreshing'),'header lookup completed');
    await stable(`header moved after lookup at ${width}px`);
    await config({restError:true});
    await ev('window.__headerDone=false;requestNewTicker("AAPL").then(r=>window.__headerResult=r).finally(()=>window.__headerDone=true);void 0');
    await until(()=>ev('window.__headerDone && !S.refreshing && window.__headerResult?.ok===false'),'header failed lookup');
    await stable(`header moved after failure at ${width}px`);
    await ev(`paintNet('공급처 조회 실패 · '.repeat(60));LIVE_D.AAPL.name='아주 긴 종목명 '.repeat(30);S.lastErr={kind:'provider'};paintBasis();void 0`);
    await stable(`long status or symbol changed header at ${width}px`);
    assert.equal(await ev('document.getElementById("netState").title===document.getElementById("netState").textContent'),true);
    assert.equal(await ev('document.getElementById("symTitle").title===document.getElementById("symTitle").textContent'),true);
    assert.equal(await ev('document.getElementById("basisLine").title===document.getElementById("basisLine").textContent'),true);
    await config({restError:false});
  }
  await cmd('/window/rect','POST',{width:1280,height:900});
  await ev('S.lastErr=null;void 0');
  await ev('__CF.setTF("H4");void 0');
  await until(()=>ev('!S.refreshing && frameOf(curSym())?.source==="toss"'),'Toss H4 loaded');
  assert.equal(await ev('frameOf(curSym()).sourceInterval'),'1m');
  assert.equal(await ev('frameOf(curSym()).candles.length'),260);
  await ev('document.querySelector("[data-intra=M5]").click();void 0');
  await until(()=>ev('S.tf==="M5" && !S.refreshing && frameOf(curSym())?.tf==="M5"'),'5m intraday loaded',30000);
  const m5=await ev(`({tf:frameOf(curSym()).tf,bars:frameOf(curSym()).candles.length,aggregation:frameOf(curSym()).aggregation,
    trial:document.getElementById('intraTrialNote').hidden,basis:document.getElementById('basisLine').textContent,
    mainH4:document.getElementById('tH').getAttribute('aria-pressed'),
    intraH4:document.querySelector('[data-intra="H4"]').getAttribute('aria-pressed'),
    intraM5:document.querySelector('[data-intra="M5"]').getAttribute('aria-pressed'),
    preset:S.preset,pressed:document.querySelector('.periodbar [data-p][aria-pressed="true"]')?.dataset.p,
    visible:chart.timeScale().getVisibleRange(),overflow:document.documentElement.scrollWidth>innerWidth})`);
  assert.equal(m5.tf,'M5');
  assert.equal(m5.preset,'1M');
  assert.equal(m5.pressed,'1M');
  assert(m5.bars>0);
  assert.equal(m5.aggregation,'exchange-date-first-minute-5min');
  assert.equal(m5.trial,false,'5m trial note must be visible');
  assert.match(m5.basis,/5분봉/);
  assert.equal(m5.intraM5,'true');assert.equal(m5.intraH4,'false');assert.equal(m5.mainH4,'false');
  assert(m5.visible&&m5.visible.from<m5.visible.to,'5m visible range');
  assert.equal(m5.overflow,false,'5m page overflow');
  await ev('window.scrollTo(0,0);void 0');await pause(250);
  await screenshot('workspace-5m-top-1280');
  await ev('document.getElementById("chart").scrollIntoView({block:"start"});void 0');await pause(250);
  await screenshot('workspace-5m-1280');
  await config({monitor:true,patterns:true,flags:true,triangles:true,now:'2026-09-08T12:00:00+00:00'});
  await ev('__CF.refreshLive({force:true,reason:"manual"});void 0');
  await until(()=>ev('!S.refreshing && frameOf(curSym())?.flagAnalysis?.timeframe==="M5"'),'5m flag analysis',30000);
  const analysis5=await ev(`({flag:frameOf(curSym()).flagAnalysis.sourceStatus,triangle:frameOf(curSym()).triangleAnalysis?.sourceStatus,
    pattern:frameOf(curSym()).patternAnalysis?.timeframe,
    panel:document.getElementById('flagPanel').hidden,state:document.getElementById('flagState').textContent,
    trial:document.getElementById('intraTrialNote').hidden})`);
  assert.equal(analysis5.pattern,'M5');
  assert.equal(analysis5.flag,'ready');
  assert.equal(analysis5.trial,false);
  assert.equal(analysis5.panel,false,'5m flag panel must be visible');
  await captureSection('flagPanel','workspace-5m-patterns-1280');
  await config({monitor:false,patterns:false,flags:false,triangles:false});
  for(const tf of ['M15','M30','H1','H2']){
    await ev(`__CF.setTF(${JSON.stringify(tf)});void 0`);
    await until(()=>ev(`S.tf===${JSON.stringify(tf)} && !S.refreshing && frameOf(curSym())?.tf===${JSON.stringify(tf)}`),tf+' loaded',30000);
    assert((await ev('frameOf(curSym()).candles.length'))>0,tf+' candles');
    assert.equal(await ev('document.querySelector("[data-intra=\\"'+tf+'\\"]").getAttribute("aria-pressed")'),'true',tf+' pressed');
  }
  await checkErrors();
  evidence.push({scenario:'Desktop lookup header: identical geometry pending/success/failure/long status at 1440/1280/1024px; configured stock H4 uses Toss minute aggregation; 5m intraday selection/API/alias'});
}

async function inspectorDockScenario(){
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  await cmd('/window/rect','POST',{width:1440,height:1000});await pause(250);
  const dock=()=>ev(`(()=>{const ws=document.querySelector('.workspace'),p=document.querySelector('.workspacePrimary'),d=document.getElementById('inspectorDock'),w=document.querySelector('.workspaceSide');
    const dp=p.getBoundingClientRect(),dd=d.getBoundingClientRect(),dw=w.getBoundingClientRect();
    return {cols:getComputedStyle(ws).gridTemplateColumns,open:ws.dataset.inspector||'',hidden:d.hidden,dockW:Math.round(dd.width),primaryW:Math.round(dp.width),dockX:Math.round(dd.x),sideRight:Math.round(dw.right),
      dialog:document.querySelector('dialog.workspaceDialog[open]')?.id||null,
      modal:document.getElementById('analysisDialog').matches(':modal'),
      inDock:d.contains(document.querySelector('dialog.workspaceDialog'))};})()`);
  const closed=await dock();
  assert.equal(closed.open,'','패널은 닫혀서 시작');assert.equal(closed.hidden,true);assert.equal(closed.cols.split(' ').length,2);
  await openWorkspaceDialog('analysisDialog');await pause(300);
  const opened=await dock();
  assert.equal(opened.open,'open','도킹 열림 상태');assert.equal(opened.hidden,false);assert.equal(opened.cols.split(' ').length,3,'본문·관심목록·패널 3열');
  assert.equal(opened.dialog,'analysisDialog');assert.equal(opened.modal,false,'도킹 패널은 모달이 아니다');
  assert(opened.primaryW<closed.primaryW-50,'본문이 왼쪽으로 줄어든다');
  assert(opened.dockX>=opened.sideRight-1,'관심목록 오른쪽에 붙는다');
  assert(opened.dockW>=440&&opened.dockW<=641,'패널 폭 '+opened.dockW);
  assert(await ev('document.getElementById("analysisDialog").contains(document.activeElement)'),'패널 안으로 초점 이동');
  assert(await ev('!document.body.inert && !document.querySelector(".workspace").inert'),'뒤 본문을 막지 않는다');
  await screenshot('inspector-analysis-1440');
  await closeWorkspaceDialog(true);await pause(300);
  const closed2=await dock();
  assert.equal(closed2.open,'','Esc 로 닫힘');assert.equal(closed2.hidden,true);assert.equal(closed2.cols.split(' ').length,2,'2열 복원');
  assert.equal(await ev('document.activeElement.id'),'openAnalysis','Esc 뒤 호출 버튼으로 초점 복귀');
  assert(Math.abs(closed2.primaryW-closed.primaryW)<1,'본문 폭 복원');
  await openWorkspaceDialog('settingsDialog');await pause(300);
  const settingsOpen=await dock();
  assert.equal(settingsOpen.dialog,'settingsDialog');assert.equal(settingsOpen.open,'open');
  await screenshot('inspector-settings-1440');
  await closeWorkspaceDialog();await pause(250);
  assert.equal((await dock()).open,'','닫기 버튼으로 닫힘');
  // 저점 매수 상세의 4칸 묶음은 패널 폭에 맞춰 2칸으로 접혀 숫자·날짜가 쪼개지지 않아야 한다.
  await clickElement('[data-entry-family="low"]');
  await until(()=>ev('S.entryFamily==="low"'),'저점 매수 전환');
  await openWorkspaceDialog('analysisDialog');await pause(300);
  await ev(`(()=>{const p=document.getElementById('lowStructurePanel');if(p){for(let n=p;n;n=n.parentElement)if(n.tagName==='DETAILS')n.open=true;p.scrollIntoView({block:'center'});}return true;})()`);
  await pause(250);
  const facts=await ev(`(()=>{const g=document.getElementById('lowStructureFacts');const cards=[...g.querySelectorAll('.lowFact')];const tops=cards.map(c=>Math.round(c.getBoundingClientRect().top));return {n:cards.length,rows:new Set(tops).size,minW:Math.round(Math.min(...cards.map(c=>c.getBoundingClientRect().width))),nowrap:[...g.querySelectorAll('.lowFact strong')].every(s=>getComputedStyle(s).whiteSpace==='nowrap')};})()`);
  assert.equal(facts.n,4,'저점 상세 4칸 유지');
  assert.equal(facts.rows,2,'패널 폭에 맞춰 2줄로 접힘: '+JSON.stringify(facts));
  assert(facts.minW>=150,'칸 폭이 너무 좁지 않음: '+facts.minW);
  assert(facts.nowrap,'값은 줄바꿈 없이 표시');
  await screenshot('inspector-low-facts-1440');
  await closeWorkspaceDialog();
  await clickElement('[data-entry-family="legacy"]');
  await until(()=>ev('S.entryFamily==="legacy"'),'추세추종 복귀');
  await cmd('/window/rect','POST',{width:1024,height:900});await pause(300);
  await openWorkspaceDialog('analysisDialog');await pause(300);
  const narrow=await ev(`({modal:document.getElementById('analysisDialog').matches(':modal'),dock:document.getElementById('inspectorDock').hidden,open:document.querySelector('.workspace').dataset.inspector||''})`);
  assert.equal(narrow.modal,true,'좁은 화면은 기존 모달');assert.equal(narrow.dock,true);assert.equal(narrow.open,'');
  await closeWorkspaceDialog();
  await cmd('/window/rect','POST',{width:1440,height:1000});await pause(300);
  const header=await ev(`(()=>{const h=document.querySelector('.appHeader'),b=h.querySelector('.brandLine'),p=document.getElementById('symbolPrice'),c=document.getElementById('chartWrap'),hs=getComputedStyle(h),bs=getComputedStyle(b),t=h.querySelector('.topbar');
    return {band:Math.round(b.getBoundingClientRect().height),inHeader:b.contains(p),inChart:c.contains(p),display:bs.display,
      image:hs.backgroundImage,bg:hs.backgroundColor,shadow:hs.boxShadow,filter:hs.backdropFilter,topbarH:Math.round(t.getBoundingClientRect().height),
      statusH:Math.round(document.querySelector('.workspaceStatus').getBoundingClientRect().height)};})()`);
  assert.equal(header.band,80,'가격 띠는 원래 자리·높이 그대로');
  assert(header.inHeader&&!header.inChart,'가격은 차트가 아니라 헤더에 있다');
  assert.equal(header.display,'block');
  assert.equal(header.image,'none','헤더 그라데이션 박스 없음');
  assert.equal(header.shadow,'none','헤더 링·그림자 없음');
  assert.equal(header.filter,'none','헤더 블러 없음');
  assert.equal(header.topbarH,51);assert.equal(header.statusH,72,'관찰 상태 슬롯은 그대로');
  await screenshot('header-plain-1440');
  // 넓은 창에서도 좌우 여백을 남기지 않는다.
  await cmd('/window/rect','POST',{width:2300,height:1200});await pause(300);
  const wide=await ev(`(()=>{const w=document.querySelector('.wrap').getBoundingClientRect();return {left:Math.round(w.left),right:Math.round(innerWidth-w.right),wrap:Math.round(w.width),inner:innerWidth};})()`);
  assert(wide.left<=28&&wide.right<=28,'넓은 창 좌우 여백 최소: '+JSON.stringify(wide));
  await screenshot('wide-layout-2300');
  await cmd('/window/rect','POST',{width:1440,height:1000});await pause(300);
  await checkErrors();console.log('PASS 도킹 패널 3열·본문 이동·Esc 복귀·좁은 화면 모달·상단 그라데이션 박스 제거·헤더 원위치·넓은 창 여백 없음');
}

async function stableLayoutScenario() {
  await config({reset:true});await navigate();await view('AAPL','3M','latest','D');
  await ev('S.autoRef=false;Watchlist.reset();Watchlist.addSymbol("AAPL","Apple");Watchlist.addSymbol("005930.KS","삼성전자");void 0');
  const verdictStyle=await ev(`(()=>{
    const sheet=[...document.styleSheets].find(s=>s.href&&new URL(s.href).pathname.endsWith('/dark-workspace.css'));
    const heights=[...sheet.cssRules].filter(r=>r.selectorText==='#verdictPanel').map(r=>r.style.minHeight).filter(Boolean);
    return [heights.at(-1),getComputedStyle(document.querySelector('.verdictExplanation')).alignContent];
  })()`);
  assert.deepEqual(verdictStyle,['112px','start'],'어두운 테마의 판단 카드 최소 높이와 최종 본문 정렬');
  const geometry=()=>ev(`(()=>{
    const ids=['symTitle','symbolPrice','priceChange','dataHealth','strategyFamilySwitch','verdictPanel','verdictLabel','chartWrap','indicatorPanel','indicatorChart','wlGroupStrip','wlAddSymbol'];
    const rect=el=>{const r=el.getBoundingClientRect();return {x:r.x,y:r.y+scrollY,width:r.width,height:r.height};};
    return Object.fromEntries([...ids.map(id=>[id,rect(document.getElementById(id))]),['toolbar',rect(document.querySelector('.chartToolbar'))],['intraday',rect(document.querySelector('.intradayTfBar'))],['rows',Array.from(document.querySelectorAll('.wl-row'),rect)]]);
  })()`);
  for(const width of [1024,1280,1440,1920]) {
    await cmd('/window/rect','POST',{width,height:1000});
    await ev('window.scrollTo(0,0);__CF.render(false);void 0');await pause(200);
    const before=await geometry();
    const unchanged=async label=>{
      const after=await geometry();
      // 판단 글자 자체는 줄 수가 달라도 된다. 슬롯과 나머지 요소의 위치만 고정한다.
      delete after.verdictLabel;const expected={...before};delete expected.verdictLabel;
      assert.deepEqual(after,expected,`${width}px ${label}`);
    };
    await ev(`(()=>{
      window.__layoutOriginal={name:curSym().name,health:document.getElementById('dataHealth').textContent};
      curSym().name='아주 긴 종목명 '.repeat(30);paintBasis();
      document.getElementById('verdictLabel').textContent='관망 · 저점 매수 기회';
      document.getElementById('verdictReason').textContent='확정봉에서 추가 조건과 손절 기준을 확인해야 해요. '.repeat(40);
      document.getElementById('verdictEvidence').hidden=false;
      document.getElementById('verdictEvidence').textContent='종가 123.45 · 기준 120.00 · 자료 확인 필요 '.repeat(15);
      for(const id of ['realtimeLine','patternComputeStatus','intraTrialNote','customTag']){const el=document.getElementById(id);el.hidden=false;}
      document.getElementById('patternComputeStatus').textContent='차트 표시 완료 · 패턴 계산 중…';
      document.getElementById('dataHealth').textContent='조회 실패 · 이전 자료 · 진행봉 포함 '.repeat(20);
      for(const el of document.querySelectorAll('.wl-row-state'))el.textContent='저점 회복 확인 대기 · 자료 부족 '.repeat(20);
      setBusy(true,'최신 조회 중…');
    })()`);
    await unchanged('긴 문구·계산 중·오류·조회 중');
    const visible=await ev(`(()=>{
      const panel=document.getElementById('verdictPanel').getBoundingClientRect();
      // 정상 화면의 주기적 재렌더와 경쟁하지 않도록 긴 내용과 스크롤을 한 호출 안에서 검사한다.
      document.getElementById('verdictReason').textContent='확정봉에서 추가 조건과 손절 기준을 확인해야 해요. '.repeat(40);
      const explanation=document.querySelector('.verdictExplanation');
      explanation.focus({preventScroll:true});explanation.scrollTop=40;
      return {overflow:document.documentElement.scrollWidth>innerWidth,
        focusAndScroll:document.activeElement===explanation&&explanation.scrollTop>0,
        scrollable:explanation.scrollHeight>explanation.clientHeight,
        buttons:Array.from(document.querySelectorAll('#verdictPanel button'),el=>{const r=el.getBoundingClientRect();return r.width>0&&r.height>0&&r.left>=panel.left&&r.right<=panel.right&&r.top>=panel.top&&r.bottom<=panel.bottom;}),
        controls:Array.from(document.querySelectorAll('.chartToolbar button,.intradayTfBar button'),el=>{const r=el.getBoundingClientRect();return r.width>0&&r.left>=0&&r.right<=innerWidth;})};
    })()`);
    assert.equal(visible.overflow,false,`${width}px 가로 넘침 없음`);
    assert(visible.scrollable,`${width}px 긴 판단 근거는 카드 안에서 스크롤`);
    assert(visible.focusAndScroll,`${width}px 판단 설명 키보드 초점과 내부 스크롤`);
    assert(visible.buttons.every(Boolean),`${width}px 판단 카드 버튼 잘림 없음`);
    assert(visible.controls.every(Boolean),`${width}px 차트 조작 버튼 잘림 없음`);
    await ev(`document.getElementById('pastBanner').hidden=false;document.getElementById('pastText').textContent='2026-08-20 당시 자료만 보여줘요. 이후 결과는 섞지 않아요.';void 0`);
    await unchanged('과거 안내 표시');
    await ev('document.getElementById("pastBanner").hidden=true;void 0');
    for(const kind of ['macd','volume','none','rsi']) {
      await ev(`document.getElementById('indicatorChoice').value=${JSON.stringify(kind)};document.getElementById('indicatorChoice').dispatchEvent(new Event('change'));void 0`);
      const changed=await geometry();
      assert.deepEqual(changed.indicatorPanel,before.indicatorPanel,`${width}px ${kind} 지표 슬롯 유지`);
      if(kind!=='none')assert.deepEqual(changed.indicatorChart,before.indicatorChart,`${width}px ${kind} 지표 차트 위치 유지`);
    }
    await ev(`curSym().name=__layoutOriginal.name;setBusy(false);__CF.render(false);window.scrollTo(0,0);void 0`);
    await pause(150);await screenshot('stable-layout-'+width);
    evidence.push({scenario:'영역 고정 '+width,before,visible});
  }
  await ev('Watchlist.reset();void 0');
  await checkErrors();console.log('PASS 1024·1280·1440·1920px 고정 영역, 긴 문구·과거·오류·지표 전환 위치 유지와 버튼 접근');
}

async function loadingBannerScenario() {
  await config({reset:true});
  await navigate();
  await ev('localStorage.setItem("cf_last_sym","005930.KS");void 0');
  await config({reset:true,holdSymbol:'005930.KS'});
  await navigate({waitForLive:false});
  const geometry=()=>ev(`(()=>{
    const rect=id=>{const r=document.getElementById(id).getBoundingClientRect();return {top:r.top+scrollY,height:r.height};};
    return {banner:document.getElementById('lookupFeedback')?.getBoundingClientRect().height||0,
      status:rect('netState').height,switch:rect('strategyFamilySwitch'),verdict:rect('verdictPanel'),chart:rect('chartWrap')};
  })()`);
  const pending=await geometry();
  assert.equal(pending.banner,0,'최초 조회 중 가로 배너가 레이아웃에 나타나면 안 된다');
  assert.equal(pending.status,0,'기존 상태 줄도 공간을 차지하지 않는다');
  await screenshot('loading-without-banner');
  await config({release:true});
  await until(()=>ev('!S.refreshing && S.sourceKind==="live"'),'최초 조회 완료',30000);
  const loaded=await geometry();
  for(const id of ['switch','verdict','chart']) assert(Math.abs(pending[id].top-loaded[id].top)<1,`${id}: 최초 조회 완료 때 위치가 바뀌면 안 된다`);
  for(const reason of ['manual','auto']) {
    await config({holdSymbol:'005930.KS'});
    await ev(`refreshLive({reason:${JSON.stringify(reason)}});void 0`);
    await until(()=>ev('S.refreshing'),'갱신 대기');
    const refreshing=await geometry();
    assert.deepEqual(refreshing,loaded,'수동·자동 갱신 중 배너와 화면 이동 없음');
    await config({release:true});
    await until(()=>ev('!S.refreshing'),'갱신 완료');
    assert.deepEqual(await geometry(),loaded,'갱신 완료 후 화면 위치 유지');
  }
  await ev('paintNet("종목 검색 실패 · 잠시 후 다시 조회하세요");void 0');
  assert.equal((await geometry()).banner,0,'실패 안내도 가로 배너를 만들지 않는다');
  assert.equal(await ev('document.getElementById("signalDot").dataset.state'),'error');
  assert.match(await ev('document.getElementById("signalDot").title'),/검색 실패/);
  await ev('paintNet("서버 연결됨");void 0');
  await checkErrors();
  evidence.push({scenario:'최초 조회·수동·자동 갱신 배너 제거와 위치 고정',pending,loaded});
  console.log('PASS 최초 조회·수동·자동 갱신 배너 높이 0, 전략·판단·차트 위치 유지');
}

async function screenerScenario() {
  await config({reset:true});
  await navigate();
  await cmd('/window/rect','POST',{width:1280,height:900});
  await pause(250);
  await ev('S.autoRef=false;window.scrollTo(0,0);void 0');

  const setup = await ev(`(() => {
    Watchlist.reset();
    Watchlist.addSymbol('AAPL','Apple');
    Watchlist.addSymbol('MSFT','Microsoft');
    Watchlist.addSymbol('005930.KS','삼성전자');
    for (const symbol of ['AAA','BBB','CCC','DDD','EEE','FFF','GGG','HHH'])
      Watchlist.addSymbol(symbol,'시험 종목 '+symbol);
    Watchlist.addGroup('ETF 관심');
    Watchlist.addSymbol('IJR','iShares Core S&P Small-Cap ETF');
    const main = Watchlist.state.groups[0].id;
    Watchlist.state.activeGroupId = main;
    Watchlist.render();
    return {main, groups:Watchlist.state.groups.map(g=>({name:g.name,symbols:g.symbols.map(s=>s.symbol)}))};
  })()`);
  assert.equal(setup.groups.length,2,'관심종목 그룹 두 개');
  assert.deepEqual(setup.groups[1].symbols,['IJR'],'다른 그룹의 중복 제외 대상');
  const mainSymbols = setup.groups[0].symbols;
  assert.deepEqual(mainSymbols.slice(0,3),['AAPL','MSFT','005930.KS']);
  const watchSaved = await ev('localStorage.getItem("cf_watchlists_v1")');
  assert.equal(typeof watchSaved,'string');
  const rects = () => ev(`(() => {
    const box = id => { const r=document.getElementById(id).getBoundingClientRect();
      return [Math.round(r.x),Math.round(r.y),Math.round(r.width),Math.round(r.height)]; };
    return {chart:box('chartWrap'),watch:box('watchlistPanel')};
  })()`);
  const rows = () => ev(`Array.from(document.querySelectorAll('#scRows tr'),tr=>({
    symbol:tr.dataset.symbol,status:tr.dataset.status,strategy:tr.dataset.strategy||''}))`);
  const layout = await rects();

  // 기존 도킹 패널이 열린 채 전체 폭 스크리너를 열어도 서로의 배치를 깨지 않는다.
  await openWorkspaceDialog('analysisDialog');
  await pause(300);
  const dockOpen = await ev(`(() => {
    const dock=document.getElementById('inspectorDock');
    return {open:document.querySelector('dialog.workspaceDialog[open]')?.id||null,
      hidden:dock.hidden,modal:document.getElementById('analysisDialog').matches(':modal'),
      primaryW:Math.round(document.querySelector('.workspacePrimary').getBoundingClientRect().width)};
  })()`);
  assert.equal(dockOpen.open,'analysisDialog');
  assert.equal(dockOpen.hidden,false);
  assert.equal(dockOpen.modal,false);
  const beforeOpenEvents = (await trace()).events.length;
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'screener dialog opened');
  const first = await ev(`(() => {
    const d=document.getElementById('screenerDialog'),r=d.getBoundingClientRect();
    return {open:d.open,modal:d.matches(':modal'),x:Math.round(r.x),y:Math.round(r.y),
      w:Math.round(r.width),h:Math.round(r.height),vw:innerWidth,vh:innerHeight,
      scope:document.getElementById('scScope').value,group:document.getElementById('scGroup').value,
      options:document.getElementById('scOptions').textContent,focus:document.activeElement.id,
      dock:document.querySelector('dialog.workspaceDialog[open]')?.id||null};
  })()`);
  assert.equal(first.modal,true,'스크리너는 모달 dialog');
  assert.equal(first.x,0);assert.equal(first.y,0);
  assert.equal(first.w,first.vw,'전체 폭');assert.equal(first.h,first.vh,'전체 높이');
  assert.equal(first.scope,'watch','기본 대상은 내 관심종목');
  assert.equal(first.group,setup.main,'현재 활성 관심그룹이 기본');
  assert.match(first.options,/선택 그룹 11종목/);
  assert.equal(first.focus,'scClose','열린 뒤 닫기 버튼에 초점');
  assert.equal(first.dock,'analysisDialog','도킹 패널은 열린 채 유지');
  assert.equal((await trace()).events.slice(beforeOpenEvents).filter(e=>e.kind==='screener-frames').length,0,'열기만으로 검색하지 않음');
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")'),watchSaved,'읽기만 하고 저장하지 않음');

  await pressEscape();
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'screener closed by Esc');
  assert.equal(await ev('document.activeElement.id'),'openScreener','Esc 뒤 호출 버튼으로 초점 복귀');
  assert.equal(await ev('document.querySelector("dialog.workspaceDialog[open]")?.id||null'),'analysisDialog','Esc는 스크리너만 닫음');
  await closeWorkspaceDialog();
  await pause(250);
  assert.deepEqual(await rects(),layout,'도킹·스크리너를 닫으면 기존 좌표 복원');

  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'screener reopened');
  const beforeFilter = (await trace()).events.length;
  await ev('document.getElementById("scVolume").click();void 0');
  await pause(150);
  assert.equal(await ev('document.getElementById("scNotice").hidden'),true);
  assert.equal((await trace()).events.length,beforeFilter,'조건 변경만으로 검색하지 않음');
  await ev('document.getElementById("scVolume").click();void 0');

  const expectedCodes = mainSymbols.slice();
  const beforeSearch = (await trace()).events.length;
  await clickElement('#scSearch');
  await until(()=>ev('!document.getElementById("scSearch").disabled && document.querySelectorAll("#scRows tr").length===1'),'watch screener results');
  const searchEvents = (await trace()).events.slice(beforeSearch);
  const gets = searchEvents.filter(e=>e.kind==='screener-frames');
  assert.equal(gets.length,1,'검색 한 번에 저장 일봉 GET 한 번');
  assert.equal(gets[0].method,'GET');
  assert.deepEqual(gets[0].codes,expectedCodes,'검색 대상 코드 순서');
  assert.equal(searchEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'검색은 차트 조회를 하지 않음');
  assert.equal(searchEvents.filter(e=>e.kind==='screener-prepare').length,0,'검색은 수집 POST를 하지 않음');
  const watchStatus = await ev('document.getElementById("scStatus").textContent');
  assert.match(watchStatus,/11종목/);assert.match(watchStatus,/충족 1/);
  assert.match(watchStatus,/불충족 1/);assert.match(watchStatus,/보류 9/);
  const defaultRows = await rows();
  assert.equal(defaultRows.length,1,'기본 보기는 조건 충족');
  assert.deepEqual({symbol:defaultRows[0].symbol,status:defaultRows[0].status},{symbol:'AAPL',status:'match'});
  assert.equal(await ev('document.querySelector("#scRows tr").dataset.symbol'),'AAPL');
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")'),watchSaved,'검색은 관심그룹을 쓰지 않음');

  await clickElement('#scViews [data-sc-view="all"]');
  await until(async()=>(await rows()).length===11,'all watch screener rows');
  const allStatuses = (await rows()).map(r=>r.status);
  assert.equal(allStatuses.filter(s=>s==='match').length,1);
  assert.equal(allStatuses.filter(s=>s==='miss').length,1);
  assert.equal(allStatuses.filter(s=>s==='pending').length,9,'확인 불가·누락은 충족/불충족과 분리');
  assert.equal((await rows()).find(r=>r.symbol==='005930.KS').status,'pending','저장 일봉 없는 종목은 보류');

  const beforeChange = (await trace()).events.length;
  await ev('document.getElementById("scVolume").click();void 0');
  await pause(150);
  assert.match(await ev('document.getElementById("scNotice").textContent'),/검색 조건이 바뀌었어요/);
  assert.equal((await rows()).length,11,'조건만 바꾸면 이전 결과 유지');
  assert.equal((await trace()).events.length,beforeChange,'조건 변경 즉시 재검색 금지');
  await ev(`(()=>{const n=document.getElementById('scVolumeMin');n.value='1.5';
    n.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
  const beforeSecondSearch = (await trace()).events.length;
  await clickElement('#scSearch');
  await until(()=>ev('!document.getElementById("scSearch").disabled && document.getElementById("scStatus").textContent.includes("충족 1")'),'volume-filtered results');
  assert.equal((await trace()).events.slice(beforeSecondSearch).filter(e=>e.kind==='screener-frames').length,1,'명시 검색만 GET');
  await clickElement('#scViews [data-sc-view="all"]');
  await until(async()=>(await rows()).length===11,'volume-filtered all rows');
  const aaplReason = await ev(`document.querySelector('#scRows tr[data-symbol="AAPL"] td:nth-child(5)').textContent`);
  assert.match(aaplReason,/거래량 충족/,'새 조건이 결과에 반영');
  await screenshot('screener-results');

  await clickElement('[data-sc-sort="close"]');
  const descending = (await rows()).map(r=>r.symbol);
  assert.deepEqual(descending.slice(0,2),['AAPL','MSFT'],'종가 내림차순');
  assert.equal(await ev('document.querySelector("[data-sc-col=close]").getAttribute("aria-sort")'),'descending');
  await clickElement('[data-sc-sort="close"]');
  const ascending = (await rows()).map(r=>r.symbol);
  assert.deepEqual(ascending.slice(0,2),['MSFT','AAPL'],'종가 오름차순');
  assert.equal(await ev('document.querySelector("[data-sc-col=close]").getAttribute("aria-sort")'),'ascending');
  assert(ascending.slice(2).every(s=>['005930.KS','AAA','BBB','CCC','DDD','EEE','FFF','GGG','HHH'].includes(s)));

  const scrolled = await ev(`(()=>{const s=document.getElementById('scScroll');
    s.scrollTop=Math.min(240,Math.max(0,s.scrollHeight-s.clientHeight));
    s.dispatchEvent(new Event('scroll'));
    return {top:s.scrollTop,max:s.scrollHeight-s.clientHeight};})()`);
  assert(scrolled.max>40,'스크롤 가능한 결과 목록: '+JSON.stringify(scrolled));
  await pause(100);
  const savedTop = await ev('document.getElementById("scScroll").scrollTop');
  assert(savedTop>0);
  await clickElement('#scClose');
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'screener closed by button');
  assert.equal(await ev('document.activeElement.id'),'openScreener');
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'screener reopened for restore');
  await until(()=>ev(`Math.abs(document.getElementById('scScroll').scrollTop-${savedTop})<=2`),'screener scroll restored');
  const restoredUi = await ev(`(()=>({
    scope:document.getElementById('scScope').value,
    group:document.getElementById('scGroup').value,
    volume:document.getElementById('scVolume').checked,
    min:document.getElementById('scVolumeMin').value,
    view:Array.from(document.querySelectorAll('#scViews button')).find(b=>b.getAttribute('aria-pressed')==='true')?.dataset.scView||null,
    sort:document.querySelector('[data-sc-col=close]').getAttribute('aria-sort'),
    rows:document.querySelectorAll('#scRows tr').length,
    focus:document.activeElement.id}))()`);
  assert.deepEqual(restoredUi,{scope:'watch',group:setup.main,volume:true,min:'1.5',view:'all',sort:'ascending',rows:11,focus:'scClose'},'닫았다 열어도 조건·정렬·스크롤 유지');

  // 늦은 응답: 닫은 뒤 도착해도 표·알림·오류를 바꾸지 않는다.
  await config({holdScreener:true});
  await ev(`(()=>{const n=document.getElementById('scVolumeMin');n.value='2';
    n.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
  const beforeHold = (await trace()).events.length;
  await clickElement('#scSearch');
  await until(async()=>(await trace()).events.some(e=>e.kind==='screener-hold'),'held screener request');
  await pressEscape();
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'screener closed during request');
  await config({releaseScreener:true});
  await pause(900);
  assert.equal(await ev('document.getElementById("scSearch").disabled'),false,'늦은 응답 뒤 검색 버튼 복구');
  assert.equal(await ev('document.getElementById("scSearch").textContent'),'검색');
  assert.equal((await rows()).length,11,'늦은 응답은 표를 바꾸지 않음');
  assert.equal((await trace()).events.slice(beforeHold).filter(e=>e.kind==='screener-frames').length,1);
  await checkErrors();
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'screener reopened after late response');
  assert.match(await ev('document.getElementById("scNotice").textContent'),/검색 조건이 바뀌었어요/,'닫힌 동안의 조건 변경만 안내');
  await ev(`(()=>{const n=document.getElementById('scVolumeMin');n.value='1.5';
    n.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
  assert.equal(await ev('document.getElementById("scNotice").hidden'),true);

  const screenerFixture = await request(URL,'/api/test/screener');
  assert.deepEqual(screenerFixture.frames.AAPL.future,['2026-09-08'],'합성 원천에는 기준일 이후 봉이 있음');
  const aapl = await ev(`(()=>{const tr=document.querySelector('#scRows tr[data-symbol="AAPL"]');
    return {strategy:tr.dataset.strategy||'',status:tr.dataset.status};})()`);
  assert.equal(aapl.status,'match');
  const savedScrollBeforeChart = await ev('document.getElementById("scScroll").scrollTop');
  const beforeChart = (await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="AAPL"] [data-sc-action="chart"]');
  await until(()=>ev('Boolean(S.screenerReview)&&S.symbol==="AAPL"&&!document.getElementById("screenerDialog").open'),'screener review chart');
  assert.equal((await trace()).events.slice(beforeChart).filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'복기는 저장 봉만 사용');
  const review = await ev(`(()=>{const f=S.screenerReview, base='2026-09-04';
    const later=x=>x.time>base;
    return {symbol:f.symbol,basis:f.lastConfirmedTime,last:f.candles.at(-1).time,
      close:f.candles.at(-1).close,count:f.candles.length,state:f.state.length,
      futureCandles:f.candles.filter(later).length,
      futureLines:Object.values(f.lines).flat().filter(later).length,
      futureMarks:Object.values(f.marks).flat().filter(later).length,
      currentLast:__CF.frameNow().candles.at(-1).time,
      body:document.body.dataset.screenerReview==='true',
      past:!document.getElementById('pastBanner').hidden,
      pastText:document.getElementById('pastText').textContent,
      basisLine:document.getElementById('basisLine').textContent,
      decision:document.getElementById('entryPanel').dataset.decision,
      title:document.getElementById('entryTitle').textContent,
      selected:S.selectedAsOf};})()`);
  assert.equal(review.basis,'2026-09-04');
  assert.equal(review.last,'2026-09-04');
  assert.equal(review.currentLast,'2026-09-04');
  assert.equal(review.futureCandles,0,'복기 차트에 미래 봉 없음');
  assert.equal(review.futureLines,0,'복기 차트에 미래 평균선 없음');
  assert.equal(review.futureMarks,0,'복기 차트에 미래 마커 없음');
  assert.equal(review.count,review.state);
  assert.equal(review.close,screenerFixture.frames.AAPL.basisClose,'표의 확정 종가와 복기 봉 종가 동일');
  assert.equal(review.body,true);
  assert.equal(review.past,true);
  assert.match(review.pastText,/스크리너에서 사용한/);
  assert.match(review.basisLine,/스크리너 복기/);
  assert.match(review.title,/^당시 · /,'renderEntryPanel의 과거 판단 표시');
  const entry = await ev(`(()=>{const f=S.screenerReview;
    const out=evaluateEntryContext({family:S.entryFamily||'legacy',lowSelected:S.lowStrategies||['R','H'],
      frame:f,index:f.candles.length-1,symbol:S.symbol,tf:'D',historical:true,
      selected:S.entryStrategies||['F'],mode:S.entryMode||'all',maxAtr:S.entryMaxAtr||.5,
      quote:null,lastError:null,enabled:false,now:Date.now()});
    return out?{code:out.code,decision:out.setupDecision?.code||null}:null;})()`);
  assert.equal(review.decision,entry?.decision||'blocked','상세 renderEntryPanel 실제 판단 코드');
  assert.equal(aapl.strategy,entry?.decision||'','스크리너 전략 상태와 상세 판단 일치');
  if(entry)assert.equal(entry.code,'historical','복기 평가는 historical');
  await screenshot('screener-chart-review');

  const primaryBeforeDock = await ev('Math.round(document.querySelector(".workspacePrimary").getBoundingClientRect().width)');
  await openWorkspaceDialog('analysisDialog');
  await pause(300);
  const reviewDock = await ev(`(()=>({open:document.querySelector('dialog.workspaceDialog[open]')?.id||null,
    modal:document.getElementById('analysisDialog').matches(':modal'),
    primaryW:Math.round(document.querySelector('.workspacePrimary').getBoundingClientRect().width)}))()`);
  assert.equal(reviewDock.open,'analysisDialog');
  assert.equal(reviewDock.modal,false);
  assert(reviewDock.primaryW<primaryBeforeDock-40,'복기 차트에서도 도킹은 정상 축소');
  await closeWorkspaceDialog(true);
  await pause(250);
  assert.equal(await ev('Boolean(S.screenerReview)'),true,'도킹 조작 뒤 복기 유지');

  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'screener reopened from review');
  const back = await ev(`(()=>({
    scope:document.getElementById('scScope').value,
    group:document.getElementById('scGroup').value,
    volume:document.getElementById('scVolume').checked,
    min:document.getElementById('scVolumeMin').value,
    view:Array.from(document.querySelectorAll('#scViews button')).find(b=>b.getAttribute('aria-pressed')==='true')?.dataset.scView||null,
    sort:document.querySelector('[data-sc-col=close]').getAttribute('aria-sort'),
    scroll:document.getElementById('scScroll').scrollTop,
    rows:document.querySelectorAll('#scRows tr').length,
    action:document.activeElement.dataset?.scAction||null,
    symbol:document.activeElement.closest('tr')?.dataset.symbol||null}))()`);
  assert.equal(back.scope,'watch');assert.equal(back.group,setup.main);
  assert.equal(back.volume,true);assert.equal(back.min,'1.5');
  assert.equal(back.view,'all');assert.equal(back.sort,'ascending');
  assert.equal(Math.abs(back.scroll-savedScrollBeforeChart)<=2,true,'복기에서 돌아와도 스크롤 유지');
  assert.equal(back.rows,11);
  assert.deepEqual({action:back.action,symbol:back.symbol},{action:'chart',symbol:'AAPL'},'돌아온 뒤 이전 차트 버튼 초점');
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")'),watchSaved,'복기 왕복도 관심그룹 읽기만');

  // 서버 확정일 검사는 통과했지만 화면의 가격·거래량 검증에서 걸린 일봉도 복구할 수 있어야 한다.
  const badFrames = await request(URL,'/api/screener/frames?codes=AAA,BBB');
  assert.deepEqual(badFrames.rows.map(row=>row.status),['ready','ready'],'손상 자료가 기존 서버에서 확정일 검사는 통과하는 경로');
  const readAction = code => ev(`(()=>{
    const tr=document.querySelector('#scRows tr[data-symbol="${code}"]');
    const button=tr.querySelector('button');
    return {status:tr.dataset.status,action:button?.dataset.scAction||null,label:button?.textContent||null,reason:tr.cells[4].textContent};
  })()`);
  for (const [code, reason] of [['AAA',/고가·저가/],['BBB',/일봉 거래량이 정수가 아니/]]) {
    const row = await readAction(code);
    assert.equal(row.status,'pending');
    assert.match(row.reason,reason);
    assert.equal(row.action,'prepare',code+' 손상 일봉은 차트 보기 대신 재조회');
    assert.equal(row.label,'일봉 다시 받기');
  }
  const beforeRepair = (await trace()).events.length;
  const unaffected = (await rows()).filter(r=>r.symbol!=='AAA');
  await clickElement('#scRows tr[data-symbol="BBB"] [data-sc-action="prepare"]');
  await until(()=>ev(`!document.getElementById('scSearch').disabled && document.getElementById('scNotice').textContent.includes('BBB · 일봉 거래량')`),'재조회에서도 이상이면 보류 안내');
  assert.equal((await readAction('BBB')).status,'pending','같은 이상이 남으면 보류 유지');
  assert.equal((await readAction('BBB')).action,'prepare','다시 시도할 수 있게 버튼 유지');
  await clickElement('#scRows tr[data-symbol="AAA"] [data-sc-action="prepare"]');
  await until(()=>ev(`!document.getElementById('scSearch').disabled && document.querySelector('#scRows tr[data-symbol="AAA"]').dataset.status==='match'`),'정상 일봉으로 해당 행 재판정');
  assert.equal((await readAction('AAA')).action,'chart','검증된 일봉에만 차트 보기 허용');
  assert.deepEqual((await rows()).filter(r=>r.symbol!=='AAA'),unaffected,'다른 행과 정렬 결과 유지');
  const repairEvents = (await trace()).events.slice(beforeRepair);
  assert.deepEqual(repairEvents.filter(e=>e.kind==='screener-prepare').map(e=>e.symbol),['BBB','AAA'],'누른 종목만 각각 한 번 재조회');
  assert.equal(repairEvents.filter(e=>['screener-frames','received','delivered'].includes(e.kind)).length,0,'일괄 재검색이나 기본 차트 조회 없음');

  await ev(`(()=>{const s=document.getElementById('scScope');s.value='us';
    s.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`);
  await pause(100);
  assert.equal(await ev('document.getElementById("scGroupField").hidden'),true);
  assert.equal(await ev('document.getElementById("scKindField").hidden'),false);
  assert.match(await ev('document.getElementById("scOptions").textContent'),/관심종목 제외 후 7종목/);
  const usExpected = ['AEHR','CLMB','EVER','HLIO','TNC','UPWK','IWM'];
  const beforeUs = (await trace()).events.length;
  await clickElement('#scSearch');
  await until(()=>ev('!document.getElementById("scSearch").disabled && document.querySelectorAll("#scRows tr").length===7'),'US screener results');
  const usEvents = (await trace()).events.slice(beforeUs);
  const usGet = usEvents.filter(e=>e.kind==='screener-frames');
  assert.equal(usGet.length,1);
  assert.deepEqual(usGet[0].codes,usExpected,'관심그룹 전부와 중복되는 IJR 제외');
  assert.equal(usEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0);
  assert((await rows()).every(r=>r.status==='pending'),'저장 봉 없는 발굴 목록은 판단 보류');
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")'),watchSaved);

  const beforePrepare = (await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="CLMB"] [data-sc-action="prepare"]');
  await until(()=>ev('document.getElementById("scNotice").textContent.includes("결과를 갱신")'),'CLMB prepare applied');
  const prepareEvents = (await trace()).events.slice(beforePrepare);
  const prepares = prepareEvents.filter(e=>e.kind==='screener-prepare');
  assert.equal(prepares.length,1,'일봉 받기는 한 종목만');
  assert.equal(prepares[0].symbol,'CLMB');
  assert.equal(prepareEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'준비는 저장 일봉만 갱신');
  assert.match(await ev('document.getElementById("scNotice").textContent'),/CLMB · 일봉 확인/);
  await clickElement('#scViews [data-sc-view="match"]');
  await until(()=>ev('document.querySelectorAll("#scRows tr").length===1 && document.querySelector("#scRows tr").dataset.symbol==="CLMB"'),'CLMB updated row');
  const clmb = await rows();
  assert.deepEqual(clmb.map(r=>({symbol:r.symbol,status:r.status})),[{symbol:'CLMB',status:'match'}]);
  assert.equal(await ev('document.querySelector("#scRows tr [data-sc-action]").dataset.scAction'),'chart');
  assert.match(await ev('document.getElementById("scStatus").textContent'),/7종목/);
  assert.match(await ev('document.getElementById("scStatus").textContent'),/충족 1/);
  assert.match(await ev('document.getElementById("scStatus").textContent'),/보류 6/);
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")'),watchSaved);

  await clickElement('#scClose');
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'screener final close');
  assert.equal(await ev('document.activeElement.id'),'openScreener');

  // 내장 종목·기존 캐시가 있어도 최신 조회 실패 시에는 복기 봉과 선택 시점을 그대로 둔다.
  await ev(`(()=>{window.__returnFrame=S.screenerReview;
    LIVE_D.AAPL={...S.screenerReview,fetchedAt:'2025-01-01T00:00:00Z',oldFixture:true};return true;})()`);
  const beforeLatest=(await trace()).events.length;
  await config({restError:true,holdSymbol:'AAPL'});
  await clickElement('#btnRecentTop');
  await until(async()=>(await trace()).events.slice(beforeLatest).some(e=>e.kind==='received'&&e.symbol==='AAPL'),'복기에서 명시한 최신 조회 대기');
  assert.equal(await ev('S.screenerReview===window.__returnFrame && __CF.frameNow()===S.screenerReview && document.getElementById("btnRecentTop").disabled && document.getElementById("btnRecent").disabled'),true,'대기 중 복기 유지·중복 클릭 잠금');
  await config({release:true});
  await until(()=>ev('!S.refreshing && document.getElementById("reviewReturnNotice").textContent.includes("검색 당시 차트를 유지")'),'최신 조회 실패 안내');
  assert.equal(await ev('S.screenerReview===window.__returnFrame && S.selectedAsOf===S.screenerReview.lastConfirmedTime && LIVE_D.AAPL.oldFixture'),true,'실패하면 캐시로 바꾸지 않음');
  await config({restError:false});
  await clickElement('#btnRecentTop');
  await until(()=>ev('!S.screenerReview && !S.refreshing && S.symbol==="AAPL" && S.selectedAsOf===null'),'최신 일봉 확인 뒤 복기 해제');
  await pause(200);
  assert.equal(await ev('!LIVE_D.AAPL.oldFixture && __CF.frameNow()===LIVE_D.AAPL && !document.getElementById("reviewReturnNotice").textContent && !document.body.dataset.screenerReview'),true,'성공한 응답만 최신 차트에 반영');
  const latestEvents=(await trace()).events.slice(beforeLatest).filter(e=>['received','delivered'].includes(e.kind));
  assert.deepEqual(latestEvents.map(e=>[e.kind,e.symbol]),[['received','AAPL'],['received','AAPL'],['delivered','AAPL']],'실패·성공 각각 단일 조회, 전환 뒤 중복 조회 없음');
  await ev('delete window.__returnFrame;Watchlist.reset();void 0');
  await config({reset:true});
  await checkErrors();
  evidence.push({scenario:'스크리너 검색·관심그룹 읽기·정렬/스크롤/조건 복원·복기·도킹·CLMB 준비',
    watch:{groups:setup.groups.length,symbols:mainSymbols.length,codes:expectedCodes},
    us:{excluded:'IJR',codes:usExpected},review:{basis:review.basis,close:review.close,decision:review.decision},
    lateResponse:'closed before release'});
  console.log('PASS 스크리너 전체 폭·조건 변경 무검색·관심그룹 읽기·정렬/스크롤 복원·미래 봉 제외 복기·도킹·CLMB 단일 준비');
}

/* 미국 섹터 관찰판과 상세 이동. 합성 저장 일봉은 페이지를 열기 전에 준비하고,
   전체 실행에서는 다른 시나리오 뒤에 두어 이 시나리오의 비축 자료가 앞선 검사에 섞이지 않게 한다. */
async function sectorScenario() {
  // 이전 페이지의 섹터 자동 확인 타이머가 새 실행 기록에 섞이지 않게 먼저 멈춘다.
  if(await ev('Boolean(window.__CF)').catch(()=>false))await ev('window.SectorPanel?.pause?.();void 0');
  await config({reset:true});
  // 관찰판은 페이지를 열 때 저장 자료를 먼저 읽으므로, 합성 일봉을 그 전에 넣는다.
  const seeded = await request(URL,'/api/test/sector-screener','POST',{});
  assert.equal(seeded.basis,'2026-09-04','섹터 기준일');
  assert.equal(typeof seeded.engineInstalled,'boolean','Rust 실행기 설치 여부');
  const sessionStart = (await trace()).events.length;
  await navigate();
  await cmd('/window/rect','POST',{width:1280,height:900});
  await pause(250);
  await ev('S.autoRef=false;window.scrollTo(0,0);void 0');
  const initialSymbol = await ev('S.symbol');

  const rects = () => ev(`(() => {
    const box = id => { const r=document.getElementById(id).getBoundingClientRect();
      return [Math.round(r.x),Math.round(r.y),Math.round(r.width),Math.round(r.height)]; };
    return {chart:box('chartWrap'),watch:box('watchlistPanel')};
  })()`);
  const rows = () => ev(`Array.from(document.querySelectorAll('#scRows tr'),tr=>({
    symbol:tr.dataset.symbol,status:tr.dataset.status,strategy:tr.dataset.strategy||''}))`);
  const layout = await rects();

  // 전체 실행에서는 앞선 스크리너 시나리오가 CLMB 일봉을 이미 준비했을 수 있다.
  // 합성 저장소를 지우지 않고도 같은 검사를 이어가도록 실제 저장 상태를 먼저 확인한다.
  const clmbSaved = await request(URL,'/api/screener/frames?codes=CLMB');
  const clmbPrepared = clmbSaved.rows?.[0]?.status==='ready';

  // 상세로 넘어가도 기존 스크리너 검색 조건이 바뀌지 않는지 확인할 상태를 미리 둔다.
  await ev(`(()=>{const t=document.getElementById('scTrend');t.checked=false;
    t.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
  assert.equal(await ev('document.getElementById("scTrend").checked'),false);

  await until(()=>ev('!document.getElementById("openSector").hidden'),'섹터 호출 버튼 표시');
  const earlyReads = (await trace()).events.slice(sessionStart).filter(e=>e.kind==='sector-read');
  assert(earlyReads.every(e=>e.sector===null),'섹터를 누르기 전에는 상세를 읽지 않음');
  assert(earlyReads.every(e=>e.method==='GET'),'섹터 읽기는 GET만');

  const beforeOpen = (await trace()).events.length;
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("sectorPanel").open'),'섹터 관찰판 열림');
  await until(()=>ev('document.getElementById("sectorBasis").textContent.includes("2026-09-04")'),'섹터 기준일 표시');
  await until(()=>ev('document.querySelectorAll("#sectorRows button[data-sector-symbol]").length===11'),'섹터 11행 표시');
  const panel = await ev(`(()=>{const d=document.getElementById('sectorPanel');
    return {modal:d.matches(':modal'),basis:document.getElementById('sectorBasis').textContent,
      symbols:Array.from(document.querySelectorAll('#sectorRows button[data-sector-symbol]'),b=>b.dataset.sectorSymbol),
      disabled:Array.from(document.querySelectorAll('#sectorRows button[data-sector-symbol]')).filter(b=>b.disabled).map(b=>b.dataset.sectorSymbol),
      xlk:document.querySelector('#sectorRows button[data-sector-symbol="XLK"]')?.closest('tr')?.textContent||''};})()`);
  assert.equal(panel.modal,true,'관찰판은 모달');
  assert.match(panel.basis,/2026-09-04/);
  assert.deepEqual(panel.symbols.slice().sort(),['XLB','XLC','XLE','XLF','XLI','XLK','XLP','XLRE','XLU','XLV','XLY']);
  assert.deepEqual(panel.disabled,[],'자료 없는 섹터도 계속 누를 수 있음');
  if(seeded.engineInstalled)assert.match(panel.xlk,/3\.36/,'XLK 5거래일 +3.36%');

  await pause(400);
  const openEvents = (await trace()).events.slice(beforeOpen);
  const overviewReads = earlyReads.concat(openEvents.filter(e=>e.kind==='sector-read'));
  assert.equal(overviewReads.length,1,'overview 저장 자료 한 번 읽기');
  assert.equal(overviewReads[0].sector,null,'overview 요청');
  assert.equal(overviewReads[0].method,'GET');
  assert.equal(openEvents.filter(e=>e.kind==='screener-prepare').length,0,'관찰판은 준비 POST 없음');
  assert.equal(openEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'관찰판은 차트 조회 없음');

  // 닫기·다시 열기에서도 차트와 관심종목 좌표가 그대로여야 한다.
  await clickElement('#sectorClose');
  await until(()=>ev('!document.getElementById("sectorPanel").open'),'섹터판 중간 닫기');
  await until(()=>ev('document.activeElement.id==="openSector"'),'섹터판 닫은 뒤 호출 버튼 초점');
  await pause(250);
  assert.deepEqual(await rects(),layout,'섹터판을 닫으면 차트·관심 좌표 복원');
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("sectorPanel").open && document.getElementById("sectorBasis").textContent.includes("2026-09-04")'),'섹터판 다시 열기');
  await until(()=>ev('document.querySelectorAll("#sectorRows button[data-sector-symbol]").length===11'),'다시 연 섹터 11행');

  const beforeDetail = (await trace()).events.length;
  await clickElement('#sectorRows button[data-sector-symbol="XLK"]');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'XLK 상세 열림');
  await until(()=>ev('!document.getElementById("scSectorSummary").hidden && document.getElementById("scSectorBasis").textContent.includes("2026-09-04")'),'XLK 섹터 요약');
  await until(()=>ev('!document.getElementById("scViews").hidden && document.querySelectorAll("#scRows tr").length>=1'),'XLK 결과 표시');
  const detail = await ev(`(()=>{
    const s=document.getElementById('scSectorSummary'),f=document.getElementById('scForm'),r=document.getElementById('scRows');
    const before=n=>Boolean(s.compareDocumentPosition(n)&Node.DOCUMENT_POSITION_FOLLOWING);
    return {panelOpen:document.getElementById('sectorPanel').open,
      modal:document.getElementById('screenerDialog').matches(':modal'),
      summary:!s.hidden&&s.getBoundingClientRect().height>0,
      beforeForm:before(f),beforeRows:before(r),
      basis:document.getElementById('scSectorBasis').textContent,
      groups:document.getElementById('scSectorGroups').textContent,
      metrics:document.getElementById('scSectorMetrics').textContent,
      backHidden:document.getElementById('scBackSector').hidden,
      trend:document.getElementById('scTrend').checked};})()`);
  assert.equal(detail.panelOpen,false,'상세는 기존 스크리너 모달로 이동');
  assert.equal(detail.modal,true,'스크리너 모달 유지');
  assert.equal(detail.summary,true);
  assert.equal(detail.beforeForm,true,'섹터 요약이 검색 폼 위');
  assert.equal(detail.beforeRows,true,'섹터 요약이 결과 행 위');
  assert.match(detail.basis,/2026-09-04/);
  assert.match(detail.groups,/반도체 장비·소재/);
  assert.match(detail.groups,/전자·컴퓨터 유통/);
  assert.equal(detail.backHidden,false,'섹터로 돌아가기 버튼 표시');
  assert.equal(detail.trend,false,'상세 이동은 기존 검색 조건을 바꾸지 않음');
  if(seeded.engineInstalled)assert(detail.metrics.trim().length>0,'엔진이 있으면 참여도 수치 표시');

  await pause(350);
  const detailEvents = (await trace()).events.slice(beforeDetail);
  const detailReads = detailEvents.filter(e=>e.kind==='sector-read');
  assert.equal(detailReads.length,1,'상세를 열 때 저장 자료 한 번 읽기');
  assert.equal(detailReads[0].sector,'XLK');
  assert.equal(detailReads[0].method,'GET');
  assert.equal(detailEvents.filter(e=>e.kind==='screener-prepare').length,0,'상세는 준비 POST 없음');
  assert.equal(detailEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'상세는 차트 조회 없음');

  await clickElement('#scViews [data-sc-view="all"]');
  await until(async()=>(await rows()).length===2,'XLK 전체 2행');
  const members = await rows();
  assert.deepEqual(members.map(r=>r.symbol).sort(),['AEHR','CLMB']);
  assert.equal(members.find(r=>r.symbol==='AEHR').status,'match','AEHR 확정 일봉·조건 충족');
  assert.equal(members.find(r=>r.symbol==='CLMB').status,clmbPrepared?'match':'pending',clmbPrepared?'CLMB는 앞선 시나리오가 준비한 저장 일봉':'CLMB 저장 일봉 없음');
  if(!clmbPrepared)assert.match(await ev(`document.querySelector('#scRows tr[data-symbol="CLMB"]').textContent`),/없/);
  assert.equal(await ev('document.querySelectorAll("#scRows [data-sc-action=chart]").length'),clmbPrepared?2:1,'차트 보기는 준비된 일봉만');

  await clickElement('#scBackSector');
  await until(()=>ev('document.getElementById("sectorPanel").open && !document.getElementById("screenerDialog").open'),'섹터판 복귀');
  await until(()=>ev('document.querySelectorAll("#sectorRows button[data-sector-symbol]").length===11'),'복귀한 섹터판 11행');
  await until(()=>ev('document.activeElement.dataset?.sectorSymbol==="XLK"'),'XLK 버튼 초점');

  await clickElement('#sectorRows button[data-sector-symbol="XLI"]');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("scSectorSummary").hidden && document.getElementById("scSectorBasis").textContent.includes("2026-09-04")'),'XLI 상세');
  await until(()=>ev('!document.getElementById("scViews").hidden'),'XLI 결과 탭');
  await clickElement('#scViews [data-sc-view="all"]');
  await until(async()=>(await rows()).length===2,'XLI 전체 2행');
  const xliRows = await rows();
  assert.deepEqual(xliRows.map(r=>r.symbol).sort(),['HLIO','TNC']);
  assert(xliRows.every(r=>r.status==='pending'),'XLI 등록 종목은 저장 일봉 없음');
  assert.equal(await ev('document.querySelectorAll("#scRows [data-sc-action=chart]").length'),0);
  assert.match(await ev('document.getElementById("scSectorGroups").textContent'),/특수 산업기계/);

  // 명시적 준비에서 확정일만 맞는 자료는 여전히 보류, 거래일까지 맞으면 해당 행만 갱신한다.
  const beforePrepare = (await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="HLIO"] [data-sc-action="prepare"]');
  await until(()=>ev(`!document.getElementById('scSearch').disabled &&
    document.getElementById('scNotice').textContent.includes('거래일이 빠져')`),'HLIO 거래일 누락은 재조회 뒤에도 보류');
  assert.deepEqual(await rows(),xliRows,'거래일 검증 실패 시 차트 대상 불변');
  assert.equal(await ev('document.querySelectorAll("#scRows [data-sc-action=chart]").length'),0);
  await clickElement('#scRows tr[data-symbol="TNC"] [data-sc-action="prepare"]');
  await until(()=>ev(`!document.getElementById('scSearch').disabled &&
    document.getElementById('scNotice').textContent.includes('TNC · 일봉 확인')`),'TNC 같은 기준일의 저장 행 갱신');
  assert.deepEqual((await rows()).filter(row=>row.symbol!=='TNC'),xliRows.filter(row=>row.symbol!=='TNC'));
  assert.equal(await ev('document.querySelector("#scRows [data-sc-action=chart]").closest("tr").dataset.symbol'),'TNC');
  assert.match(await ev('document.getElementById("scSectorMetrics").textContent'),/참여도는 다시 검색/);
  const explicitEvents = (await trace()).events.slice(beforePrepare);
  assert.deepEqual(explicitEvents.filter(e=>e.kind==='screener-prepare').map(e=>e.symbol),['HLIO','TNC']);
  assert.deepEqual(explicitEvents.filter(e=>e.kind==='sector-read').map(e=>e.sector),['XLI','XLI']);
  assert.equal(explicitEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'일봉 준비 이외의 종목 차트 조회 없음');

  await clickElement('#scBackSector');
  await until(()=>ev('document.activeElement.dataset?.sectorSymbol==="XLI"'),'XLI 버튼 초점');

  await clickElement('#sectorRows button[data-sector-symbol="XLF"]');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("scSectorSummary").hidden && document.getElementById("scSectorBasis").textContent.includes("2026-09-04")'),'XLF 상세');
  await pause(200);
  const xlfUi = await ev(`(()=>({
    rows:document.querySelectorAll('#scRows tr[data-symbol]').length,
    groups:document.getElementById('scSectorGroups').textContent,
    metrics:document.getElementById('scSectorMetrics').textContent,
    summary:!document.getElementById('scSectorSummary').hidden}))()`);
  assert.equal(xlfUi.summary,true);
  assert.equal(xlfUi.rows,0,'업종 미등록 섹터는 종목 행 없음');
  assert(!/반도체 장비·소재|전자·컴퓨터 유통|AEHR/.test(xlfUi.groups+xlfUi.metrics),'XLF에 XLK 업종·종목 없음');
  await clickElement('#scBackSector');
  await until(()=>ev('document.activeElement.dataset?.sectorSymbol==="XLF"'),'XLF 버튼 초점');

  // 늦은 XLK 상세: XLF로 옮긴 뒤 응답이 도착해도 XLF의 빈 업종을 덮지 않는다.
  await config({holdSectorDetail:'XLK'});
  const beforeLate = (await trace()).events.length;
  await clickElement('#sectorRows button[data-sector-symbol="XLK"]');
  await until(async()=>(await trace()).events.some(e=>e.kind==='sector-hold'&&e.sector==='XLK'),'XLK 상세 응답 대기');
  await clickElement('#scBackSector');
  await until(()=>ev('document.getElementById("sectorPanel").open && !document.getElementById("screenerDialog").open'),'대기 중 섹터판');
  await until(()=>ev('document.querySelectorAll("#sectorRows button[data-sector-symbol]").length===11'),'대기 중 섹터판 11행');
  await clickElement('#sectorRows button[data-sector-symbol="XLF"]');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("scSectorSummary").hidden && document.getElementById("scSectorBasis").textContent.includes("2026-09-04")'),'XLF 상세 재진입');
  await pause(200);
  await config({releaseSectorDetail:true});
  await pause(900);
  const late = await ev(`(()=>({
    panel:document.getElementById('sectorPanel').open,
    dialog:document.getElementById('screenerDialog').open,
    summary:!document.getElementById('scSectorSummary').hidden,
    basis:document.getElementById('scSectorBasis').textContent,
    rows:Array.from(document.querySelectorAll('#scRows tr[data-symbol]'),tr=>tr.dataset.symbol),
    groups:document.getElementById('scSectorGroups').textContent,
    metrics:document.getElementById('scSectorMetrics').textContent,
    searchDisabled:document.getElementById('scSearch').disabled,
    searchText:document.getElementById('scSearch').textContent}))()`);
  assert.equal(late.panel,false);
  assert.equal(late.dialog,true);
  assert.equal(late.summary,true);
  assert.match(late.basis,/2026-09-04/);
  assert.deepEqual(late.rows,[],'늦은 XLK 행이 XLF에 섞이지 않음');
  assert(!/반도체 장비·소재|전자·컴퓨터 유통|AEHR/.test(late.groups+late.metrics),'늦은 XLK 업종 격리');
  assert.equal(late.searchDisabled,false);
  assert.match(late.searchText,/검색/);
  assert.equal((await trace()).events.slice(beforeLate).filter(e=>e.kind==='screener-prepare').length,0,'늦은 응답 왕복에도 준비 POST 없음');

  await clickElement('#scBackSector');
  await until(()=>ev('document.getElementById("sectorPanel").open && !document.getElementById("screenerDialog").open'),'마지막 섹터판');
  await until(()=>ev('document.activeElement.dataset?.sectorSymbol==="XLF"'),'마지막 섹터 버튼 초점');
  await clickElement('#sectorClose');
  await until(()=>ev('!document.getElementById("sectorPanel").open'),'섹터판 닫기');
  await until(()=>ev('document.activeElement.id==="openSector"'),'섹터판 닫은 뒤 호출 버튼 초점');
  assert.equal(await ev('S.symbol'),initialSymbol,'섹터판은 차트 종목을 바꾸지 않음');
  await pause(250);
  assert.deepEqual(await rects(),layout,'섹터판을 닫으면 차트·관심 좌표 복원');

  // 복기 왕복: 저장 일봉의 같은 기준일로 차트를 열고 기존 #openScreener로 돌아온다.
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("sectorPanel").open && document.getElementById("sectorBasis").textContent.includes("2026-09-04")'),'복기용 섹터판');
  await until(()=>ev('document.querySelectorAll("#sectorRows button[data-sector-symbol]").length===11'),'복기용 섹터 11행');
  await clickElement('#sectorRows button[data-sector-symbol="XLK"]');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("scSectorSummary").hidden && document.getElementById("scSectorBasis").textContent.includes("2026-09-04")'),'복기용 XLK 상세');
  await until(async()=>(await rows()).length===2,'복기용 XLK 2행');
  await clickElement('#scViews [data-sc-view="all"]');
  await clickElement('[data-sc-sort="symbol"]');
  assert.deepEqual((await rows()).map(r=>r.symbol),['AEHR','CLMB'],'종목 오름차순');
  assert.equal(await ev('document.querySelector("[data-sc-col=symbol]").getAttribute("aria-sort")'),'ascending');
  await ev(`(()=>{const s=document.getElementById('scScroll');
    s.scrollTop=s.scrollHeight;s.dispatchEvent(new Event('scroll'));return true;})()`);
  await pause(80);
  const savedTop = await ev('document.getElementById("scScroll").scrollTop');

  await ev(`document.querySelector('#scRows tr[data-symbol="AEHR"] [data-sc-action="chart"]').focus({preventScroll:true})`);
  assert.equal(await ev('document.activeElement.closest("tr")?.dataset.symbol'),'AEHR');
  const beforeReview = (await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="AEHR"] [data-sc-action="chart"]');
  await until(()=>ev('Boolean(S.screenerReview)&&S.symbol==="AEHR"&&!document.getElementById("screenerDialog").open'),'AEHR 복기 차트');
  const review = await ev(`(()=>{const f=S.screenerReview;
    const later=t=>t>'2026-09-04';
    return {basis:f.lastConfirmedTime,last:f.candles.at(-1).time,
      future:f.candles.filter(c=>later(c.time)).length,
      lines:Object.values(f.lines).flat().filter(p=>later(p.time)).length,
      marks:Object.values(f.marks).flat().filter(p=>later(p.time)).length,
      body:document.body.dataset.screenerReview,
      basisLine:document.getElementById('basisLine').textContent,
      selected:S.selectedAsOf};})()`);
  assert.equal(review.basis,'2026-09-04');
  assert.equal(review.last,'2026-09-04');
  assert.equal(review.selected,'2026-09-04');
  assert.equal(review.future,0,'복기 차트에 미래 봉 없음');
  assert.equal(review.lines,0,'복기 차트에 미래 평균선 없음');
  assert.equal(review.marks,0,'복기 차트에 미래 마커 없음');
  assert.equal(review.body,'true');
  assert.match(review.basisLine,/스크리너 복기/);
  assert.equal((await trace()).events.slice(beforeReview).filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'복기는 저장 봉만 사용');
  await screenshot('sector-review');

  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'복기에서 스크리너 복귀');
  await until(()=>ev('!document.getElementById("scSectorSummary").hidden && document.getElementById("scSectorBasis").textContent.includes("2026-09-04")'),'복귀 뒤 섹터 요약');
  await until(async()=>(await rows()).length===2,'복귀 뒤 결과 2행');
  const restored = await ev(`(()=>({
    trend:document.getElementById('scTrend').checked,
    view:Array.from(document.querySelectorAll('#scViews button')).find(b=>b.getAttribute('aria-pressed')==='true')?.dataset.scView||null,
    sort:document.querySelector('[data-sc-col=symbol]').getAttribute('aria-sort'),
    scroll:document.getElementById('scScroll').scrollTop,
    symbols:Array.from(document.querySelectorAll('#scRows tr'),tr=>tr.dataset.symbol),
    focusAction:document.activeElement.dataset?.scAction||null,
    focusSymbol:document.activeElement.closest('tr')?.dataset.symbol||null,
    basis:document.getElementById('scSectorBasis').textContent,
    groups:document.getElementById('scSectorGroups').textContent}))()`);
  assert.equal(restored.trend,false);
  assert.equal(restored.view,'all');
  assert.equal(restored.sort,'ascending');
  assert.equal(Math.abs(restored.scroll-savedTop)<=2,true,'복기 왕복 뒤 스크롤 복원');
  assert.deepEqual(restored.symbols,['AEHR','CLMB']);
  assert.deepEqual({action:restored.focusAction,symbol:restored.focusSymbol},{action:'chart',symbol:'AEHR'},'복귀 뒤 이전 차트 버튼 초점');
  assert.match(restored.basis,/2026-09-04/);
  assert.match(restored.groups,/반도체 장비·소재/);

  const sectorEvents = (await trace()).events.slice(sessionStart);
  assert(sectorEvents.filter(e=>e.kind==='sector-read').every(e=>e.method==='GET'),'섹터 읽기는 GET만');
  assert(overviewReads.some(e=>e.sector===null&&e.method==='GET'),'초기 overview GET 기록');
  assert(sectorEvents.some(e=>e.kind==='sector-read'&&e.sector==='XLK'),'XLK 상세 GET 기록');
  assert(sectorEvents.some(e=>e.kind==='sector-read'&&e.sector==='XLF'),'XLF 상세 GET 기록');
  assert.deepEqual(sectorEvents.filter(e=>e.kind==='screener-prepare').map(e=>e.symbol),
    ['HLIO','TNC'],'명시적으로 누른 두 종목 외에는 자동 준비 POST 없음');

  await clickElement('#scClose');
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'복기 화면으로 닫기');
  await until(()=>ev('document.activeElement.id==="openScreener"'),'복기 화면에서 호출 버튼 초점');
  await checkErrors();

  // 화면과 별도로 production 응답의 날짜·행 계약과 수치를 확인한다.
  const overview = await request(URL,'/api/sector-screener');
  assert.equal(overview.schema,'sector-screener-v1');
  assert.equal(overview.mode,'overview');
  assert.equal(overview.asOf,'2026-09-04');
  assert.equal(overview.benchmark,'IWM');
  assert.equal(overview.benchmarkStatus,'ready','IWM 기준 일봉 준비');
  assert.equal(overview.sectors.length,11,'섹터 11개');
  const summary = Object.fromEntries(overview.sectors.map(s=>[s.symbol,s]));
  assert.equal(summary.XLK.dataStatus,'ready');
  assert.equal(summary.XLI.dataStatus,'ready');
  assert.equal(summary.XLF.dataStatus,'missing','XLF 저장 일봉 없음');
  if(seeded.engineInstalled){
    assert.equal(overview.engineStatus,'ready');
    assert.equal(summary.XLK.value.returnShort,0.0336,'Rust가 돌려준 XLK 5거래일 수익률은 소수 비율');
    assert.equal(summary.XLK.value.relShort,0.0289,'같은 기간 IWM 대비 수익률 차이');
  }else{
    assert.equal(overview.engineStatus,'unavailable');
    assert.equal(summary.XLK.value,null,'실행기가 없으면 관찰값 없음');
  }
  const statusMap = detail => Object.fromEntries(detail.rows.map(r=>[r.symbol,r.status]));
  const xlkDetail = await request(URL,'/api/sector-screener?sector=XLK');
  assert.equal(xlkDetail.mode,'detail');
  assert.equal(xlkDetail.asOf,'2026-09-04');
  assert.equal(xlkDetail.sector.symbol,'XLK');
  assert.deepEqual(xlkDetail.groups.map(g=>g.name),['반도체 장비·소재','전자·컴퓨터 유통']);
  assert.deepEqual(statusMap(xlkDetail),{AEHR:'ready',CLMB:clmbPrepared?'ready':'missing'});
  const xliDetail = await request(URL,'/api/sector-screener?sector=XLI');
  assert.deepEqual(xliDetail.groups.map(g=>g.name),['특수 산업기계']);
  assert.deepEqual(statusMap(xliDetail),{HLIO:'calendar-gap',TNC:'ready'});
  const xlfDetail = await request(URL,'/api/sector-screener?sector=XLF');
  assert.deepEqual(xlfDetail.groups,[]);
  assert.deepEqual(xlfDetail.assets,[]);
  assert.deepEqual(xlfDetail.rows,[]);
  if(seeded.engineInstalled){
    assert.equal(xlkDetail.engineStatus,'ready');
    assert.equal(xliDetail.engineStatus,'ready');
  }

  await config({reset:true});
  evidence.push({scenario:'미국 섹터 관찰·상세 이동·늦은 응답 격리·복기 왕복',
    basis:seeded.basis,engineInstalled:seeded.engineInstalled,clmbPrepared,
    xlk:{members:{AEHR:'ready',CLMB:clmbPrepared?'ready':'missing'},groups:xlkDetail.groups.length},
    xli:{members:statusMap(xliDetail),explicitPrepare:['HLIO','TNC']},
    xlf:{groups:xlfDetail.groups.length,rows:xlfDetail.rows.length},
    lateResponse:'XLK released after XLF'});
  console.log('PASS 미국 섹터 11행·기준일·업종/종목 상세·늦은 응답 격리·복기 왕복');
}

/* v2 섹터·업종 탐색 인수 시험. 모의서버 기본값은 404(구서버)이고, 이 시나리오에서만
   /api/test/config로 v2를 켠다. 카탈로그·개요·노드 본문은 mock이 만들지 않고
   production sector_explorer.handle이 저장 프레임에서 만든다. */
async function explorerScenario() {
  if(await ev('Boolean(window.__CF)').catch(()=>false))await ev('window.SectorExplorer?.pause?.();window.SectorPanel?.pause?.();void 0');
  await config({reset:true});
  await cmd('/window/rect','POST',{width:1280,height:900});

  // 1) 구서버 회귀: v2 주소가 없으면 상단 버튼은 기존 관찰판만 열고 가상 ITA를 만들지 않는다.
  await navigate();
  await until(()=>ev('!document.getElementById("openSector").hidden'),'구서버 섹터 버튼');
  assert.equal(await ev('window.SectorExplorer?.available===true'),false,'v2 404에서는 탐색을 사용하지 않음');
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("sectorPanel").open'),'구서버 관찰판');
  await until(()=>ev('document.querySelectorAll("#sectorRows button[data-sector-symbol]").length===11'),'구서버 11행');
  const oldUi = await ev(`(()=>({dialogs:document.querySelectorAll('dialog[open]').length,
    screener:document.getElementById('screenerDialog').open,
    catalog:!document.getElementById('seCatalog').hidden,
    ita:Boolean(document.querySelector('[data-se-node="industry-us-aerospace-defense"]'))}))()`);
  assert.deepEqual(oldUi,{dialogs:1,screener:false,catalog:false,ita:false},'구서버는 기존 진입점만 제공');
  await clickElement('#sectorClose');
  await until(()=>ev('!document.getElementById("sectorPanel").open && document.activeElement.id==="openSector"'),'구서버 관찰판 닫기');
  const oldEvents=(await trace()).events;
  assert(oldEvents.some(e=>e.kind==='explorer-404'),'구서버 v2 404 기록');
  assert(!oldEvents.some(e=>e.kind==='explorer-node'),'구서버에서 상세 경로를 부르지 않음');

  // 2) v2를 켜고 완전히 빈 저장소에서 목록·검색·확장·경로·빈 ITA를 확인한다.
  await config({reset:true,sectorExplorerV2:true});
  const seeded=await request(URL,'/api/test/explorer','POST',{scenario:'empty'});
  assert.equal(seeded.basis,'2026-09-04','v2 기준일');
  assert.equal(seeded.v2Module,true,'scripts/sector_explorer.py 구현 필요');
  const v2Start=(await trace()).events.length;
  await navigate();
  await ev('S.autoRef=false;void 0');
  await until(()=>ev('Boolean(window.SectorExplorer && window.SectorExplorer.available)'),'v2 카탈로그',30000);
  await until(()=>ev('window.SectorExplorer.overview?.asOf==="2026-09-04"'),'v2 개요',30000);
  await pause(250);

  const setup=await ev(`(()=>{
    Watchlist.reset();
    for(const [symbol,name] of [['AAPL','Apple'],['MSFT','Microsoft'],['005930.KS','삼성전자']])Watchlist.addSymbol(symbol,name);
    Watchlist.addGroup('ETF 관심');Watchlist.addSymbol('IWM','iShares Russell 2000 ETF');
    const main=Watchlist.state.groups[0].id;Watchlist.state.activeGroupId=main;Watchlist.render();
    return {main};})()`);
  const watchSaved=await ev('localStorage.getItem("cf_watchlists_v1")');
  assert.equal(typeof watchSaved,'string');

  // 일반 대상 7행을 먼저 만든 뒤 같은 대화상자에서 v2로 이동한다.
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open'),'스크리너 열기');
  await ev(`(()=>{const n=document.getElementById('scScope');n.value='us';n.dispatchEvent(new Event('change'));return true;})()`);
  await pause(150);
  const beforeUs=(await trace()).events.length;
  await clickElement('#scSearch');
  await until(()=>ev('document.querySelectorAll("#scRows tr").length===7'),'일반 7행',30000);
  const usRows=await ev(`Array.from(document.querySelectorAll('#scRows tr'),tr=>tr.dataset.symbol)`);
  assert.equal(usRows.length,7,'일반 미국 새 종목 7행');
  assert.deepEqual(usRows.slice().sort(),['AEHR','CLMB','EVER','HLIO','TNC','UPWK','IJR'].sort(),'IWM이 다른 관심그룹에 있으면 일반 목록에는 IJR이 남음');
  const usSearch=(await trace()).events.slice(beforeUs).filter(e=>e.kind==='screener-frames');
  assert.equal(usSearch.length,1,'일반 검색 GET 1회');

  const beforeExplore=(await trace()).events.length;
  await ev(`(()=>{const n=document.getElementById('scScope');n.value='sectorExplorer';n.dispatchEvent(new Event('change'));return true;})()`);
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("seCatalog").hidden && document.querySelectorAll("#seNodes [data-se-node]").length===11'),'탐색 목록',30000);
  await pause(350);
  const listUi=await ev(`(()=>{
    const xlk=document.querySelector('[data-se-node="sector-xlk"]');
    return {dialogs:document.querySelectorAll('dialog[open]').length,
      dialog:document.querySelector('dialog[open]')?.id||null,
      sector:document.getElementById('sectorPanel').open,
      scope:document.getElementById('scScope').value,
      basis:document.getElementById('seBasis').textContent,
      nodes:Array.from(document.querySelectorAll('#seNodes [data-se-node]'),b=>b.dataset.seNode),
      xlkText:xlk?.textContent||'',ita:Boolean(document.querySelector('[data-se-node="industry-us-aerospace-defense"]')),
      rows:document.querySelectorAll('#scRows tr').length,
      searchHidden:document.getElementById('scForm').querySelector('[aria-label="검색 조건"]').hidden,
      watch:!document.getElementById('seWatch').hidden};})()`);
  assert.equal(listUi.dialogs,1,'열린 대화상자는 하나');
  assert.equal(listUi.dialog,'screenerDialog');
  assert.equal(listUi.sector,false,'v2는 관찰판을 겹쳐 열지 않음');
  assert.equal(listUi.scope,'sectorExplorer');
  assert.equal(listUi.nodes.length,11,'광역 섹터 11행');
  assert.match(listUi.xlkText,/XLK 기술/);assert.match(listUi.xlkText,/등록 종목 2개/);
  assert.equal(listUi.ita,false,'처음에는 업종을 펼치지 않음');
  assert.equal(listUi.rows,0,'목록 모드에는 결과 행이 없음');
  assert.equal(listUi.searchHidden,true,'목록 모드에서는 일반 검색 조건을 숨김');
  assert.equal(listUi.watch,true);
  assert.match(listUi.basis,/광역 섹터 11개/);assert.match(listUi.basis,/업종 ETF 1개/);
  assert.match(listUi.basis,/기준 거래일 2026-09-04/);
  const exploreEvents=(await trace()).events.slice(beforeExplore);
  assert.equal(exploreEvents.filter(e=>e.kind==='screener-prepare').length,0,'목록 개방은 준비 POST 0');
  assert.equal(exploreEvents.filter(e=>e.kind==='received'||e.kind==='delivered').length,0,'목록 개방은 시세 조회 0');
  assert((await trace()).events.slice(v2Start).some(e=>e.kind==='explorer-api'&&e.path.endsWith('/overview')),'개요 GET 사용');
  await screenshot('se-explorer-tree');

  // 목록의 이전 버튼은 원래 일반 결과로 돌아가고, 다시 열어도 같은 단일 대화상자다.
  const beforeOrdinaryBack=(await trace()).events.length;
  await clickElement('#seBack');
  await until(()=>ev('document.getElementById("scScope").value==="us" && document.querySelectorAll("#scRows tr").length===7'),'일반 결과 복귀',30000);
  assert.deepEqual((await ev(`Array.from(document.querySelectorAll('#scRows tr'),tr=>tr.dataset.symbol)`)).sort(),usRows.slice().sort(),'탐색 뒤 일반 7행 불변');
  assert.equal(await ev('document.activeElement.id'),'scScope','일반 복귀 초점');
  assert.equal((await trace()).events.slice(beforeOrdinaryBack).filter(e=>['explorer-node','screener-frames','screener-prepare','received','delivered'].includes(e.kind)).length,0,'이전 목록 복귀는 재검색 0');
  await clickElement('#scClose');
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'일반 결과 닫기');
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("seCatalog").hidden && document.querySelectorAll("#seNodes [data-se-node]").length===11'),'상단 버튼 재진입',30000);

  // 검색은 등록 이름·코드만 찾고 부모를 펼친다. 입력만으로 요청하지 않는다.
  const search=async value=>{
    await ev(`(()=>{const n=document.getElementById('seSearch');n.value=${JSON.stringify(value)};n.dispatchEvent(new Event('input'));return true;})()`);
    await pause(120);
    return ev(`Array.from(document.querySelectorAll('#seNodes [data-se-node]'),b=>b.dataset.seNode)`);
  };
  const refreshReady=async()=>{
    for(let i=0;i<3;i++){
      await clickElement('#seRefresh');
      await pause(350);
      if(await ev('window.SectorExplorer.overview?.benchmark?.dataStatus==="ready"'))return;
    }
    await until(()=>ev('window.SectorExplorer.overview?.benchmark?.dataStatus==="ready"'),'IWM 기준 준비',30000);
  };
  const beforeSearch=(await trace()).events.length;
  for(const query of ['ITA','항공우주','방산']){
    assert.deepEqual(await search(query),['sector-xli','industry-us-aerospace-defense'],query+' 검색 경로');
  }
  assert.equal((await trace()).events.length,beforeSearch,'목록 검색은 서버 호출 0');
  assert.equal(await ev('document.querySelector("[data-se-expand=\\"sector-xli\\"]").getAttribute("aria-expanded")'),'true','검색은 부모 업종을 펼침');
  assert.deepEqual(await search(''),['sector-xlk','sector-xlf','sector-xlv','sector-xly','sector-xlp','sector-xle','sector-xli','sector-xlb','sector-xlre','sector-xlu','sector-xlc']);
  await clickElement("[data-se-expand='sector-xli']");
  await until(()=>ev('Boolean(document.querySelector("[data-se-node=\\"industry-us-aerospace-defense\\"]"))'),'XLI 업종 펼침');
  const expanded=await ev(`(()=>({count:document.querySelectorAll('#seNodes [data-se-node]').length,
    expanded:document.querySelector('[data-se-expand="sector-xli"]').getAttribute('aria-expanded'),
    focus:document.activeElement.dataset?.seExpand||null}))()`);
  assert.equal(expanded.count,13,'XLI 업종 두 줄 추가');
  assert.equal(expanded.expanded,'true');
  assert.equal(expanded.focus,'sector-xli','펼침 뒤 초점 유지');

  const beforeEmptyXlk=(await trace()).events.length;
  await clickElement('[data-se-node="sector-xlk"]');
  await until(()=>ev('document.querySelectorAll("#scRows tr[data-status=pending]").length===2'),'빈 저장소의 XLK 등록 종목 둘 다 보류');
  assert.deepEqual((await ev('Array.from(document.querySelectorAll("#scRows tr"),r=>r.dataset.symbol)')).sort(),['AEHR','CLMB']);
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'빈 XLK에서 목록 복귀');
  assert.equal((await trace()).events.slice(beforeEmptyXlk).filter(e=>['screener-prepare','received','delivered'].includes(e.kind)).length,0);

  // 빈 ITA: ETF 행동과 등록 0을 분리하고, 숫자를 만들어 넣지 않는다.
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('!document.getElementById("seEtf").hidden && document.getElementById("seEtfTitle").textContent.includes("ITA")'),'ITA 상세');
  await until(()=>ev('document.getElementById("scTitle").textContent.includes("항공우주·방산")'),'ITA 제목');
  await until(()=>ev('document.getElementById("seEtfStatus").textContent.includes("저장 일봉 없음") && document.getElementById("scSectorMetrics").textContent.includes("등록 종목 0개")'),'ITA 빈 자료');
  const itaUi=await ev(`(()=>({
    dialogs:document.querySelectorAll('dialog[open]').length,
    catalog:!document.getElementById('seCatalog').hidden,
    back:document.getElementById('seBack').textContent,
    crumb:document.getElementById('seBreadcrumb').textContent,
    etf:document.getElementById('seEtfStatus').textContent,
    metrics:document.getElementById('seEtfMetrics').textContent,
    sectorMetrics:document.getElementById('scSectorMetrics').textContent,
    empty:document.getElementById('scEmpty').textContent,
    rows:document.querySelectorAll('#scRows tr').length,
    chart:Boolean(document.getElementById('seEtfChart')),
    prepare:Array.from(document.querySelectorAll('#seEtfActions [data-se-prepare]'),b=>b.dataset.sePrepare),
    groups:document.getElementById('scSectorGroups').textContent}))()`);
  assert.equal(itaUi.dialogs,1);assert.equal(itaUi.catalog,false);
  assert.equal(itaUi.back,'이전 목록');
  assert.match(itaUi.crumb,/미국 섹터·업종/);assert.match(itaUi.crumb,/XLI 산업재/);assert.match(itaUi.crumb,/ITA 항공우주·방산/);
  assert.match(itaUi.etf,/저장 일봉 없음/);assert.match(itaUi.etf,/IWM 저장 일봉 없음/);
  assert.match(itaUi.metrics,/평가 보류/);assert((itaUi.metrics.match(/—/g)||[]).length>=3,'빈 ETF 수치는 —');
  assert.match(itaUi.sectorMetrics,/등록 종목 0개/);assert.match(itaUi.sectorMetrics,/참여율 —/);
  assert.match(itaUi.empty,/관찰하는 ETF/);assert.match(itaUi.empty,/등록한 개별 종목은 아직 없습니다/);
  assert(!/조건 불충족|참여율 0%|보유종목이 없음/.test(itaUi.sectorMetrics+itaUi.empty),'빈 ITA에 틀린 문구 없음');
  assert.equal(itaUi.rows,0);assert.equal(itaUi.chart,false);
  assert.deepEqual(itaUi.prepare.sort(),['ITA','IWM'],'준비 버튼은 ETF와 IWM 각각');
  assert.equal(itaUi.groups,'');
  await screenshot('se-explorer-ita');

  // 경로의 부모 버튼은 업종에서 부모 섹터 상세로, 이전 목록은 저장한 단계로 돌아간다.
  const beforeCrumb=(await trace()).events.length;
  await ev(`(()=>{const b=Array.from(document.querySelectorAll('#seBreadcrumb button')).find(x=>x.textContent.includes('XLI 산업재'));b.click();return true;})()`);
  await until(()=>ev('document.getElementById("scTitle").textContent.includes("산업재") && document.querySelectorAll("#scRows tr").length===2'),'경로 부모 XLI',30000);
  const xliCrumb=await ev(`(()=>({crumb:document.getElementById('seBreadcrumb').textContent,
    rows:Array.from(document.querySelectorAll('#scRows tr'),tr=>tr.dataset.symbol),
    status:Array.from(document.querySelectorAll('#scRows tr'),tr=>tr.dataset.status)}))()`);
  assert.match(xliCrumb.crumb,/XLI 산업재/);assert(!/ITA/.test(xliCrumb.crumb),'부모 상세 경로에는 선택 업종이 없음');
  assert.deepEqual(xliCrumb.rows.sort(),['HLIO','TNC']);assert(xliCrumb.status.every(s=>s==='pending'),'XLI 등록 종목은 미준비');
  assert.equal(await ev('Boolean(document.getElementById("seEtfChart"))'),false);
  const crumbEvents=(await trace()).events.slice(beforeCrumb);
  assert.deepEqual(crumbEvents.filter(e=>e.kind==='explorer-node').map(e=>e.id),['sector-xli'],'경로 부모는 저장 자료 1회');
  assert.equal(crumbEvents.filter(e=>e.kind==='screener-prepare'||e.kind==='received'||e.kind==='delivered').length,0);
  const beforeCrumbBack=(await trace()).events.length;
  await clickElement('#seBack');
  await until(()=>ev('document.getElementById("scTitle").textContent.includes("항공우주·방산") && document.getElementById("seEtfStatus").textContent.includes("저장 일봉 없음")'),'경로 이전 단계 ITA');
  assert.equal((await trace()).events.slice(beforeCrumbBack).filter(e=>['explorer-node','screener-prepare','received','delivered'].includes(e.kind)).length,0,'이전 목록은 재조회 0');

  // 9) 준비 중 창 닫기: 응답이 늦어도 새 화면을 바꾸지 않고, 다음 단일 준비는 정상이다.
  await config({holdExplorerPrepare:'ITA'});
  const beforePrepare=(await trace()).events.length;
  await clickElement("[data-se-prepare='ITA']");
  await until(async()=>(await trace()).events.some(e=>e.kind==='explorer-prepare-hold'&&e.symbol==='ITA'&&e.headersSent),'ITA 응답 헤더 이후 본문 대기',30000);
  await ev('document.querySelector("[data-se-prepare=\\"ITA\\"]").click();void 0');
  await pause(150);
  assert.equal((await trace()).events.filter(e=>e.kind==='explorer-prepare-hold').length,1,'중복 클릭은 두 번째 POST를 만들지 않음');
  await clickElement('#scClose');
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'준비 중 닫기');
  assert.equal(await ev('document.getElementById("sectorPanel").open'),false,'닫기는 다른 대화상자를 열지 않음');
  await config({releaseExplorerPrepare:true});
  await pause(400);
  await ev('document.getElementById("openSector").focus()');
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("seCatalog").hidden'),'준비 뒤 재진입');
  await pause(3200); // screener_data의 같은 심볼 3초 중복 제한을 피한다.
  assert.deepEqual((await trace()).events.slice(beforePrepare).filter(e=>e.kind==='screener-prepare').map(e=>e.symbol),['ITA'],'늦은 준비는 1회');

  // 3) ITA만 준비한 상태에서도 ETF 차트는 열리고, 등록 종목 0은 유지된다.
  assert.deepEqual(await search('ITA'),['sector-xli','industry-us-aerospace-defense']);
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('!document.getElementById("seEtf").hidden && document.getElementById("seEtfTitle").textContent.includes("ITA")'),'ITA 재상세');
  await until(()=>ev('!document.querySelector("[data-se-prepare=ITA]").disabled'),'두 번째 ITA 준비 가능');
  await clickElement("[data-se-prepare='ITA']");
  await until(()=>ev('Boolean(document.getElementById("seEtfChart")) && !document.getElementById("seEtfChart").disabled && document.getElementById("scNotice").textContent.includes("ETF 자료만 갱신")'),'두 번째 ITA 본문과 상세까지 완료',30000);
  assert.match(await ev('document.getElementById("seEtfStatus").textContent'),/확정 자료 있음/);
  assert.match(await ev('document.getElementById("scSectorMetrics").textContent'),/재검색 필요|등록 종목 0개/,'준비 뒤 참여도는 재검색 안내');
  assert.equal(await ev('document.querySelectorAll("#scRows tr").length'),0,'ITA에 가상 종목을 만들지 않음');
  assert.deepEqual((await trace()).events.slice(beforePrepare).filter(e=>e.kind==='screener-prepare').map(e=>e.symbol),['ITA','ITA'],'수동 준비는 누른 종목만 1회');
  const beforeItaChart=(await trace()).events.length;
  await clickElement('#seEtfChart');
  await until(()=>ev('Boolean(S.screenerReview)&&S.symbol==="ITA"&&!document.getElementById("screenerDialog").open'),'ITA ETF 차트');
  const itaChart=await ev(`(()=>{const f=S.screenerReview;
    return {symbol:f.symbol,basis:f.lastConfirmedTime,last:f.candles.at(-1).time,
      future:f.candles.filter(c=>c.time>'2026-09-04').length,
      lines:Object.values(f.lines).flat().filter(p=>p.time>'2026-09-04').length,
      marks:Object.values(f.marks).flat().filter(p=>p.time>'2026-09-04').length,
      body:document.body.dataset.screenerReview==='true',
      past:!document.getElementById('pastBanner').hidden,
      line:document.getElementById('basisLine').textContent};})()`);
  assert.equal(itaChart.symbol,'ITA');assert.equal(itaChart.basis,'2026-09-04');
  assert.equal(itaChart.last,'2026-09-04');assert.equal(itaChart.future,0);
  assert.equal(itaChart.lines,0);assert.equal(itaChart.marks,0);
  assert.equal(itaChart.body,true);assert.equal(itaChart.past,true);
  assert.match(itaChart.line,/스크리너 복기/);
  await screenshot('se-explorer-ita-chart');
  assert.equal((await trace()).events.slice(beforeItaChart).filter(e=>['received','delivered','screener-prepare'].includes(e.kind)).length,0,'ETF 복기는 차트 조회·준비 0');
  const beforeReturn=(await trace()).events.length;
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("scSectorSummary").hidden && document.getElementById("scTitle").textContent.includes("항공우주·방산")'),'ITA 복귀');
  const returnEvents=(await trace()).events.slice(beforeReturn);
  assert.equal(returnEvents.filter(e=>['explorer-node','screener-frames','screener-prepare','received','delivered'].includes(e.kind)).length,0,'복귀 재검색·준비 0');
  assert.equal(await ev('document.activeElement.id'),'seEtfChart','ETF 차트 버튼으로 초점 복원');
  assert.match(await ev('localStorage.getItem("cf_watchlists_v1")'),/ETF 관심/);

  // 다른 섹터를 다녀와도 ITA의 등록 0과 차트가 유지된다.
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'ITA에서 목록');
  assert.equal(await ev('document.getElementById("seSearch").value'),'ITA','바로 찾은 ITA는 같은 검색어로 복귀');
  await search('');
  await clickElement("[data-se-node='sector-xlk']");
  await until(()=>ev('document.getElementById("scTitle").textContent.includes("기술")'),'XLK 상세');
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'XLK에서 목록');
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('Boolean(document.getElementById("seEtfChart")) && document.getElementById("seEtfTitle").textContent.includes("ITA")'),'ITA 재복귀');
  assert.equal(await ev('document.querySelectorAll("#scRows tr").length'),0,'ITA 등록 0 유지');

  // 3) IWM·ITA만 준비: ITA 관찰값과 ETF 복기가 가능하고 광역·종목 수는 그대로다.
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  const itaSeed=await request(URL,'/api/test/explorer','POST',{scenario:'ita'});
  assert.deepEqual(itaSeed.frames,['IWM','ITA']);
  await pause(300);
  await refreshReady();
  assert.deepEqual(await search('ITA'),['sector-xli','industry-us-aerospace-defense']);
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('Boolean(document.getElementById("seEtfChart"))'),'IWM·ITA 준비 상세',30000);
  const readyIta=await ev(`(()=>({status:document.getElementById('seEtfStatus').textContent,
    metrics:document.getElementById('seEtfMetrics').textContent,
    sector:document.getElementById('scSectorMetrics').textContent,
    rows:document.querySelectorAll('#scRows tr').length,
    groups:document.getElementById('scSectorGroups').textContent}))()`);
  assert.match(readyIta.status,/확정 자료 있음/);assert.match(readyIta.status,/IWM 확정 자료 있음/);
  assert(!/평가 보류/.test(readyIta.metrics),'준비된 ETF는 평가 보류가 아님');
  assert.match(readyIta.metrics,/관찰 (선도|회복 관찰|중립|약화|부진 지속)/);
  assert.match(readyIta.metrics,/5거래일 [+-]?\d/);assert.match(readyIta.metrics,/IWM 대비/);
  assert.match(readyIta.sector,/등록 종목 0개/);assert.equal(readyIta.rows,0);
  assert.equal(readyIta.groups,'');
  await screenshot('se-explorer-ita-ready');

  // 7) XLK 2행과 AEHR 복기 왕복: 정렬·스크롤·초점·재검색 0을 확인한다.
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  await search('');
  const xlkOnly=await request(URL,'/api/test/explorer','POST',{scenario:'xlk'});
  assert.deepEqual(xlkOnly.frames,['XLK','AEHR']);
  await clickElement('[data-se-node="sector-xlk"]');
  await until(()=>ev('document.getElementById("seEtfMetrics").textContent.includes("IWM 비교 보류") && Boolean(document.querySelector("#scRows tr[data-symbol=AEHR] [data-sc-action=chart]"))'),'IWM 없이 XLK 자체 일봉과 AEHR 복기 가능');
  assert.match(await ev('document.getElementById("seEtfStatus").textContent'),/확정 자료 있음 · IWM 저장 일봉 없음/);
  const beforeNoIwm=(await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="AEHR"] [data-sc-action="chart"]');
  await until(()=>ev('S.screenerReview?.symbol==="AEHR" && S.selectedAsOf==="2026-09-04"'),'비교 자료 없는 날의 개별주 복기');
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open && document.activeElement.closest("tr")?.dataset.symbol==="AEHR"'),'비교 보류 상세로 복귀');
  assert.equal((await trace()).events.slice(beforeNoIwm).filter(e=>['explorer-node','screener-prepare','received','delivered'].includes(e.kind)).length,0);
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'비교 보류 상세에서 목록 복귀');
  const fullSeed=await request(URL,'/api/test/explorer','POST',{scenario:'full'});
  assert.deepEqual(fullSeed.frames,['IWM','XLK','XLI','AEHR']);
  await pause(300);
  await refreshReady();
  await clickElement("[data-se-node='sector-xlk']");
  await until(()=>ev('document.querySelectorAll("#scRows tr").length===2 && document.getElementById("scTitle").textContent.includes("기술")'),'XLK 2행',30000);
  const xlkRows=await ev(`Array.from(document.querySelectorAll('#scRows tr'),tr=>({symbol:tr.dataset.symbol,status:tr.dataset.status,
    chart:Boolean(tr.querySelector('[data-sc-action="chart"]')),prepare:Boolean(tr.querySelector('[data-sc-action="prepare"]'))}))`);
  assert.deepEqual(xlkRows.map(r=>r.symbol).sort(),['AEHR','CLMB'],'XLK 등록 2행');
  assert.equal(xlkRows.find(r=>r.symbol==='AEHR').status,'match','AEHR 확정 일봉');
  assert.equal(xlkRows.find(r=>r.symbol==='AEHR').chart,true);
  assert.equal(xlkRows.find(r=>r.symbol==='CLMB').status,'pending','CLMB 미준비');
  assert.equal(xlkRows.find(r=>r.symbol==='CLMB').prepare,true);
  assert.match(await ev('document.getElementById("scSectorMetrics").textContent'),/등록 종목 2개/);
  assert(Boolean(await ev('document.getElementById("seEtfChart")')),'준비된 XLK ETF 차트 버튼');
  await clickElement('[data-sc-sort="symbol"]');
  await ev(`(()=>{const s=document.getElementById('scScroll');s.scrollTop=s.scrollHeight;s.dispatchEvent(new Event('scroll'));return true;})()`);
  await pause(100);
  const xlkTop=await ev('document.getElementById("scScroll").scrollTop');
  const xlkScrollable=await ev('document.getElementById("scScroll").scrollHeight>document.getElementById("scScroll").clientHeight');
  if(xlkScrollable)assert(xlkTop>0,'XLK 상세 스크롤 생성');
  await ev('document.querySelector("#scRows tr[data-symbol=\\"AEHR\\"] [data-sc-action=\\"chart\\"]").focus({preventScroll:true})');
  const xlkTopSaved=await ev('document.getElementById("scScroll").scrollTop');
  const beforeAehr=(await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="AEHR"] [data-sc-action="chart"]');
  await until(()=>ev('Boolean(S.screenerReview)&&S.symbol==="AEHR"&&!document.getElementById("screenerDialog").open'),'AEHR 복기');
  const aehrChart=await ev(`(()=>{const f=S.screenerReview;return {basis:f.lastConfirmedTime,last:f.candles.at(-1).time,
    future:f.candles.filter(c=>c.time>'2026-09-04').length,
    lines:Object.values(f.lines).flat().filter(p=>p.time>'2026-09-04').length,
    marks:Object.values(f.marks).flat().filter(p=>p.time>'2026-09-04').length};})()`);
  assert.equal(aehrChart.basis,'2026-09-04');assert.equal(aehrChart.last,'2026-09-04');
  assert.equal(aehrChart.future,0);assert.equal(aehrChart.lines,0);assert.equal(aehrChart.marks,0);
  await screenshot('se-explorer-aehr-chart');
  // 앞 봉과 다른 전략을 선택해도 같은 검색 판정으로 표시하지 않는다.
  const originalFamily=await ev('S.entryFamily'),otherFamily=originalFamily==='low'?'legacy':'low';
  const decisionLabel=()=>ev('document.getElementById("entryDataStatus").textContent');
  assert.equal(await decisionLabel(),'검색 당시 판정');
  const moveBar=key=>ev(`(()=>{const w=document.getElementById('chartWrap');w.focus();w.dispatchEvent(new KeyboardEvent('keydown',{key:${JSON.stringify(key)},bubbles:true}));return S.selectedAsOf;})()`);
  const earlierDay=await moveBar('ArrowLeft');
  assert(earlierDay<aehrChart.basis);assert.equal(await decisionLabel(),'선택한 봉·전략으로 다시 계산');
  assert(await ev('document.getElementById("basisLine").textContent.includes(fmtT(S.screenerReview.lastConfirmedTime)) && document.getElementById("basisLine").textContent.includes("선택한 봉 "+fmtT(S.selectedAsOf))'));
  assert.equal(await moveBar('ArrowRight'),aehrChart.basis);assert.equal(await decisionLabel(),'검색 당시 판정');
  await clickElement(`[data-entry-family="${otherFamily}"]`);assert.equal(await decisionLabel(),'선택한 봉·전략으로 다시 계산');
  await clickElement(`[data-entry-family="${originalFamily}"]`);assert.equal(await decisionLabel(),'검색 당시 판정');
  assert.equal((await trace()).events.slice(beforeAehr).filter(e=>['received','delivered','screener-prepare'].includes(e.kind)).length,0,'AEHR 복기는 차트 조회·준비 0');
  // 복기 위에서 상단 섹터로 다른 업종을 보아도 원래 종목과 복귀 경로는 바뀌지 않는다.
  const frozenId=await ev('S.screenerReview.decisionIdentity');
  await clickElement('#openSector');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("seCatalog").hidden'),'복기 위의 섹터 목록');
  await search('ITA');
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('document.getElementById("scEmpty").textContent.includes("등록한 개별 종목은 아직 없습니다") && !document.getElementById("scSearch").disabled'),'복기 위의 ITA');
  await pressEscape();
  await until(()=>ev('!document.getElementById("screenerDialog").open && document.activeElement.id==="openSector"'),'상단에서 연 탐색은 Esc로 상단 버튼에 복귀');
  assert.deepEqual(await ev('S.screenerReview.decisionIdentity'),frozenId,'다른 업종을 닫아도 AEHR 확정 장면 유지');
  const beforeAehrReturn=(await trace()).events.length;
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("screenerDialog").open && document.querySelectorAll("#scRows tr").length===2'),'AEHR 복귀');
  const aehrBack=await ev(`(()=>({dialog:document.querySelectorAll('dialog[open]').length,
    sort:document.querySelector('[data-sc-col=symbol]').getAttribute('aria-sort'),
    scroll:document.getElementById('scScroll').scrollTop,
    focus:document.activeElement.dataset?.scAction||null,
    symbol:document.activeElement.closest('tr')?.dataset.symbol||null,
    title:document.getElementById('scTitle').textContent}))()`);
  assert.equal(aehrBack.dialog,1);assert.equal(aehrBack.sort,'ascending');
  assert.equal(Math.abs(aehrBack.scroll-xlkTopSaved)<=2,true,'복기 왕복 뒤 스크롤 복원');
  assert.deepEqual({action:aehrBack.focus,symbol:aehrBack.symbol},{action:'chart',symbol:'AEHR'},'복귀 뒤 AEHR 차트 버튼 초점');
  assert.match(aehrBack.title,/기술/);
  assert.equal((await trace()).events.slice(beforeAehrReturn).filter(e=>['explorer-node','screener-frames','screener-prepare','received','delivered'].includes(e.kind)).length,0,'복귀 재검색·준비 0');
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  await clickElement("[data-se-node='sector-xli']");
  await until(()=>ev('document.querySelectorAll("#scRows tr").length===2 && document.getElementById("scTitle").textContent.includes("산업재")'),'XLI 2행',30000);
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  await clickElement("[data-se-node='sector-xlk']");
  await until(()=>ev('document.querySelectorAll("#scRows tr").length===2 && document.getElementById("scTitle").textContent.includes("기술")'),'XLK 재복귀',30000);
  assert.equal(await ev('document.querySelector("#scRows tr[data-symbol=\\"AEHR\\"]").dataset.status'),'match','다른 섹터를 다녀와도 AEHR 판정 유지');
  assert.equal((await trace()).events.slice(beforeAehr).filter(e=>e.kind==='screener-prepare').length,0,'복기·탐색은 자동 준비 0');

  // 8) 늦은 XLK가 ITA를 덮지 않고, 늦은 응답·첫 실패 뒤에도 이전 성공 자료를 유지한다.
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  await config({holdExplorerNode:'sector-xlk'});
  const beforeLate=(await trace()).events.length;
  await clickElement("[data-se-node='sector-xlk']");
  await until(async()=>(await trace()).events.some(e=>e.kind==='explorer-hold'&&e.id==='sector-xlk'),'XLK 상세 대기',30000);
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'대기 중 목록');
  assert.deepEqual(await search('ITA'),['sector-xli','industry-us-aerospace-defense']);
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('document.getElementById("scTitle").textContent.includes("항공우주·방산")'),'ITA 상세');
  await config({releaseExplorerNode:true});
  await pause(700);
  const lateUi=await ev(`(()=>({title:document.getElementById('scTitle').textContent,
    crumb:document.getElementById('seBreadcrumb').textContent,
    rows:Array.from(document.querySelectorAll('#scRows tr'),tr=>tr.dataset.symbol),
    groups:document.getElementById('scSectorGroups').textContent,
    etf:document.getElementById('seEtfStatus').textContent}))()`);
  assert.match(lateUi.title,/항공우주·방산/);assert.match(lateUi.crumb,/ITA/);
  assert.deepEqual(lateUi.rows,[],'늦은 XLK 행이 ITA에 섞이지 않음');
  assert(!/반도체|AEHR|CLMB/.test(lateUi.groups+lateUi.etf),'늦은 XLK 업종 격리');
  assert.equal((await trace()).events.slice(beforeLate).filter(e=>e.kind==='screener-prepare').length,0,'늦은 응답 준비 POST 0');

  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  await search('');
  await pause(500);
  await config({explorerOverviewError:429});
  for(let i=0;i<3;i++){
    await clickElement('#seRefresh');await pause(400);
    if(await ev('document.getElementById("seCatalogNotice").textContent.includes("지연")'))break;
  }
  await until(()=>ev('document.getElementById("seCatalogNotice").textContent.includes("지연")'),'개요 429 안내',30000);
  assert.equal(await ev('document.querySelectorAll("#seNodes [data-se-node]").length'),13,'429에도 이전 목록 유지');
  for(let i=0;i<3;i++){
    await clickElement('#seRefresh');await pause(400);
    if(!await ev('document.getElementById("seCatalogNotice").textContent.includes("지연")'))break;
  }
  await until(()=>ev('!document.getElementById("seCatalogNotice").textContent.includes("지연")'),'개요 재확인',30000);
  assert.equal(await ev('document.querySelectorAll("#seNodes [data-se-node]").length'),13);

  await config({explorerNodeError:{id:'industry-us-aerospace-defense',status:503}});
  await pause(200);
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('document.getElementById("scNotice").textContent.includes("확인하지 못했어요")'),'노드 첫 실패',30000);
  assert.equal(await ev('document.querySelectorAll("#scRows tr").length'),0,'실패 화면에 가상 행 없음');
  const failText=await ev('document.getElementById("seEtfStatus").textContent+document.getElementById("scSectorMetrics").textContent');
  assert(!/관찰 (선도|회복 관찰|중립|약화|부진 지속)|등록 종목 [1-9]/.test(failText),'실패 화면에 가상 수치 없음');
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'실패 뒤 목록');
  await clickElement("[data-se-node='industry-us-aerospace-defense']");
  await until(()=>ev('!document.getElementById("seEtf").hidden && document.getElementById("seEtfTitle").textContent.includes("ITA")'),'노드 재시도 성공',30000);
  await until(()=>ev('document.getElementById("scSectorMetrics").textContent.includes("등록 종목 0개") && document.getElementById("seEtfStatus").textContent.includes("저장 일봉 없음")'),'노드 재시도 완료',30000);
  assert.match(await ev('document.getElementById("scSectorMetrics").textContent'),/등록 종목 0개/);

  // 동의 토글: 클릭 한 번에 POST 한 번, 끄기도 한 번. 공급처·준비 호출은 없다.
  await clickElement('#seBack');
  await until(()=>ev('!document.getElementById("seCatalog").hidden'),'목록 복귀');
  await until(()=>ev('!document.getElementById("seWatchToggle").disabled'),'자동 갱신 상태 읽기',30000);
  assert.match(await ev('document.getElementById("seWatchStatus").textContent'),/저장 자료만 관찰/);
  const beforeWatch=(await trace()).events.length;
  await ev(`(()=>{const b=document.getElementById('seWatchToggle');b.click();b.click();return true;})()`);
  await until(()=>ev('document.getElementById("seWatchToggle").textContent.includes("끄기")'),'자동 갱신 켜기',30000);
  assert.match(await ev('document.getElementById("seWatchStatus").textContent'),/자동 갱신 대기/);
  await clickElement('#seWatchToggle');
  await until(()=>ev('document.getElementById("seWatchToggle").textContent.includes("켜기")'),'자동 갱신 끄기',30000);
  const watchEvents=(await trace()).events.slice(beforeWatch);
  assert.deepEqual(watchEvents.filter(e=>e.kind==='watch-settings').map(e=>e.enabled),[true,false],'토글 클릭당 POST 1회');
  assert.equal(watchEvents.filter(e=>e.kind==='watch-settings').length,2);
  assert.equal(watchEvents.filter(e=>e.kind==='screener-prepare'||e.kind==='received'||e.kind==='delivered').length,0,'동의 변경은 수집을 시작하지 않음');
  const watchText=await ev('document.getElementById("seWatchStatus").textContent');
  assert.match(watchText,/0\/13/);assert.match(watchText,/확정 거래일 2026-09-04/);
  await screenshot('se-explorer-watch');

  // 11) 키보드: 대화상자 하나, Esc는 뒤 차트로 돌아가고 초점이 살아 있다.
  await ev('document.querySelector("[data-se-node=\\"sector-xlk\\"]").focus()');
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE007'},{type:'keyUp',value:'\uE007'}]}]});
  await cmd('/actions','DELETE');
  await until(()=>ev('document.getElementById("scTitle").textContent.includes("기술")'),'키보드 XLK 선택',30000);
  assert.equal(await ev('document.querySelectorAll("dialog[open]").length'),1,'대화상자 최대 1개');
  assert.equal(await ev('document.querySelector("dialog[open]").id'),'screenerDialog');
  assert.equal(await ev('document.getElementById("sectorPanel").open'),false);
  await pressEscape();
  await until(()=>ev('!document.getElementById("screenerDialog").open'),'Esc 닫기');
  assert.equal(await ev('document.activeElement.id'),'openScreener','스크리너로 돌아가기로 연 창은 Esc로 그 버튼에 복귀');
  assert.equal(await ev('document.querySelectorAll("dialog[open]").length'),0,'Esc는 다른 창을 열지 않음');
  await ev('document.getElementById("openSector").focus()');
  await cmd('/actions','POST',{actions:[{type:'key',id:'keyboard',actions:[{type:'keyDown',value:'\uE007'},{type:'keyUp',value:'\uE007'}]}]});
  await cmd('/actions','DELETE');
  await until(()=>ev('document.getElementById("screenerDialog").open && !document.getElementById("seCatalog").hidden'),'키보드 재진입',30000);

  // API 계약은 화면과 별도로 같은 production 응답을 확인한다.
  const catalog=await request(URL,'/api/sector-explorer/v2/catalog');
  assert.equal(catalog.schema,'sector-explorer-v2');assert.equal(catalog.mode,'catalog');
  assert.equal(catalog.benchmarkSymbol,'IWM');assert.equal(catalog.nodes.length,16,'광역 11 + 업종 5');
  const catalogNode=id=>catalog.nodes.find(n=>n.id===id);
  assert.equal(catalogNode('sector-xlk').memberCount,2);
  assert.equal(catalogNode('sector-xli').memberCount,2,'ITA를 넣어도 XLI 종목 수는 2');
  assert.equal(catalogNode('industry-us-aerospace-defense').memberCount,0);
  assert.equal(catalogNode('industry-us-aerospace-defense').etfSymbol,'ITA');
  const overview=await request(URL,'/api/sector-explorer/v2/overview');
  assert.equal(overview.schema,'sector-explorer-v2');assert.equal(overview.mode,'overview');
  assert.equal(overview.asOf,'2026-09-04');assert.equal(overview.sectors.length,11);
  assert.equal(overview.industryEtfs.length,1);assert.equal(overview.industryEtfs[0].id,'industry-us-aerospace-defense');
  assert.equal(overview.industryEtfs[0].memberCount,0);
  assert.equal(overview.sectors.find(r=>r.id==='sector-xlk').memberCount,2);
  const node=id=>request(URL,'/api/sector-explorer/v2/node?id='+encodeURIComponent(id));
  const itaNode=await node('industry-us-aerospace-defense');
  assert.equal(itaNode.schema,'sector-explorer-v2');assert.equal(itaNode.mode,'node');
  assert.equal(itaNode.node.id,'industry-us-aerospace-defense');assert.equal(itaNode.etf.symbol,'ITA');
  assert.deepEqual(itaNode.assets,[]);assert.deepEqual(itaNode.rows,[]);
  assert.equal(itaNode.page.total,0);assert.equal(itaNode.members.registered,0);
  assert.equal(itaNode.members.breadth,null);
  const xlkNode=await node('sector-xlk');
  assert.equal(xlkNode.page.total,2);assert.equal(xlkNode.assets.length,2);
  assert.deepEqual(xlkNode.assets.map(a=>a.symbol).sort(),['AEHR','CLMB']);
  assert.deepEqual(xlkNode.rows.map(r=>r.symbol).sort(),['AEHR','CLMB']);
  const xliNode=await node('sector-xli');
  assert.equal(xliNode.page.total,2);assert.deepEqual(xliNode.assets.map(a=>a.symbol),['HLIO','TNC']);
  assert.equal(xliNode.children.find(c=>c.id==='industry-us-aerospace-defense').memberCount,0);
  const apiEvents=(await trace()).events.slice(v2Start).filter(e=>e.kind==='explorer-api');
  assert(apiEvents.every(e=>e.method==='GET'),'v2 읽기는 GET만');
  assert(apiEvents.some(e=>e.path.endsWith('/catalog'))&&apiEvents.some(e=>e.path.endsWith('/overview'))&&apiEvents.some(e=>e.path.endsWith('/node')));

  // 일반 검색에서 연 CLMB 복기에서도 ITA를 둘러본 뒤 원래 7종목 결과를 다시 검색하지 않는다.
  await request(URL,'/api/test/explorer','POST',{scenario:'clmb'});
  await ev('(()=>{const n=document.getElementById("scScope");n.value="us";n.dispatchEvent(new Event("change"));})()');
  await clickElement('#scSearch');
  await until(()=>ev('Boolean(document.querySelector("#scRows tr[data-symbol=CLMB] [data-sc-action=chart]"))'),'일반 검색의 CLMB 확정봉');
  await clickElement('[data-sc-view="all"]');
  const beforeClmb=(await trace()).events.length;
  await clickElement('#scRows tr[data-symbol="CLMB"] [data-sc-action="chart"]');
  await until(()=>ev('S.screenerReview?.symbol==="CLMB" && S.selectedAsOf==="2026-09-04"'),'일반 CLMB 복기');
  const clmbId=await ev('S.screenerReview.decisionIdentity');
  await clickElement('#openSector');await search('ITA');
  await clickElement('[data-se-node="industry-us-aerospace-defense"]');
  await until(()=>ev('document.getElementById("scEmpty").textContent.includes("등록한 개별 종목은 아직 없습니다")'),'일반 CLMB 복기에서 ITA 탐색');
  await pressEscape();await until(()=>ev('!document.getElementById("screenerDialog").open && document.activeElement.id==="openSector"'),'CLMB 복기 복귀');
  assert.deepEqual(await ev('S.screenerReview.decisionIdentity'),clmbId);
  const beforeClmbBack=(await trace()).events.length;
  await clickElement('#openScreener');
  await until(()=>ev('document.getElementById("scScope").value==="us" && document.querySelectorAll("#scRows tr").length===7 && document.activeElement.closest("tr")?.dataset.symbol==="CLMB"'),'원래 일반 결과와 CLMB 행 초점 복원');
  assert.equal((await trace()).events.slice(beforeClmbBack).filter(e=>['screener-frames','explorer-node'].includes(e.kind)).length,0,'일반 복기에 돌아갈 때 재검색 0');
  assert.equal((await trace()).events.slice(beforeClmb).filter(e=>['screener-prepare','received','delivered'].includes(e.kind)).length,0,'일반 복기·섹터 탐색에 수집 없음');
  assert.equal(await ev('localStorage.getItem("cf_watchlists_v1")'),watchSaved,'탐색으로 관심목록을 바꾸지 않음');
  await config({reset:true});
  await checkErrors();
  evidence.push({scenario:'v2 섹터·업종 탐색: 구서버 404·빈 목록/검색/확장/경로·ITA 0·단일 준비·ETF/AEHR 복기 왕복·지연/오류·동의 POST·키보드',
    basis:seeded.basis,ordinaryRows:usRows.length,itaRows:0,xlkRows:xlkRows.length,
    itaChart:{basis:itaChart.basis,last:itaChart.last},aehrChart:{basis:aehrChart.basis,last:aehrChart.last},
    watchPosts:watchEvents.filter(e=>e.kind==='watch-settings').map(e=>e.enabled),
    lateResponse:'XLK released after ITA'});
  console.log('PASS v2 섹터·업종: 구서버 404·빈 11행/ITA 0·단일 준비 1회·탐색/복기 왕복·지연 격리·동의 POST 횟수·키보드');
}

// task-23: 선택형 합성 실측. 일반 회귀 경로에서는 설치하거나 실행하지 않는다.
// WebDriver 왕복/100ms until은 결과 회수에만 쓰고 지연은 브라우저 시계로 확정한다.
function installSectorPerfProbe() {
  const state={active:null,serial:0};
  const shown=el=>{if(!el||!el.getClientRects().length)return false;const s=getComputedStyle(el),r=el.getBoundingClientRect();return s.display!=='none'&&s.visibility==='visible'&&Number(s.opacity)>0&&r.width>0&&r.height>0;};
  const inViewport=el=>{if(!shown(el))return false;const r=el.getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight&&r.left>=0&&r.right<=innerWidth;};
  const text=id=>document.getElementById(id)?.textContent||'';
  const list=()=>{const host=document.getElementById('seCatalog'),nodes=[...document.querySelectorAll('#seNodes [data-se-node]')];return document.getElementById('screenerDialog')?.open&&shown(host)&&nodes.length===11&&nodes.every(inViewport)&&document.querySelectorAll('#scRows tr').length===0;};
  const table=sample=>{
    const p=sample.body,wrap=document.getElementById('scTableWrap'),rows=[...document.querySelectorAll('#scRows tr')];
    if(!sample.request||!p||p.node?.id!=='sector-xlk'||p.etf?.dataStatus!=='ready'||p.benchmark?.dataStatus!=='ready'||p.engineStatus!=='ready'||p.rows?.length!==2||p.rows.some(r=>r.status!=='ready'||r.expectedDate!=='2026-09-04'))return false;
    return document.getElementById('screenerDialog')?.open&&document.getElementById('seCatalog').hidden&&shown(wrap)&&wrap.getAttribute('aria-busy')==='false'&&text('scTitle').includes('기술 XLK')&&text('seEtfStatus').includes('확정 자료 있음')&&text('scStatus').includes('판정 2')&&rows.length===2&&rows.map(r=>r.dataset.symbol).sort().join(',')==='AEHR,CLMB'&&rows.every(r=>inViewport(r)&&['match','miss'].includes(r.dataset.status)&&r.cells.length===6&&r.cells[1].textContent!=='—'&&r.cells[3].textContent.includes('2026-09-04')&&r.querySelector('[data-sc-action="chart"]'));
  };
  const overview=sample=>sample.request&&sample.body?.mode==='overview'&&sample.body?.engineStatus==='ready'&&sample.body?.sectors?.length===11&&sample.body.sectors.every(r=>r.dataStatus==='ready'&&r.metricStatus==='ready')&&window.SectorExplorer.overview?.snapshotRevision===sample.body.snapshotRevision&&list()&&[...document.querySelectorAll('#seNodes .seObservation')].length===11&&[...document.querySelectorAll('#seNodes .seObservation')].every(r=>shown(r)&&!/(미확인|없음|보류)/.test(r.textContent))&&text('seBasis').includes('2026-09-04');
  function check() {
    const s=state.active;if(!s||s.done||s.started==null||s.framePending)return;
    const ready=()=>s.kind==='list'?list():s.kind==='node'?table(s):overview(s);
    if(!ready())return;
    s.domReady=performance.now();s.framePending=true;
    // 첫 콜백 이전 DOM은 아직 그려지지 않았을 수 있다. 두 콜백 사이 한 프레임을 지난다.
    requestAnimationFrame(()=>{s.firstFrame=performance.now();requestAnimationFrame(()=>{
      s.framePending=false;if(state.active!==s)return;
      if(!ready()){check();return;}
      s.finished=performance.now();s.elapsed=s.finished-s.started;s.done=true;
      s.rowCodes=[...document.querySelectorAll('#scRows tr')].map(r=>r.dataset.symbol).sort();
      s.rowStatuses=[...document.querySelectorAll('#scRows tr')].map(r=>r.dataset.status);
      s.viewport={width:innerWidth,height:innerHeight};
      s.visibleBoxes=[...document.querySelectorAll(s.kind==='node'?'#scRows tr':'#seNodes [data-se-node]')].map(r=>{const b=r.getBoundingClientRect();return {top:b.top,bottom:b.bottom,left:b.left,right:b.right};});
      s.frameGap=s.finished-s.firstFrame;
    });});
  }
  new MutationObserver(check).observe(document.documentElement,{subtree:true,childList:true,characterData:true,attributes:true});
  document.addEventListener('click',event=>{const s=state.active;if(s&&!s.done&&s.started==null&&event.target.closest(s.selector)){s.started=performance.now();s.trusted=event.isTrusted;s.beforeRows=[...document.querySelectorAll('#scRows tr')].map(r=>r.dataset.symbol);queueMicrotask(check);}},true);
  const original=window.fetch;
  window.fetch=async function(input,options){
    const url=new URL(typeof input==='string'?input:input.url,location.href),s=state.active;
    const match=s&&s.started!=null&&!s.done&&((s.kind==='node'&&url.pathname==='/api/sector-explorer/v2/node'&&url.searchParams.get('id')==='sector-xlk')||(s.kind==='overview'&&url.pathname==='/api/sector-explorer/v2/overview'));
    if(match){s.requestCount=(s.requestCount||0)+1;s.request={method:options?.method||'GET',path:url.pathname,at:performance.now()};}
    const response=await original.apply(this,arguments);
    if(match){const read=response.json.bind(response);response.json=async()=>{const body=await read();s.responseAt=performance.now();s.responseStatus=response.status;s.body=body;queueMicrotask(check);return body;};}
    return response;
  };
  window.__sectorPerf={arm(kind,selector,label){if(state.active&&!state.active.done)throw Error('성능 표본 중복');state.active={id:++state.serial,kind,selector,label,started:null,done:false};return true;},result(){const s=state.active;if(!s?.done)return null;const {body,...out}=s;return {...out,response:body?{mode:body.mode,node:body.node?.id,engineStatus:body.engineStatus,asOf:body.asOf,snapshotRevision:body.snapshotRevision,rows:body.rows?.map(r=>({symbol:r.symbol,status:r.status,expectedDate:r.expectedDate})),sectors:body.sectors?.map(r=>({symbol:r.symbol,dataStatus:r.dataStatus,metricStatus:r.metricStatus}))}:null};}};
  return true;
}
async function sectorPerfScenario() {
  const freshCount=Number(process.env.SECTOR_PERF_INITIAL_SAMPLES||5),repeatCount=Number(process.env.SECTOR_PERF_REPEAT_SAMPLES||10);
  assert(Number.isInteger(freshCount)&&freshCount>=3&&freshCount<=10,'초기 표본은 3~10개');
  assert(Number.isInteger(repeatCount)&&repeatCount>=5&&repeatCount<=20,'반복 표본은 5~20개');
  const source=await request(URL,'/api/test/perf-source');
  const samples={initialList:[],initialNode:[],repeatList:[],repeatNode:[],overview:[]},preparation=[];
  const count=events=>events.filter(e=>e.kind==='explorer-node'&&e.id==='sector-xlk').length;
  async function measure(kind,selector,label) {
    const before=await trace();
    assert.equal(await ev(`__sectorPerf.arm(${JSON.stringify(kind)},${JSON.stringify(selector)},${JSON.stringify(label)})`),true);
    await clickElement(selector);
    const result=await until(()=>ev('__sectorPerf.result()'),label,45000);
    assert.equal(result.trusted,true,'실제 WebDriver 클릭 이벤트');
    assert(result.elapsed>0&&result.frameGap>0,'화면 프레임이 지나야 완료');
    if(kind!=='list'){
      assert.equal(result.requestCount,1,'표본당 새 GET 정확히 1회');assert.equal(result.request.method,'GET');assert.equal(result.responseStatus,200);assert.equal(result.response.engineStatus,'ready');
    }
    if(kind==='node'){
      assert.deepEqual(result.beforeRows,[],'빈 목록에서 새로 여는 경로');
      assert.deepEqual(result.rowCodes,['AEHR','CLMB']);assert(result.rowStatuses.every(s=>s!=='pending'));
      assert.equal(count((await trace()).events)-count(before.events),1,'서버가 새 노드 GET 실제 수신');
    }
    return result;
  }
  for(let i=0;i<freshCount;i++) {
    const preparedAt=Date.now();
    if(await ev('Boolean(window.__CF)').catch(()=>false))await ev('S.autoRef=false;window.SectorExplorer?.pause();window.SectorPanel?.pause();void 0');
    await config({reset:true,sectorExplorerV2:true});
    const fixture=await request(URL,'/api/test/explorer','POST',{scenario:'perf'});
    assert.equal(fixture.engineInstalled,true);assert.equal(fixture.v2Module,true);
    await cmd('/url','POST',{url:URL+'/chart-first.html'});
    await cmd('/window/rect','POST',{width:1280,height:1440});
    await until(()=>ev('Boolean(window.__CF&&window.WorkspaceUI&&serverMode&&!S.refreshing&&SectorExplorer.available&&document.fonts.status==="loaded")'),'성능 시험 화면 준비',60000);
    await ev('S.autoRef=false;Watchlist.reset();void 0');
    assert.equal(await ev('window.innerWidth'),1280);
    await ev('('+installSectorPerfProbe.toString()+')()');
    preparation.push({index:i,wallMs:Date.now()-preparedAt,overviewAlreadyLoaded:await ev('Boolean(SectorExplorer.overview)')});
    samples.initialList.push(await measure('list','#openSector','첫 목록 '+i));
    samples.initialNode.push(await measure('node','[data-se-node="sector-xlk"]','첫 XLK '+i));
    if(i===freshCount-1) {
      await screenshot('sector-perf-xlk');
      for(let j=0;j<repeatCount;j++) {
        await clickElement('#seBack');
        await until(()=>ev('!document.getElementById("seCatalog").hidden&&document.querySelectorAll("#scRows tr").length===0'),'반복 전 빈 목록');
        await clickElement('#scClose');
        await until(()=>ev('!document.getElementById("screenerDialog").open'),'반복 전 닫기');
        samples.repeatList.push(await measure('list','#openSector','반복 목록 '+j));
        samples.repeatNode.push(await measure('node','[data-se-node="sector-xlk"]','반복 XLK '+j));
      }
      await clickElement('#seBack');
      await until(()=>ev('!document.getElementById("seCatalog").hidden'),'개요 전 목록');
      await until(()=>ev('Boolean(SectorExplorer.overview?.checkedAt)'),'시작 개요 완료',45000);
      for(let j=0;j<3;j++)samples.overview.push(await measure('overview','#seRefresh','저장 개요 '+j));
      await screenshot('sector-perf-overview');
    }
    await checkErrors();
  }
  const stats=rows=>{const a=rows.map(s=>s.elapsed).sort((a,b)=>a-b),quantile=p=>{const n=(a.length-1)*p,l=Math.floor(n);return a[l]+(a[Math.ceil(n)]-a[l])*(n-l);};return {n:a.length,min:a[0],median:quantile(.5),p95:quantile(.95),max:a.at(-1),mean:a.reduce((s,n)=>s+n,0)/a.length,unit:'ms'};};
  const all=samples.initialNode.concat(samples.repeatNode),revision=new Set(all.map(s=>s.response.snapshotRevision));
  assert.equal(revision.size,1,'초기와 반복 모두 같은 합성 입력/개정');
  const events=(await trace()).events;
  assert(!events.some(e=>e.kind==='screener-prepare'||e.kind==='watch-settings'),'준비·자동 갱신 동의 변경 없음');
  const report={task:'task-23',source,method:'trusted-click performance.now → 새 GET JSON ready → AEHR/CLMB 실제 표 및 aria-busy=false → 이중 requestAnimationFrame; WebDriver/100ms 회수 시간 제외',preparationExcluded:preparation,summary:Object.fromEntries(Object.entries(samples).map(([key,rows])=>[key,stats(rows)])),samples};
  fs.writeFileSync(path.join(LOGS,'sector-perf.json'),JSON.stringify(report,null,2));
  evidence.push({scenario:'task-23 섹터 성능 실측',source:source.sha256,summary:report.summary,report:'sector-perf.json'});
  console.log('PASS task-23 섹터 성능 '+JSON.stringify(report.summary));
}

async function main() {
  for(const exe of [PY,DRIVER,FIREFOX]) {const r=spawnSync(exe,['--version'],{timeout:10000});assert(!r.error&&r.status===0,`required executable unavailable: ${exe}`);}
  assert(!await portOpen(PORT),'fixture port already owned by another process');assert(!await portOpen(WDPORT),'WebDriver port already owned by another process');
  let failed;
  try {
    server=launch(PY,[path.join(__dirname,'mock-server.py'),'--port',String(PORT)],'server');
    await until(async()=>{if(server.launchError)throw server.launchError;return request(URL,'/api/health').catch(()=>false);},'fixture server',process.env.SECTOR_PERF_ONLY==='1'?120000:15000);
    driver=launch(DRIVER,['--port',String(WDPORT),'--allow-system-access'],'geckodriver');
    await until(async()=>{if(driver.launchError)throw driver.launchError;return wd('/status').catch(()=>false);},'geckodriver');
    const value=(await request(`http://127.0.0.1:${WDPORT}`,'/session','POST',{capabilities:{alwaysMatch:{browserName:'firefox','moz:firefoxOptions':{args:['-headless']}}}},process.env.SECTOR_PERF_ONLY==='1'?120000:35000)).value;
    session=value.sessionId;assert(session);evidence.push({scenario:'session',browser:value.capabilities.browserName,version:value.capabilities.browserVersion,driverPid:driver.pid,browserPid:value.capabilities['moz:processID'],serverPid:server.pid});
    await cmd('/timeouts','POST',{script:20000,pageLoad:30000,implicit:0});
      if(process.env.SECTOR_PERF_ONLY==='1')await sectorPerfScenario();
      else if(process.env.QUOTE_SOURCE_ONLY==='1')await quoteSourceScenario();
      else if(process.env.SCREENER_ONLY==='1')await screenerScenario();
      else if(process.env.SECTOR_ONLY==='1')await sectorScenario();
      else if(process.env.EXPLORER_ONLY==='1')await explorerScenario();
      else if(process.env.INSPECTOR_DOCK_ONLY==='1')await inspectorDockScenario();
      else if(process.env.PRICE_OBSERVATION_ONLY==='1')await priceObservationScenario();
      else if(process.env.STABLE_LAYOUT_ONLY==='1')await stableLayoutScenario();
      else if(process.env.LOADING_ONLY==='1')await loadingBannerScenario();
      else if(process.env.INTRADAY_LOADING_ONLY==='1')await intradayLoadingScenario();
       else if(process.env.RESEARCH_ONLY==='1'){await detailStatusScenario();await researchPanelScenario();await researchCacheScenario();}
       else if(process.env.SELL_REASON_ONLY==='1')await sellReasonScenario();
       else if(process.env.LOW_PRICE_ONLY==='1')await lowPriceScenario();
       else if(process.env.DARK_ONLY==='1')await darkStyleScenario();
       else if(process.env.ASYNC_PATTERN_ONLY==='1')await asyncPatternScenario();
       else if(process.env.APPLE_ONLY==='1')await appleStyleScenario();
       else if(process.env.TOPBAR_ONLY==='1')await topbarStability();
      else if(process.env.TECHNICAL_ONLY==='1')await technicalScenario();
      else if(process.env.INDICATOR_ONLY==='1')await indicatorScenario();
      else if(process.env.TRIANGLE_ONLY==='1')await triangleScenario();
      else if(process.env.MONITOR_ONLY==='1')await monitorScenario();
      else if(process.env.FLAG_ONLY==='1')await flagScenario();
      else if(process.env.REFINEMENT_ONLY==='1')await refinementScenario();
       else if(process.env.WATCH_ADD_ONLY==='1')await watchlistQuickAddScenario();
       else if(process.env.FAMILY_ONLY==='1')await strategyFamilyScenario();
       else if(process.env.UI_ONLY==='1')await uiScenario();
      else if(process.env.PATTERN_ONLY==='1')await patternScenario();
      else {await quoteSourceScenario(); await inspectorDockScenario(); await stableLayoutScenario(); await loadingBannerScenario(); await topbarStability(); await config({reset:true}); await navigate(); await scenarios(); await patternScenario(); await flagScenario(); await monitorScenario(); await triangleScenario(); await indicatorScenario(); await technicalScenario(); await uiScenario(); await strategyFamilyScenario(); await watchlistQuickAddScenario(); await refinementScenario(); await appleStyleScenario(); await asyncPatternScenario(); await darkStyleScenario(); await lowPriceScenario(); await sellReasonScenario(); await detailStatusScenario(); await researchPanelScenario(); await researchCacheScenario(); await intradayLoadingScenario(); await priceObservationScenario(); await screenerScenario(); await sectorScenario(); await explorerScenario();}
      if(process.env.CACHED_TRIANGLE_REPLAY)await cachedTriangleReplay();
  } catch(error) {
    cleanupDeadline=Date.now()+45000;
    failed=error;console.error(scrub(error.stack));
    if(session)console.error('Layout diagnostics: '+scrub(JSON.stringify(await ev('window.__pageOverflow||null').catch(()=>null))));
    if(session)await screenshot('firefox-failure').catch(e=>console.error('failure capture: '+scrub(e.message)));
  } finally {
    cleanupDeadline=Date.now()+45000;
    if(session)try{await cmd('','DELETE');}catch(e){failed ||= e;}
    for(const p of owned.slice().reverse())try{await stopChild(p);}catch(e){console.error('cleanup: '+scrub(e.stack));failed ||= e;}
    if(await portOpen(PORT)||await portOpen(WDPORT))failed ||= new Error('owned test port remains open');
    evidence.push({scenario:'cleanup',portsClosed:!await portOpen(PORT)&&!await portOpen(WDPORT),children:owned.map(p=>({pid:p.pid,exitCode:p.exitCode,signal:p.signalCode}))});
    fs.writeFileSync(path.join(LOGS,'evidence.json'),JSON.stringify(evidence,null,2));
  }
  if(failed)throw failed;
  console.log('PASS Firefox single-session suite; owned children exited and ports closed');
}
main().catch(error=>{console.error(scrub(error.stack));process.exitCode=1;});
