'use strict';
const assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const E=require('../results/dashboard/entry-model.js');
const timing={judgmentReady:true,judgmentMode:'closed-confirmed',message:'확정봉'};
function sample(entries=['A']){
 const candles=Array.from({length:65},(_,i)=>({time:i+1,close:101}));
 const state=candles.map((_,i)=>({sigA:'none',sigB:'none',sigC:'none',sigF:'none',rsi14:i<60?29:35,don_hi:100,don_lo:90,atr14:10,vol_ratio:1.2}));
 for(const k of entries)state[60]['sig'+k]='entry';
 const lines={sma20:candles.map((b,i)=>({time:b.time,value:i<60?99:101})),sma60:candles.map(b=>({time:b.time,value:100}))};
 return {candles,state,lines,marks:{},confirmed:true};
}
const run=(frame,index,selected=['A'],extra={})=>E.evaluate({frame,index,selected,timing,...extra});
for(const k of ['A','B']){
 const f=sample([k]),original=JSON.stringify(f);
 for(let age=0;age<=3;age++){
  const s=run(f,60+age,[k]);assert.equal(s.code,'candidate');assert.equal(s.matched,age===0);assert.equal(s.continuation,age>0);
  assert.equal(s.anchorTime,61);assert.equal(s.signalAge,age);assert.equal(s.chaseLimit,106);
  assert.equal(s.rows.find(r=>r.id===k).phase,age?'tracking':'new');
 }
 assert.equal(run(f,64,[k]).code,'wait');
 assert.equal(run(f,62,[k],{timing:{judgmentReady:false,message:'조회 실패'}}).code,'blocked');
 assert.equal(run(f,62,[k],{timing:{judgmentReady:false,message:'자료 지연'}}).code,'blocked');
 assert.equal(run(f,62,[k],{timing:{judgmentReady:true,judgmentMode:'live-snapshot'}}).label,'봉 확정 대기');
 const future=structuredClone(f),past=run(f,62,[k],{historical:true});future.candles[64].close=9999;future.state[64]['sig'+k]='exit';
 assert.deepEqual(run(future,62,[k],{historical:true}),past,'future changed past continuation');
 const chase=structuredClone(f);chase.candles[62].close=106.01;assert.equal(run(chase,62,[k]).code,'chase');
 const boundary=structuredClone(f);boundary.candles[63].close=106;assert.equal(run(boundary,63,[k]).code,'candidate');
 const exited=structuredClone(f);exited.state[61]['sig'+k]='exit';assert.equal(run(exited,62,[k]).code,'wait');assert.equal(run(exited,61,[k]).code,'avoid');
 const low=structuredClone(f);low.candles[61].close=89;const lowExit=run(low,61,[k]);assert.equal(lowExit.code,'avoid');assert.equal(run(low,62,[k]).code,'wait','invalidated review resumed after rebound');
 assert.equal(low.state[61]['sig'+k],'none','review stop must not invent an original source exit');
 assert.deepEqual(lowExit.exitEvidence,[{strategy:k,id:'prior-10-low',label:'종가가 현재 봉을 제외한 직전 10봉 저점 아래로 내려가 신호 후 검토 중단',operator:'<',observed:89,reference:90,previousObserved:null,previousReference:null,status:'met',met:true,basis:62,previousBasis:null,source:'review-low'}]);
 assert.match(lowExit.reason,new RegExp(k+' 신호 후 검토'));assert.equal(run(low,62,[k]).exitEvidence.length,0);
 const pastLow=run(low,61,[k],{historical:true,timing:{judgmentReady:false}});assert.equal(pastLow.code,'historical');assert.equal(pastLow.setupDecision.code,'avoid');assert.deepEqual(pastLow.exitEvidence,lowExit.exitEvidence);
 const futureLow=structuredClone(low);futureLow.candles[64].close=1;futureLow.state[64].don_lo=2;
 assert.deepEqual(run(futureLow,61,[k],{historical:true,timing:{judgmentReady:false}}),pastLow);
 const lost=structuredClone(f);if(k==='A')lost.lines.sma20[61].value=99;else lost.state[61].rsi14=30;
 assert.equal(run(lost,62,[k]).code,'wait','maintenance break resumed old review');
 const missing=structuredClone(f);missing.lines.sma60.splice(62,1);assert.equal(run(missing,62,[k]).code,'blocked');
 const atr=structuredClone(f);atr.state[60].atr14=null;assert.equal(run(atr,62,[k]).code,'blocked');
 assert.equal(JSON.stringify(f),original,'review mutated raw producer signals');
}
const ab=sample(['A','B']);assert.equal(run(ab,63,['A','B']).code,'candidate');
const separate=sample(['A']);separate.state[61].sigB='entry';
assert.equal(run(separate,62,['A','B']).code,'wait','AND joined crossings on different bars');
assert.equal(run(separate,62,['A','B'],{mode:'any'}).code,'candidate');
const mixed=sample(['A','F']);mixed.state[62].sigF='entry';
assert.equal(run(mixed,62,['A','F']).code,'candidate');assert.equal(run(mixed,61,['A','F']).code,'wait');
const noEvent=sample(['F']);assert.equal(run(noEvent,62,['A','F'],{mode:'any'}).code,'wait','OR extended F-only event as A');
const newCross=sample([]);for(let i=45;i<65;i++)newCross.state[i].sigC='entry';newCross.state[63].sigA='entry';
const freshCross=run(newCross,63,['A','C'],{mode:'any'});assert.equal(freshCross.code,'candidate');assert.equal(freshCross.anchorTime,64);assert.equal(freshCross.signalAge,0,'old OR breakout swallowed new A crossing');
assert.equal(run(newCross,64,['A','C'],{mode:'any'}).signalAge,1);
const continuous=sample(['C','F']);continuous.state[61].sigC='entry';continuous.state[61].sigF='entry';
assert.equal(run(continuous,61,['F']).rows.find(r=>r.id==='F').phase,'maintained');
assert.equal(run(continuous,62,['F']).code,'wait');assert(run(continuous,61,['C','F']).combinationNote);
const monthly=sample([]);monthly.lines={sma20:[],sma60:[]};
const unavailable=run(monthly,62,['B']);assert.equal(unavailable.code,'blocked');assert.match(unavailable.reason,/SMA 60/);
assert.equal(unavailable.rows.find(r=>r.id==='B').signal,'none');assert.equal(unavailable.rows.find(r=>r.id==='B').phase,'unavailable');

