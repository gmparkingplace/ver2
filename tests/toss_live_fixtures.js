'use strict';
const fs=require('fs'),vm=require('vm'),assert=require('assert'),path=require('path');
(async()=>{
 const listeners={},elements={},streams=[],intervals=[];let refreshes=0,priceLines=0;
 const S={symbol:'AAPL',tf:'D',autoRef:true,selectedAsOf:null,sourceKind:'live',refreshing:false,nextAutoAt:0};
 let now=Date.now(),frame={marketSession:{state:'open'}},options=[];
 class Clock extends Date {static now(){return now}}
 const document={hidden:false,addEventListener:(type,fn)=>{listeners[type]=fn},getElementById:id=>elements[id]||(elements[id]={hidden:true,textContent:'',addEventListener(){}})};
 class EventSource {constructor(url){this.url=url;streams.push(this)}close(){this.closed=true}}
 const timers=[];let timerSeq=0;
 const context={S,document,EventSource,serverMode:true,API:'',location:{protocol:'http:'},Date:Clock,Number,JSON,
  setTimeout:(fn,ms)=>{timers.push({id:++timerSeq,fn,ms});return timerSeq;},
  clearTimeout:id=>{const i=timers.findIndex(t=>t.id===id);if(i>=0)timers.splice(i,1);},
  frameOf:()=>frame,curSym:()=>({symbol:S.symbol}),
  setInterval:fn=>intervals.push(fn),fetch:async()=>({ok:true,json:async()=>({provider:'toss',realtime:true})}),
  window:{addEventListener(){}},fmtP:p=>'$'+p,refreshLive:opt=>{refreshes++;options.push(opt);S.lastRefreshAttemptAt=now;},
  candles:{createPriceLine:()=>{priceLines++;return {applyOptions(){}}},removePriceLine(){}}};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../results/dashboard/toss-live.js'),'utf8'),context);
 await listeners.DOMContentLoaded();
 const a=streams[0];assert(a.url.endsWith('code=AAPL'));
 a.onmessage({data:JSON.stringify({kind:'status',state:'subscribed'})});
 a.onmessage({data:JSON.stringify({kind:'trade',price:240,timestamp:new Date(now).toISOString()})});
 assert(elements.realtimeLine.textContent.includes('시세 수신 시각'));
 assert(!elements.realtimeLine.textContent.includes('240'));
 assert.equal(priceLines,0);
 assert.equal(context.window.__tossQuote().price,240);
 assert(timers.some(t=>t.ms>14900&&t.ms<15200),'새 체결마다 15초 단발 만료를 예약한다');
 a.onmessage({data:JSON.stringify({kind:'quote',price:241,cached:true,timestamp:new Date(now+1000).toISOString()})});
 assert(elements.realtimeLine.textContent.includes('마지막 시세 시각'),'캐시 시세는 새 체결이 아니다');
 a.onmessage({data:JSON.stringify({kind:'trade',price:239,timestamp:new Date(now-1000).toISOString()})});
 assert.equal(context.window.__tossQuote().price,241,'이전 시각의 체결이 최신 시세를 덮지 않는다');
 now+=16000;intervals[0]();assert(elements.realtimeLine.textContent.includes('새 체결 대기'));
 assert.equal(refreshes,1);
 intervals[0]();assert.equal(refreshes,1); // throttled, not one REST request per tick
 S.selectedAsOf='2026-01-01';assert.equal(context.window.__tossQuote(),null);
 intervals[0]();assert(a.closed);assert.equal(context.window.__tossQuote(),null);
 assert(elements.realtimeLine.textContent.includes('실시간 가격 표시 없음'));
 S.selectedAsOf=null;S.symbol='MSFT';intervals[0]();assert(a.closed);
 a.onmessage({data:JSON.stringify({kind:'trade',price:999,timestamp:new Date().toISOString()})});
 assert(!elements.realtimeLine.textContent.includes('999'));
 S.autoRef=false;intervals[0]();assert(streams[1].closed);assert(elements.realtimeLine.textContent.includes('OFF'));
 S.autoRef=true;now+=5001;intervals[0]();assert.equal(refreshes,1,'no five-second candle polling');
 now+=25000;intervals[0]();assert.equal(refreshes,1,'daily does not poll at thirty seconds');
 now+=30000;intervals[0]();assert.equal(refreshes,2,'daily polls at sixty seconds without another trade');
 S.refreshing=true;now+=5001;intervals[0]();assert.equal(refreshes,2,'do not overlap a pending request');
 S.refreshing=false;document.hidden=true;intervals[0]();assert.equal(refreshes,2,'hidden tab does not poll');
 document.hidden=false;S.nextAutoAt=now+10000;intervals[0]();assert.equal(refreshes,2,'preserve error backoff');
 now+=25001;intervals[0]();assert.equal(refreshes,2);
 now+=30000;intervals[0]();assert.equal(refreshes,3);
 frame={marketSession:{state:'closed'}};now+=5001;intervals[0]();assert.equal(refreshes,3,'closed does not poll every five seconds');
 now+=55000;intervals[0]();assert.equal(refreshes,4,'closed checks market transition at sixty seconds');
 frame={marketSession:{state:'closed'},fetchedAt:new Date(now-1000).toISOString(),nextConfirmationAt:new Date(now+5000).toISOString()};
 now+=5001;intervals[0]();assert.equal(refreshes,5);assert.equal(options.at(-1).force,true,'buffer transition bypasses source cache');
 now+=5001;intervals[0]();assert.equal(refreshes,5,'force same boundary only once');
 S.tf='H4';frame.source='toss';intervals[0]();
 assert(elements.realtimeLine.textContent.includes('4시간봉: 토스 1분봉 집계'));
 frame.source='yfinance';intervals[0]();
 assert(elements.realtimeLine.textContent.includes('4시간봉: yfinance 집계'));
 delete frame.source;intervals[0]();
 assert(elements.realtimeLine.textContent.includes('공급처 확인 중'));
 // 2026-12-02 계약: 봉 기준은 Yahoo 확정 종가, 실시간 체결은 일·주·월봉에서도 구독한다.
 const scopedListeners={},scopedElements={},scopedStreams=[],scopedIntervals=[];
 const scopedS={symbol:'AAPL',tf:'D',autoRef:true,selectedAsOf:null,sourceKind:'live',refreshing:false,nextAutoAt:Infinity};
 const scopedFrame={source:'yfinance',fetchedAt:new Date(now-1000).toISOString(),marketSession:{state:'open'},candles:[{close:123},{close:125}]};
 let providerCalls=0,scopedRefreshes=0,scopedHeaderCalls=0,provider={provider:'toss',realtime:true,realtimeScope:'all'};
 const intraTFs=['M5','M15','M30','H1','H2','H4'];
 const scopedDocument={hidden:false,addEventListener:(type,fn)=>{scopedListeners[type]=fn},
  getElementById:id=>scopedElements[id]||(scopedElements[id]={hidden:true,textContent:'',addEventListener(type,fn){this[type]=fn}})};
 class ScopedEventSource {constructor(url){this.url=url;scopedStreams.push(this)}close(){this.closed=true}}
 const scopedTimers=[];let scopedTimerSeq=0;
 const scopedContext={S:scopedS,document:scopedDocument,EventSource:ScopedEventSource,serverMode:true,API:'',location:{protocol:'http:'},Date:Clock,Number,JSON,
  setTimeout:(fn,ms)=>{scopedTimers.push({id:++scopedTimerSeq,fn,ms});return scopedTimerSeq;},
  clearTimeout:id=>{const i=scopedTimers.findIndex(t=>t.id===id);if(i>=0)scopedTimers.splice(i,1);},
  isIntraTF:tf=>intraTFs.includes(tf),frameOf:()=>scopedFrame,curSym:()=>({symbol:scopedS.symbol}),
  setInterval:(fn,ms)=>{assert.equal(ms,1000);scopedIntervals.push(fn)},
  fetch:async()=>{providerCalls++;return {ok:true,json:async()=>provider}},window:{addEventListener(){},__refreshHeader:()=>{scopedHeaderCalls++;}},
  refreshLive:()=>{scopedRefreshes++;scopedS.lastRefreshAttemptAt=now}};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../results/dashboard/toss-live.js'),'utf8'),scopedContext);
 await scopedListeners.DOMContentLoaded();
 const tick=()=>{now+=1000;scopedIntervals[0]()};
 // 1초 동기화가 상단 가격 갱신을 호출해야 체결이 화면에 바로 반영된다.
 tick();
 assert(scopedHeaderCalls>0,'1초 동기화는 상단 가격 갱신을 호출한다');
 // 일·주·월봉도 SSE를 열고, 봉 기준이 Yahoo임을 같은 줄에서 밝힌다.
 for(const tf of ['D','W','M']){
  scopedS.tf=tf;tick();
  const stream=scopedStreams.at(-1),before=JSON.stringify(scopedFrame);
  assert(stream&&!stream.closed,`${tf}도 1초 이내 SSE를 연다`);
  stream.onmessage({data:JSON.stringify({kind:'status',state:'subscribed'})});
  stream.onmessage({data:JSON.stringify({kind:'trade',price:126,timestamp:new Date(now).toISOString()})});
  const quote=scopedContext.window.__tossQuote();
  assert.equal(quote.price,126);
  assert.equal(quote.fresh,true,'15초 이내 새 체결은 실시간으로 인정한다');
  const line=scopedElements.realtimeLine.textContent;
  assert(line.includes('봉 기준 Yahoo 일봉'),`${tf} 실시간·봉 기준 분리 표시`);
  assert.equal(JSON.stringify(scopedFrame),before,'체결은 Yahoo 원봉을 바꾸지 않는다');
  const scopedExpiry=scopedTimers.filter(t=>t.ms>14900&&t.ms<15200).at(-1);
  assert(scopedExpiry,'체결마다 단발 만료 타이머를 건다');
  const headerBefore=scopedHeaderCalls;scopedExpiry.fn();
  assert.equal(scopedHeaderCalls,headerBefore+1,'만료 순간 상단 가격을 다시 그린다');
  now+=16000;tick();
  assert.equal(scopedContext.window.__tossQuote().fresh,false,'15초가 지나면 Yahoo 확정 종가로 내려간다');
  stream.onmessage({data:JSON.stringify({kind:'trade',price:127,timestamp:new Date(now).toISOString()})});
  assert.equal(scopedContext.window.__tossQuote().fresh,true,'새 체결이 오면 다시 실시간이 된다');
 }
 for(const tf of intraTFs){
  scopedS.tf=tf;tick();
  const stream=scopedStreams.at(-1),before=JSON.stringify(scopedFrame);
  assert(!stream.closed,`${tf}는 1초 이내 SSE를 연다`);
  stream.onmessage({data:JSON.stringify({kind:'trade',price:240,timestamp:new Date(now).toISOString()})});
  assert.equal(scopedContext.window.__tossQuote().price,240);
  assert.equal(JSON.stringify(scopedFrame),before,'체결은 원봉을 바꾸지 않는다');
  scopedS.tf='D';tick();
  assert(!scopedStreams.at(-1).closed,'일봉으로 돌아와도 같은 종목 구독을 유지한다');
  assert.equal(scopedContext.window.__tossQuote().price,240,'일봉에서도 체결을 노출한다');
 }
 scopedS.tf='M5';scopedS.selectedAsOf='2026-01-01';const count=scopedStreams.length;tick();
 assert.equal(scopedStreams.length,count,'과거 분봉은 구독하지 않는다');
 scopedS.selectedAsOf=null;tick();const live=scopedStreams.at(-1);
 live.onmessage({data:JSON.stringify({kind:'trade',price:240,timestamp:new Date(now).toISOString()})});
 scopedS.selectedAsOf='2026-01-01';tick();assert(live.closed);assert.equal(scopedContext.window.__tossQuote(),null);
 scopedS.selectedAsOf=null;tick();assert(!scopedStreams.at(-1).closed);
 scopedS.autoRef=false;tick();assert(scopedStreams.at(-1).closed);
 scopedS.autoRef=true;tick();scopedDocument.hidden=true;tick();assert(scopedStreams.at(-1).closed);
 scopedDocument.hidden=false;tick();scopedS.symbol='BTC-USD';tick();assert(scopedStreams.at(-1).closed);
 scopedS.symbol='AAPL';scopedContext.serverMode=false;tick();assert(scopedStreams.at(-1).closed);
 scopedContext.serverMode=true;scopedS.tf='D';tick();
 assert.equal(providerCalls,1,'상태 동기화는 공급처 발견 요청을 추가하지 않는다');
 scopedS.nextAutoAt=0;scopedS.lastRefreshAttemptAt=now;tick();assert.equal(scopedRefreshes,0);
 now+=29000;scopedIntervals[0]();assert.equal(scopedRefreshes,0,'장중 일봉은 30초 조회를 금지한다');
 now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,1,'장중 일봉은 60초 조회한다');
 scopedS.tf='M5';now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,2,'장중 분봉은 30초 조회를 유지한다');
 scopedS.tf='W';now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,2,'직접 주봉 전환도 60초로 바뀐다');
 now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,3);
 scopedS.tf='M';now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,3);
 now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,4);
 scopedS.tf='H1';scopedFrame.marketSession.state='break';now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,5,'휴식 중 분봉도 기존 30초 주기를 유지한다');
 scopedFrame.marketSession.state='closed';now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,5);
 now+=30000;scopedIntervals[0]();assert.equal(scopedRefreshes,6,'폐장 분봉은 60초 조회한다');
 scopedS.tf='D';scopedFrame.nextConfirmationAt=new Date(now+5000).toISOString();
 now+=5001;scopedIntervals[0]();assert.equal(scopedRefreshes,7,'60초 전이라도 확정 경계는 강제 조회한다');
 now+=5001;scopedIntervals[0]();assert.equal(scopedRefreshes,7,'같은 경계의 중복 강제 조회를 막는다');
 // 같은 시각 REST 가격은 체결을 낮춰 덮지 않는다.
 const current=scopedStreams.at(-1);
 const emit=data=>current.onmessage({data:JSON.stringify(data)});
 const stamp=new Date(now).toISOString();
 emit({kind:'trade',price:102,timestamp:stamp});
 const firstGeneration=scopedContext.window.__tossQuote().generation;
 emit({kind:'quote',price:104,timestamp:stamp});
 assert.equal(scopedContext.window.__tossQuote().price,102,'같은 시각 REST 가격은 체결을 덮지 않는다');
 emit({kind:'quote',price:105,timestamp:new Date(now-1).toISOString()});
 assert.equal(scopedContext.window.__tossQuote().kind,'trade');
 now+=14999;assert.equal(scopedContext.window.__tossQuote().fresh,true);
 now+=1;assert.equal(scopedContext.window.__tossQuote().fresh,false,'정확히 15초는 거절한다');
 emit({kind:'trade',cached:true,price:106,timestamp:new Date(now).toISOString()});
 assert.equal(scopedContext.window.__tossQuote().fresh,false,'캐시 체결은 신선하지 않다');
 emit({kind:'trade',price:107,timestamp:new Date(now).toISOString()});
 current.onerror();assert.equal(scopedContext.window.__tossQuote(),null,'재연결 직후 이전 체결 폐기');
 emit({kind:'status',state:'subscribed'});
 assert.equal(scopedContext.window.__tossQuote(),null,'승인만으로 이전 체결을 되살리지 않는다');
 scopedS.symbol='MSFT';tick();const next=scopedStreams.at(-1);
 current.onmessage({data:JSON.stringify({kind:'trade',price:999,timestamp:new Date(now).toISOString()})});
 assert.equal(scopedContext.window.__tossQuote(),null,'닫힌 세대 지연 메시지 무시');
 next.onmessage({data:JSON.stringify({kind:'trade',price:108,timestamp:new Date(now).toISOString()})});
 assert(scopedContext.window.__tossQuote().generation>firstGeneration);
 assert.equal(scopedContext.window.__tossQuote().age,0);
 assert(scopedContext.window.__tossQuote().receivedAt);
 scopedS.symbol='AAPL';tick();
 assert.equal(scopedContext.window.__tossQuote(),null,'A→B→A도 새 체결부터 시작');
 scopedFrame.source='toss';tick();
 assert(scopedElements.realtimeLine.textContent.includes('봉 기준 토스 일봉'));
 assert(!scopedElements.realtimeLine.textContent.includes('Yahoo 확정 종가'));
 delete scopedFrame.source;tick();assert(scopedElements.realtimeLine.textContent.includes('공급처 확인 중'));
 scopedFrame.source='yfinance';
 // 구버전 서버(intraday 범위)만 일봉 구독을 닫고, 범위 필드가 없는 서버는 전체 주기와 호환한다.
 provider={provider:'toss',realtime:true,realtimeScope:'intraday'};await scopedElements.btnRefresh.click();
 assert(scopedStreams.at(-1).closed,'구버전 intraday 범위는 일봉 구독을 열지 않는다');
 assert(scopedElements.realtimeLine.textContent.startsWith('Yahoo 일봉 기반'));
 provider={provider:'toss',realtime:true};await scopedElements.btnRefresh.click();
 assert(!scopedStreams.at(-1).closed,'범위 필드가 없는 서버는 일봉 SSE와 호환된다');
 console.log('토스 체결 표시·세대 격리·15초 경계·전 주기 구독·시장별 조회 시험 통과');
})().catch(e=>{console.error(e);process.exit(1)});