// Real panel handlers: one breakout choice, A/B preserved and no network/timer dependency.
class Element{constructor(){this.value='';this.checked=false;this.dataset={};this.children=[];}addEventListener(k,f){this[k]=f;}replaceChildren(){this.children=[];}appendChild(x){this.children.push(x);}}
const elements=new Map(),get=id=>{if(!elements.has(id))elements.set(id,new Element());return elements.get(id);};
const a=new Element(),b=new Element(),breakout=get('entryBreakoutEnabled');a.value='A';a.checked=true;b.value='B';breakout.value='F';breakout.checked=true;
const checkboxes=[a,b,breakout];let init;
const ctx={EntryModel:E,ChartTiming:{},S:{},Date,document:{getElementById:get,createElement:()=>new Element(),querySelectorAll:q=>q.includes(':checked')?checkboxes.filter(x=>x.checked):checkboxes,addEventListener:(_,fn)=>{init=fn;}},currentObs:()=>null,fmtT:String,fmtP:String,fmtClock:String};ctx.window=ctx;
vm.createContext(ctx);vm.runInContext(fs.readFileSync(require.resolve('../results/dashboard/entry-panel.js'),'utf8'),ctx);
ctx.entryEvaluation=()=>null;init();get('entryBreakoutKind').onchange({target:{value:'C'}});
assert.equal(JSON.stringify(ctx.S.entryStrategies),'["A","C"]');breakout.checked=false;breakout.change();assert.equal(JSON.stringify(ctx.S.entryStrategies),'["A"]');
const out=run(sample(['A']),62);ctx.entryEvaluation=()=>({...out,fetchedAt:null,observationBasis:out.basis});ctx.renderEntryPanel({});
assert.match(get('entryCompare').children[0].children[1].textContent,/추적 2\/3봉/);assert.match(get('entrySetup').textContent,/최초 신호/);
ctx.entryEvaluation=()=>({...out,basis:'2026-09-04',observationBasis:'2026-09-11'});ctx.renderEntryPanel({});
assert.match(get('entrySetup').textContent,/2026-09-04.*차트 봉 2026-09-11/);
for(const kind of ['F','C']){
 get('entryBreakoutKind').value=kind;ctx.renderEntryPanel({});
 const table=get('entryCompare').children;assert.equal(table.length,3);assert.match(table[2].children[0].textContent,/^돌파 · /);
 assert.equal(table[2].children[0].textContent.includes(kind==='F'?'고점 돌파':'추세·거래량'),false,'independent C/F row survived grouping');
}
ctx.entryEvaluation=()=>({...out,code:'chase',reason:'긴 추격 설명',modeMessage:'잠정 · 공급처 지연 미확인',fetchedAt:'2026-10-06',observationBasis:out.basis});ctx.renderEntryPanel({});
assert(!get('entryReason').textContent.includes('공급처'));assert.match(get('entryDataDetails').textContent,/마지막 조회/);

// 토스 체결이 들어오는 장외에도 Yahoo 정규장 확정일로만 판단한다.
ctx.ChartTiming=require('../results/dashboard/chart-timing.js');
const overnight=Date.parse('2026-12-03T11:03:54+09:00');
const usFrame=sample(['A']);
const isoDay=(i)=>new Date(Date.UTC(2026,9,1+i)).toISOString().slice(0,10);
usFrame.candles.forEach((bar,i)=>{bar.time=isoDay(i);});
for(const line of Object.values(usFrame.lines))line.forEach((point,i)=>{point.time=isoDay(i);});
assert.equal(usFrame.candles[62].time,'2026-12-02');
usFrame.source='yfinance';usFrame.fetchedAt='2026-12-03T06:31:00+09:00';
usFrame.marketSession={state:'closed',scope:'regular',sessionDate:'2026-12-02'};
usFrame.lastConfirmedTime='2026-12-02';
usFrame.nextConfirmationAt='2026-12-03T06:30:00+09:00';
const liveQuote={symbol:'AAPL',kind:'trade',connection:'subscribed',enabled:true,timestamp:new Date(overnight-1000).toISOString(),price:9999};
const assess=(frame,extra={})=>ctx.evaluateEntryFrame({frame,index:62,symbol:'AAPL',tf:'D',selected:['A'],quote:liveQuote,now:overnight,...extra});
const confirmed=assess(usFrame);
assert.equal(confirmed.judgmentMode,'closed-confirmed');assert.equal(confirmed.basis,'2026-12-02');
const sync=ctx.ChartTiming.assess({symbol:'AAPL',tf:'D',quote:liveQuote,now:overnight,basis:confirmed.basis,
  source:usFrame.source,marketSession:usFrame.marketSession,fetchedAt:usFrame.fetchedAt,confirmed:true});
assert.equal(sync.syncReason,'bar-sync-unverified');assert.equal(sync.realtimeReady,false);
assert.equal(confirmed.code,assess(usFrame,{quote:null}).code,'장외 체결가는 확정봉 판단을 바꾸지 않음');
ctx.entryEvaluation=()=>confirmed;ctx.renderEntryPanel({f:usFrame});
assert.equal(get('entryDataStatus').textContent,'정규장 확정봉 기준');
assert.match(get('entryDataDetails').textContent,/봉 공급처 Yahoo Finance.*정규장 마감.*최근 확인된 확정봉 2026-12-02.*시간외 체결가와 봉 판단은 별도/);
const unconfirmed={...usFrame,fetchedAt:'2026-12-03T06:29:59+09:00',lastConfirmedTime:null};
const noConfirmed=assess(unconfirmed);
assert.equal(noConfirmed.code,'blocked');assert.match(noConfirmed.reason,/확정봉과 마감 후 재조회 미확인/);
ctx.entryEvaluation=()=>noConfirmed;ctx.renderEntryPanel({f:unconfirmed});
assert.equal(get('entryDataStatus').textContent,'자료 확인 필요');
assert.match(get('entryDataDetails').textContent,/확정 가능 .* 이후 원천 재조회 필요/);
assert(!get('entryDataDetails').textContent.includes('최근 확인된 확정봉'));

// Past presentation uses the selected bar's computed decision, without turning it into a live signal.
const historicalCases=[['candidate',sample(['A']),62],['chase',sample(['A']),62],['avoid',sample(['A']),62],['wait',sample(['A']),64],['blocked',sample(['A']),62]];
historicalCases[1][1].candles[62].close=106.01;
historicalCases[2][1].state[62].sigA='exit';
historicalCases[4][1].lines.sma60.splice(62,1);
for(const [decision,frame,index] of historicalCases){
 const past=run(frame,index,['A'],{historical:true,timing:{judgmentReady:false,message:'현재 조회 실패'}});
 assert.equal(past.code,'historical');assert.equal(past.setupDecision.code,decision);
 ctx.entryEvaluation=()=>past;ctx.renderEntryPanel({});
 assert.equal(get('entryPanel').dataset.state,'historical');assert.equal(get('entryPanel').dataset.decision,decision);
 assert.equal(get('entryTitle').textContent,`당시 · ${past.setupDecision.label}`);
 assert.match(get('entryReason').textContent,/현재 진입 안내가 아니/);assert.equal(get('entryDataStatus').textContent,'과거 봉');
}
// Live freshness and confirmation gates still override a positive underlying setup.
for(const gate of [{judgmentReady:false,message:'조회 실패'},{judgmentReady:true,judgmentMode:'live-snapshot'},timing]){
 const live=run(sample(['A']),62,['A'],{timing:gate});assert.equal(live.setupDecision.code,'candidate');
 ctx.entryEvaluation=()=>live;ctx.renderEntryPanel({});
 assert.equal(get('entryPanel').dataset.state,live.code);assert.equal(get('entryPanel').dataset.decision,live.code);
 assert.equal(get('entryTitle').textContent,live.label);
}
// 최초 조회는 표현만 바꾼다. 실제 오류·자료 없음과 양의 조건이 있는 차단은 숨기지 않는다.
ctx.entryEvaluation=()=>null;ctx.S.refreshing=true;ctx.S.lastErr=null;ctx.renderEntryPanel(null);
assert.equal(get('entryPanel').dataset.state,'blocked');assert.equal(get('entryPanel').dataset.decision,'blocked');
assert.equal(get('entryTitle').textContent,'자료 확인 중 · 판단 보류');assert.equal(get('entryDataStatus').textContent,'자료 확인 중');
assert.match(get('entryReason').textContent,/확인 전에는 진입을 판단하지 않아요/);
for(const id of ['entrySetup','entryRisk','entryRiskHelp','entryDataDetails'])assert.equal(get(id).textContent,'');
ctx.S.refreshing=false;ctx.renderEntryPanel(null);assert.equal(get('entryTitle').textContent,'자료 없음 · 판단 보류');assert.equal(get('entryDataStatus').textContent,'자료 없음');
ctx.S.refreshing=true;ctx.S.lastErr={message:'조회 실패'};ctx.renderEntryPanel(null);
assert.equal(get('entryTitle').textContent,'자료 없음 · 판단 보류');assert.equal(get('entryPanel').dataset.decision,'blocked');
const gated=run(sample(['A']),62,['A'],{timing:{judgmentReady:false,message:'조회 실패 · 원천 자료를 확인하세요'}});
ctx.entryEvaluation=()=>gated;ctx.renderEntryPanel({});assert.equal(get('entryTitle').textContent,gated.label);assert.equal(get('entryReason').textContent,gated.reason);assert.equal(get('entryDataStatus').textContent,'자료 확인 필요');assert.equal(get('entryPanel').dataset.decision,'blocked');
ctx.S.refreshing=false;ctx.S.lastErr=null;
const longReason='차단 근거와 원천 자료의 시각을 모두 확인해야 합니다. '.repeat(100);
ctx.entryEvaluation=()=>({...gated,reason:longReason});ctx.renderEntryPanel({});assert.equal(get('entryReason').textContent,longReason);
for(const id of ['entryTitle','entryReason','entrySetup','entryRisk','entryDataStatus'])assert.equal(get(id).tabIndex,0,'고정 슬롯의 전체 내용을 키보드로 읽을 수 있어야 함');

const html=fs.readFileSync(require.resolve('../results/dashboard/chart-first.html'),'utf8');
// 실제 인접 문단과 기존 한 줄 규칙을 확인한다. 값 끝에 공백을 붙이는 것으로 고치지 않는다.
assert.match(html,/<p id="entryReason"><\/p>\s*<p id="entrySetup"><\/p>/);
assert.match(html,/#entryReason,#entrySetup\{display:inline/);
const css=fs.readFileSync(require.resolve('../results/dashboard/dark-workspace.css'),'utf8');
assert(html.indexOf('href="dark-workspace.css"')>html.indexOf('#entryReason,#entrySetup{display:inline'));
const rule=selector=>{
 const blocks=[...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(m=>m[1].split(',').some(s=>s.trim()===selector));
 assert(blocks.length,'상세 규칙 누락: '+selector);return blocks.map(m=>m[2]).join(';');
};
for(const code of ['chase','blocked']){
 const style=rule(`#entryPanel[data-decision="${code}"]`);
 assert.match(style,/background:\s*var\(--card\)/);assert.match(style,/border-color:\s*var\(--line\)/);assert.match(style,/border-left-color:\s*var\(--sub\)/);assert(!style.includes('--warning'));
 assert.match(rule(`#entryPanel[data-decision="${code}"] #entryTitle`),/color:\s*var\(--warning\)/,'주의 문구의 강조는 유지');
}
assert.match(rule('#entryPanel[data-decision="candidate"]'),/border-left-color:\s*var\(--success\)/);
assert.match(rule('#entryPanel[data-decision="avoid"]'),/border-left-color:\s*var\(--error\)/);
for(const id of ['entryTitle','entryReason','entrySetup','entryRisk','entryDataStatus']){
 const style=rule('#entryPanel #'+id);
 assert.match(style,/display:\s*block/);assert.match(style,/overflow:\s*auto/);assert.match(style,/overflow-wrap:\s*anywhere/);
 assert.match(style,/height:\s*[\d.]+em/);assert.match(style,/min-height:\s*[\d.]+em/);assert(!/ellipsis|overflow:\s*hidden/.test(style));
}
assert.match(rule('#entryPanel .entryMeta'),/display:\s*grid/);
console.log('진입 판단 상세: 원신호·과거 판단·차단 보존, 최초 자료 확인, 중립 카드·분리 슬롯 검사 통과');
