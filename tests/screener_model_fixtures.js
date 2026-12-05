'use strict';
/* 스크리너 판정 모형 회귀 검사. 네트워크·현재 시각 추정·실제 개인 자료를 쓰지 않는다. */
const assert=require('node:assert/strict');
const ScreenerModel=require('../results/dashboard/screener-model');
const {settings,evaluate,sort}=ScreenerModel;
const NOW=Date.parse('2026-12-02T01:05:04Z');
let checks=0;
const equal=(actual,expected,message)=>{assert.deepEqual(actual,expected,message);checks++;};
const ok=(value,message)=>{assert.ok(value,message);checks++;};
const notSame=(actual,expected,message)=>{assert.notStrictEqual(actual,expected,message);checks++;};
const same=(actual,expected,message)=>{assert.strictEqual(actual,expected,message);checks++;};
const match=(text,pattern,message)=>{assert.match(text,pattern,message);checks++;};

function businessDates(count,start='2026-09-01'){
 const out=[];let stamp=Date.parse(start+'T00:00:00Z');
 while(out.length<count){
  const date=new Date(stamp),weekday=date.getUTCDay();
  if(weekday!==0&&weekday!==6)out.push(date.toISOString().slice(0,10));
  stamp+=86400000;
 }
 return out;
}
function makeFrame(options={}){
 const count=options.count||21,dates=businessDates(count);
 const closes=options.closes||Array.from({length:count},(_,i)=>100+i);
 const volumes=options.volumes||Array.from({length:count},()=>1000);
 const sma20=options.sma20===undefined?110:options.sma20;
 const sma60=options.sma60===undefined?105:options.sma60;
 const candles=dates.map((time,i)=>({time,open:closes[i]-0.5,high:closes[i]+1,low:closes[i]-1,
  close:closes[i],volume:volumes[i]}));
 const lines={
  sma20:dates.map(time=>({time,value:sma20})),
  sma60:dates.map(time=>({time,value:sma60}))
 };
 const state=dates.map((_,i)=>options.states?.[i]||{sigA:'none',sigB:'none',sigC:'none',sigF:'none',
  rsi14:55,atr14:2,vol_ratio:1,don_hi:closes[i]-1,don_lo:closes[i]-2});
 const marks=options.marks||{A:[],B:[],C:[],F:[]};
 return {symbol:options.symbol||'AAPL',name:'테스트 종목',kind:options.kind||'stock',
  source:options.source||'yfinance',fetchedAt:options.fetchedAt||'2026-12-02T01:00:00Z',
  lastConfirmedTime:options.lastConfirmedTime||dates[count-1],candles,lines,state,marks,
  weekly:{candles:[{time:'2026-11-27',close:1}]},
  monthly:{candles:[{time:'2026-11-30',close:2}]},
  patternAnalysis:{timeline:[]},flagAnalysis:{timeline:[]},triangleAnalysis:{timeline:[]},
  task:{id:'server-job'},lifespan:{owner:'server'}};
}
const candidate={code:'candidate',label:'진입 검토',reason:'선택 조건과 가격 상한을 충족했어요.'};
const waiting={code:'wait',label:'조건 대기',reason:'선택한 전략의 진입 신호가 아직 충족되지 않았어요.'};
const blocked={code:'blocked',label:'자료 부족 · 판단 보류',reason:'선택 전략 계산에 필요한 자료가 부족해요.'};
const avoided={code:'avoid',label:'진입 보류 · 이탈 신호',reason:'이탈 신호가 있어요.'};
const chase={code:'chase',label:'추격 주의 · 진입 보류',reason:'가격 상한을 넘었어요.'};
function stub(decision){
 const calls=[];
 const fn=args=>{
  calls.push(args);
  return {code:'historical',setupDecision:typeof decision==='function'?decision(args):decision};
 };
 fn.calls=calls;
 return fn;
}
function evaluateWith(frame,options={}){
 const row={symbol:'AAPL',status:'ready',expectedDate:frame.lastConfirmedTime,frame,...(options.row||{})};
 const input={
  asset:options.asset||{symbol:'AAPL',name:'애플',kind:'stock'},
  row,
  filters:Object.prototype.hasOwnProperty.call(options,'filters')?options.filters:{trend:true,volumeMin:null,strategy:'any'},
  settings:options.settings||settings({}),
  now:options.now===undefined?NOW:options.now
 };
 if(Object.prototype.hasOwnProperty.call(options,'evaluateEntry'))input.evaluateEntry=options.evaluateEntry;
 else input.evaluateEntry=stub(candidate);
 return evaluate(input);
}

/* 1. 현재 차트 설정 복사 */
{
 const chart={entryFamily:'low',lowStrategies:['R'],entryStrategies:['A','F'],entryMode:'any',
  entryMaxAtr:1,unrelated:'무시'};
 const copied=settings(chart);
 equal(copied,{family:'low',lowSelected:['R'],selected:['A','F'],mode:'any',maxAtr:1});
 chart.lowStrategies.push('H');chart.entryStrategies.push('C');
 equal(copied.lowSelected,['R'],'설정 복사본은 원본 배열과 분리');
 equal(copied.selected,['A','F'],'설정 복사본은 원본 배열과 분리');
 equal(settings({}),{family:'legacy',lowSelected:['R','H'],selected:['F'],mode:'all',maxAtr:.5});
 equal(settings({entryFamily:'low',entryMaxAtr:0,entryStrategies:[],lowStrategies:[]}),
  {family:'low',lowSelected:[],selected:[],mode:'all',maxAtr:.5},'빈 전략과 잘못된 ATR 기본값');
 equal(settings(null),{family:'legacy',lowSelected:['R','H'],selected:['F'],mode:'all',maxAtr:.5});
}

/* 2. 추세 상승/하락/등호, 평균선 누락은 보류 */
{
 const risingFrame=makeFrame({count:21});
 const rising=evaluateWith(risingFrame);
 equal(rising.status,'match');equal(rising.reasonCode,'ok');equal(rising.statusLabel,'조건 충족');
 equal(rising.close,120);equal(rising.sma20,110);equal(rising.sma60,105);equal(rising.volumeRatio,1);
 match(rising.reason,/추세 충족/);ok(rising.reviewReady);
 equal(rising.reviewFrame.source,'yfinance');equal(rising.reviewFrame.symbol,'AAPL');
 equal(rising.reviewFrame.tf,'D');
 equal(rising.reviewFrame.fetchedAt,'2026-12-02T01:00:00Z');
 equal(rising.reviewFrame.lastConfirmedTime,risingFrame.lastConfirmedTime);
 equal(rising.reviewFrame.candles.at(-1).time,rising.reviewFrame.lastConfirmedTime,
  '차트 복기 계약: 마지막 봉이 확정 기준일');
 notSame(rising.reviewFrame.candles[0],risingFrame.candles[0],'reviewFrame 봉은 원본과 분리');
 notSame(rising.reviewFrame.state[0],risingFrame.state[0],'reviewFrame 상태는 원본과 분리');
 const falling=evaluateWith(makeFrame({count:21,sma20:125,sma60:120}));
 equal(falling.status,'miss');equal(falling.statusLabel,'조건 불충족');equal(falling.reasonCode,'ok');
 match(falling.reason,/추세 불충족/);
 const closeEqual=evaluateWith(makeFrame({count:21,sma20:120,sma60:105}));
 equal(closeEqual.status,'miss','종가와 SMA20이 같으면 상승 추세가 아니다');
 const averagesEqual=evaluateWith(makeFrame({count:21,sma20:110,sma60:110}));
 equal(averagesEqual.status,'miss','SMA20과 SMA60이 같으면 상승 추세가 아니다');
 const missing=makeFrame({count:21});
 missing.lines.sma20=missing.lines.sma20.filter(point=>point.time!==missing.lastConfirmedTime);
 const missingResult=evaluateWith(missing);
 equal(missingResult.status,'pending');equal(missingResult.reasonCode,'indicator-missing');
 match(missingResult.reason,/SMA20·SMA60/);ok(missingResult.reviewFrame,'자료가 검증되면 지표가 없어도 reviewFrame 유지');
 equal(missingResult.conditions.trend.state,'pending');
 const trendOff=makeFrame({count:21,sma20:125,sma60:120});
 const offResult=evaluateWith(trendOff,{filters:{trend:false,volumeMin:null,strategy:'any'}});
 equal(offResult.status,'match','추세 필터가 꺼져 있으면 추세 실패는 판정을 막지 않는다');
 equal(offResult.conditions.trend.state,'off');
 const noConditions=evaluateWith(makeFrame(),{filters:{trend:false,volumeMin:null,strategy:'any'}});
 match(noConditions.reason,/적용한 조건이 없어/);
 equal(noConditions.reasons,[noConditions.reason],'조건이 없어도 reasons 배열은 비우지 않는다');
 const missWithPass=evaluateWith(makeFrame({sma20:125,sma60:120}),
  {filters:{trend:true,volumeMin:1,strategy:'any'}});
 equal(missWithPass.status,'miss');equal(missWithPass.reasons.length,1,
  'reasons에는 miss를 만든 조건만 담고 통과 조건은 conditions에 둔다');
 match(missWithPass.reasons[0],/추세 불충족/);
 equal(missWithPass.reasons[0].includes('거래량 충족'),false);
 const pendingStrategy=evaluateWith(makeFrame(),
  {filters:{trend:true,volumeMin:1,strategy:'candidate'},evaluateEntry:stub(blocked)});
 equal(pendingStrategy.reasons.length,1,'pending 사유도 보류 조건만 담는다');
 match(pendingStrategy.reasons[0],/전략 보류/);
 const noAsset=evaluateWith(makeFrame(),{asset:{name:'애플'}});
 equal(noAsset.reasonCode,'symbol-missing','asset.symbol 없는 목록은 row.symbol로 대체하지 않는다');
}

/* 3. 거래량: 확정일 제외한 직전 20개, 0 누락, 비반올림 비교 */
{
 const volumes=Array.from({length:20},()=>100).concat([200]);
 const frame=makeFrame({count:21,volumes});
 const ratio=evaluateWith(frame,{filters:{trend:true,volumeMin:null,strategy:'any'}});
 equal(ratio.volumeRatio,2,'확정일 봉은 직전 20거래일 평균에서 제외');
 ok(Math.abs(ratio.volumeRatio-200/((20*100+200)/21))>0.05,'확정일 포함 평균과 구분');
 equal(evaluateWith(frame,{filters:{trend:true,volumeMin:2,strategy:'any'}}).status,'match','2배 이상 경계 포함');
 equal(evaluateWith(frame,{filters:{trend:true,volumeMin:2.0001,strategy:'any'}}).status,'miss');
 equal(evaluateWith(frame,{filters:{trend:true,volumeMin:1.9999,strategy:'any'}}).status,'match');
 match(evaluateWith(frame,{filters:{trend:true,volumeMin:2.5,strategy:'any'}}).reason,/거래량 불충족/);

 const thirds=Array.from({length:20},()=>3).concat([7]);
 const fractional=makeFrame({count:21,volumes:thirds});
 const unrounded=evaluateWith(fractional,{filters:{trend:true,volumeMin:2.333334,strategy:'any'}});
 equal(unrounded.status,'miss','반올림한 2.33이 아니라 실제 배수로 비교');
 match(unrounded.reason,/2\.3333333/,'사유 표시도 비교값의 차이를 보존');
 match(unrounded.reason,/2\.333334/);
 equal(evaluateWith(fractional,{filters:{trend:true,volumeMin:2.333333,strategy:'any'}}).status,'match');

 const zeroToday=Array.from({length:20},()=>100).concat([0]);
 const zeroTodayResult=evaluateWith(makeFrame({count:21,volumes:zeroToday}),
  {filters:{trend:true,volumeMin:1,strategy:'any'}});
 equal(zeroTodayResult.status,'pending');equal(zeroTodayResult.reasonCode,'volume-zero');
 match(zeroTodayResult.reason,/누락|0/);ok(zeroTodayResult.reviewFrame);
 equal(zeroTodayResult.close,120);equal(zeroTodayResult.volumeRatio,null);
 const zeroPrior=Array.from({length:20},(_,i)=>i===7?0:100).concat([200]);
 const zeroPriorResult=evaluateWith(makeFrame({count:21,volumes:zeroPrior}),
  {filters:{trend:true,volumeMin:1,strategy:'any'}});
 equal(zeroPriorResult.status,'pending');equal(zeroPriorResult.reasonCode,'volume-zero');
 const volumeOff=evaluateWith(makeFrame({count:21,volumes:zeroToday}),
  {filters:{trend:true,volumeMin:null,strategy:'any'}});
 equal(volumeOff.status,'match','거래량 필터가 꺼져 있으면 0 누락이 추세 판정을 막지 않는다');
 equal(volumeOff.conditions.volume.state,'off');
 const short=evaluateWith(makeFrame({count:20}),{filters:{trend:true,volumeMin:1,strategy:'any'}});
 equal(short.status,'pending');equal(short.reasonCode,'volume-history-missing');
 match(short.reason,/20개 미만/);
}

/* 4. 자료 상태·출처·기호·확정일·OHLCV 이상은 pending */
{
 const delayedFrame=makeFrame();
 const delayed=evaluateWith(delayedFrame,{row:{status:'stale',reason:'saved-frame-behind'}});
 equal(delayed.status,'pending');equal(delayed.reasonCode,'row-not-ready');
 equal(delayed.rowStatus,'stale');equal(delayed.rowReason,'saved-frame-behind');
 match(delayed.reason,/갱신 지연|이전 저장값/);
 equal(delayed.basis,delayedFrame.lastConfirmedTime);equal(delayed.close,120);
 equal(delayed.source,'yfinance');equal(delayed.fetchedAt,'2026-12-02T01:00:00Z');
 equal(delayed.reviewFrame,null,'검증되지 않은 자료는 차트 이동용 reviewFrame을 주지 않는다');

 for(const status of ['missing','calendar','cache-error','unsupported','unconfirmed']){
  const out=evaluateWith(makeFrame(),{row:{status,reason:'api-reason'}});
  equal(out.status,'pending',`${status} 상태는 pending`);
  equal(out.rowStatus,status);equal(out.rowReason,'api-reason');
  equal(out.reviewFrame,null);match(out.reason,/[가-힣]/);
 }
 const staleFlag=evaluateWith(makeFrame(),{row:{stale:true}});
 equal(staleFlag.status,'pending');equal(staleFlag.reasonCode,'row-stale');
 const lastError=evaluateWith(makeFrame(),{row:{lastError:{kind:'stale'}}});
 equal(lastError.status,'pending');equal(lastError.reasonCode,'last-error');

 const toss=makeFrame({source:'toss'});
 const tossResult=evaluateWith(toss);
 equal(tossResult.status,'pending');equal(tossResult.reasonCode,'source-mismatch');
 equal(tossResult.source,'toss');equal(tossResult.close,120,'pending에서도 확인된 종가는 표시 가능');
 equal(tossResult.reviewFrame,null);

 const wrongRowSymbol=evaluateWith(makeFrame(),{row:{symbol:'MSFT'}});
 equal(wrongRowSymbol.status,'pending');equal(wrongRowSymbol.reasonCode,'symbol-mismatch');
 equal(wrongRowSymbol.close,null,'다른 종목 자료의 가격을 표시하지 않는다');
 const wrongFrameSymbol=makeFrame();wrongFrameSymbol.symbol='MSFT';
 equal(evaluateWith(wrongFrameSymbol).reasonCode,'symbol-mismatch');

 const mismatch=makeFrame();
 const mismatchResult=evaluateWith(mismatch,{row:{expectedDate:'2026-11-30'}});
 equal(mismatchResult.status,'pending');equal(mismatchResult.reasonCode,'date-mismatch');
 equal(mismatchResult.basis,mismatch.lastConfirmedTime);
 equal(mismatchResult.close,120);equal(mismatchResult.reviewFrame,null);

 const invalidExpected=evaluateWith(makeFrame(),{row:{expectedDate:'2026-02-30'}});
 equal(invalidExpected.status,'pending');equal(invalidExpected.reasonCode,'expected-date-invalid');
 equal(evaluateWith(makeFrame(),{row:{expectedDate:null}}).reasonCode,'expected-date-missing');

 const noConfirmed=makeFrame();
 noConfirmed.lastConfirmedTime=null;
 const noConfirmedResult=evaluateWith(noConfirmed,{row:{expectedDate:'2026-12-01'}});
 equal(noConfirmedResult.reasonCode,'confirmed-missing');
 const notInCandles=makeFrame();
 notInCandles.lastConfirmedTime='2026-12-31';
 equal(evaluateWith(notInCandles,{row:{expectedDate:'2026-12-31'}}).reasonCode,'confirmed-invalid');

 equal(evaluateWith(makeFrame(),{row:{frame:null}}).reasonCode,'frame-missing');

 const roundedHigh=makeFrame();roundedHigh.candles[10].high=roundedHigh.candles[10].close-0.0001;
 equal(evaluateWith(roundedHigh).status,'match','서버 4자리 반올림 폭의 고저 차이는 허용');
 const badHigh=makeFrame();badHigh.candles[10].high=badHigh.candles[10].close-1;
 const badHighResult=evaluateWith(badHigh);
 equal(badHighResult.status,'pending');equal(badHighResult.reasonCode,'candles-invalid');
 equal(badHighResult.close,null,'유효하지 않은 봉의 종가는 표시하지 않는다');
 equal(badHighResult.reviewFrame,null);
 const weekly=makeFrame();weekly.tf='W';
 const weeklyResult=evaluateWith(weekly);
 equal(weeklyResult.reasonCode,'timeframe-mismatch');equal(weeklyResult.close,null);equal(weeklyResult.reviewFrame,null);
 const unsorted=makeFrame();[unsorted.candles[2],unsorted.candles[3]]=[unsorted.candles[3],unsorted.candles[2]];
 equal(evaluateWith(unsorted).reasonCode,'candles-unsorted');
 const duplicate=makeFrame();duplicate.candles[3].time=duplicate.candles[2].time;
 equal(evaluateWith(duplicate).reasonCode,'candles-unsorted');
 const fractional=makeFrame();fractional.candles[8].volume=10.5;
 equal(evaluateWith(fractional).reasonCode,'candles-invalid');
 const badDate=makeFrame();badDate.candles[4].time='2026-9-8';
 equal(evaluateWith(badDate).reasonCode,'candles-invalid');

 equal(evaluateWith(makeFrame(),{filters:null}).reasonCode,'filter-invalid','검색 조건 객체가 없으면 전체 match로 두지 않는다');
 equal(evaluateWith(makeFrame(),{filters:{trend:'true',volumeMin:null,strategy:'any'}}).reasonCode,'filter-invalid');
 equal(evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:'2',strategy:'any'}}).reasonCode,'filter-invalid');
 equal(evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:'bogus'}}).reasonCode,'filter-invalid');

 const missingSource=makeFrame();
 delete missingSource.source;
 equal(evaluateWith(missingSource).reasonCode,'source-mismatch','프레임 공급처가 없으면 행의 공급처로 대체하지 않는다');
}

/* 5. 전략 필터: candidate/wait/avoid/chase, blocked는 pending */
{
 for(const [code,decision] of [['candidate',candidate],['wait',waiting],['avoid',avoided],['chase',chase]]){
  const result=evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:code},
   evaluateEntry:stub(decision)});
  equal(result.status,'match',`${code} 필터와 같은 setupDecision`);
  equal(result.strategyCode,code);equal(result.strategyLabel,decision.label);
 }
 const wrong=evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:'wait'},
  evaluateEntry:stub(candidate)});
 equal(wrong.status,'miss');match(wrong.reason,/전략 불충족/);
 const blockedResult=evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:'candidate'},
  evaluateEntry:stub(blocked)});
 equal(blockedResult.status,'pending');equal(blockedResult.reasonCode,'strategy-blocked');
 equal(blockedResult.strategyCode,'blocked');ok(blockedResult.reviewFrame);
 match(blockedResult.reason,/전략 보류/);
 equal(blockedResult.reason.includes(blocked.reason),true,'setupDecision.reason을 보류 사유에 사용');
 const blockedOff=evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:'any'},
  evaluateEntry:stub(blocked)});
 equal(blockedOff.status,'match','전략 필터가 꺼져 있으면 전략 보류가 추세 판정을 막지 않는다');
 equal(blockedOff.strategyCode,'blocked');
 equal(blockedOff.reason.includes('전략 보류'),false);
 const trendFailBlocked=evaluateWith(makeFrame({sma20:125,sma60:120}),
  {filters:{trend:true,volumeMin:null,strategy:'candidate'},evaluateEntry:stub(blocked)});
 equal(trendFailBlocked.status,'pending','활성 전략의 자료 보류는 추세 실패보다 먼저 pending으로 둔다');
 const trendFailStrategyOff=evaluateWith(makeFrame({sma20:125,sma60:120}),
  {filters:{trend:true,volumeMin:null,strategy:'any'},evaluateEntry:stub(blocked)});
 equal(trendFailStrategyOff.status,'miss','전략 필터가 꺼져 있으면 추세 실패는 miss');
 const unavailable=evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:'candidate'},
  evaluateEntry:null});
 equal(unavailable.status,'pending');equal(unavailable.reasonCode,'strategy-unavailable');
 equal(unavailable.strategyCode,null);
 const thrower=()=>{throw new Error('전략 평가 실패');};
 const thrown=evaluateWith(makeFrame(),{filters:{trend:true,volumeMin:null,strategy:'candidate'},
  evaluateEntry:thrower});
 equal(thrown.status,'pending');equal(thrown.reasonCode,'strategy-unavailable');
 match(thrown.reason,/전략 보류/);
 equal(thrown.reason.includes('전략 평가 실패'),false,'내부 예외 문구를 그대로 노출하지 않는다');
}

/* 6. 빈 전략: blocked를 miss로 바꾸지 않고, 필터가 꺼져 있으면 막지 않는다 */
{
 const emptySettings=settings({entryStrategies:[]});
 equal(emptySettings.selected,[],'빈 전략 배열을 기본 F로 채우지 않는다');
 const emptyStub=stub(args=>args.selected.length?candidate:blocked);
 const active=evaluateWith(makeFrame(),{settings:emptySettings,
  filters:{trend:true,volumeMin:null,strategy:'candidate'},evaluateEntry:emptyStub});
 equal(active.status,'pending');equal(active.reasonCode,'strategy-blocked');
 equal(emptyStub.calls[0].selected.length,0);
 const inactive=evaluateWith(makeFrame(),{settings:emptySettings,
  filters:{trend:true,volumeMin:null,strategy:'any'},evaluateEntry:emptyStub});
 equal(inactive.status,'match');
}

/* 7. evaluateEntry 호출 인자와 복수 family 공통 호출 */
{
 const frame=makeFrame({count:25});
 const entry=stub(candidate);
 const lowSettings=settings({entryFamily:'low',lowStrategies:['R'],entryStrategies:['A'],
  entryMode:'any',entryMaxAtr:1});
 const result=evaluateWith(frame,{settings:lowSettings,
  filters:{trend:true,volumeMin:null,strategy:'candidate'},evaluateEntry:entry,now:123456});
 equal(result.status,'match');
 const args=entry.calls[0];
 equal(args.family,'low');equal(args.lowSelected,['R']);equal(args.selected,['A']);
 equal(args.mode,'any');equal(args.maxAtr,1);equal(args.index,24);equal(args.symbol,'AAPL');
 equal(args.tf,'D');equal(args.historical,true);equal(args.quote,null);equal(args.lastError,null);
 equal(args.enabled,false);equal(args.now,123456);
 equal(args.frame.candles.length,25);equal(args.frame.lastConfirmedTime,frame.lastConfirmedTime);
 same(args.frame,result.reviewFrame,'전략 호출에는 reviewFrame을 그대로 준다');

 const calls=[];
 const families=args=>{
  calls.push(args);
  return {setupDecision:args.family==='low'?waiting:candidate};
 };
 const legacy=evaluateWith(frame,{settings:settings({entryFamily:'legacy'}),
  filters:{trend:true,volumeMin:null,strategy:'candidate'},evaluateEntry:families});
 const low=evaluateWith(frame,{settings:settings({entryFamily:'low',lowStrategies:['H']}),
  filters:{trend:true,volumeMin:null,strategy:'candidate'},evaluateEntry:families});
 equal(legacy.status,'match');equal(low.status,'miss');
 equal(legacy.strategyCode,'candidate');equal(low.strategyCode,'wait');
 equal(calls[0].family,'legacy');equal(calls[1].family,'low');
 equal(calls[1].lowSelected.join(','),'H');
 notSame(legacy.reviewFrame,low.reviewFrame,'family별 reviewFrame은 서로 다른 객체');
 legacy.reviewFrame.candles[0].close=-1;
 ok(low.reviewFrame.candles[0].close!==-1,'한 family의 reviewFrame 변형이 다른 결과에 번지지 않는다');
}

/* 8. 확정일 이후 미래 봉·평균선·마커 격리와 필요한 필드만 복사 */
{
 const frame=makeFrame({count:26});
 const basis=frame.candles[24].time,future=frame.candles[25].time;
 const futureBar={time:future,open:9998,high:10000,low:9997,close:9999,volume:999999};
 frame.candles[25]=futureBar;
 frame.lastConfirmedTime=basis;
 frame.lines.sma20.push({time:future,value:9999});
 frame.lines.sma60.push({time:future,value:9999});
 frame.marks.A.push({time:future,side:'entry',info:'미래 A'});
 frame.marks.F.push({time:future,side:'exit',info:'미래 F'});
 frame.state[25]={sigA:'entry',sigB:'entry',sigC:'entry',sigF:'entry',rsi14:99,atr14:99,vol_ratio:99,don_hi:9999,don_lo:1};
 const before=structuredClone(frame);
 const entry=stub(candidate);
 const result=evaluateWith(frame,{row:{expectedDate:basis},
  filters:{trend:true,volumeMin:1,strategy:'candidate'},evaluateEntry:entry});
 equal(result.status,'match');equal(result.basis,basis);equal(result.close,frame.candles[24].close);
 equal(result.reviewFrame.candles.length,25);equal(result.reviewFrame.candles.at(-1).time,basis);
 equal(result.reviewFrame.state.length,25);
 equal(result.reviewFrame.marks.A.some(mark=>mark.time===future),false);
 equal(result.reviewFrame.marks.F.some(mark=>mark.time===future),false);
 equal(result.reviewFrame.lines.sma20.some(point=>point.time===future),false);
 equal(result.reviewFrame.lines.sma60.some(point=>point.time===future),false);
 equal(entry.calls[0].index,24);equal(entry.calls[0].frame.candles.length,25);
 equal(entry.calls[0].frame.lastConfirmedTime,basis);
 for(const key of ['weekly','monthly','patternAnalysis','flagAnalysis','triangleAnalysis','task','lifespan'])
  equal(Object.prototype.hasOwnProperty.call(result.reviewFrame,key),false,`reviewFrame에 ${key} 없음`);
 equal(frame,before,'미래 봉 격리 중 원본 frame 불변');
}

/* 9. 원본 불변: 전략이 reviewFrame을 변형해도 입력 frame은 그대로 */
{
 const frame=makeFrame();
 const before=structuredClone(frame);
 const entry=stub(args=>{
  args.frame.candles[0].close=-5;
  args.frame.state[0].sigF='entry';
  args.frame.lines.sma20[0].value=-5;
  args.frame.marks.F.push({time:frame.candles[0].time,side:'entry'});
  return candidate;
 });
 const result=evaluateWith(frame,{filters:{trend:true,volumeMin:null,strategy:'candidate'},
  evaluateEntry:entry});
 equal(frame,before,'원본 frame은 전략 호출 뒤에도 변하지 않는다');
 equal(result.close,120,'판정 값은 전략 호출 전 원본 봉에서 계산한다');
 same(result.reviewFrame,entry.calls[0].frame,'전략에는 reviewFrame 자체를 넘긴다');
}

/* 10. 정렬: 새 배열, 지원 키, 결측 마지막, 동률 symbol */
{
 const rows=[
  {symbol:'MSFT',close:null,volumeRatio:null,basis:null},
  {symbol:'AAPL',close:10,volumeRatio:1.5,basis:'2026-01-02'},
  {symbol:'TSLA',close:5,volumeRatio:2,basis:'2026-01-03'},
  {symbol:'GOOG',close:10,volumeRatio:2,basis:'2026-01-01'},
  {symbol:'NFLX',close:NaN,volumeRatio:undefined,basis:''},
  {symbol:'AMD',close:undefined,volumeRatio:3,basis:'2026-01-04'}
 ];
 const snapshot=structuredClone(rows);
 const closeAsc=sort(rows,'close','asc');
 equal(closeAsc.map(row=>row.symbol),['TSLA','AAPL','GOOG','AMD','MSFT','NFLX']);
 const closeDesc=sort(rows,'close','desc');
 equal(closeDesc.map(row=>row.symbol),['AAPL','GOOG','TSLA','AMD','MSFT','NFLX'],
  '내림차순에서도 결측은 마지막이고 동률은 symbol 오름차순');
 equal(sort(rows,'volumeRatio','asc').map(row=>row.symbol),['AAPL','GOOG','TSLA','AMD','MSFT','NFLX']);
 equal(sort(rows,'basis','asc').map(row=>row.symbol),['GOOG','AAPL','TSLA','AMD','MSFT','NFLX']);
 equal(sort(rows,'symbol','asc').map(row=>row.symbol),['AAPL','AMD','GOOG','MSFT','NFLX','TSLA']);
 equal(sort(rows,'symbol','desc').map(row=>row.symbol),['TSLA','NFLX','MSFT','GOOG','AMD','AAPL']);
 notSame(closeAsc,rows,'정렬은 새 배열을 준다');
 equal(rows,snapshot,'정렬은 입력 배열·행을 바꾸지 않는다');
 equal(sort([],'close','asc'),[]);
 equal(sort(null,'close','asc'),[]);
 const symbolMissing=[{symbol:''},{symbol:'B'},{symbol:'A'}];
 equal(sort(symbolMissing,'symbol','asc').map(row=>row.symbol),['A','B',''],
  '기호 결측도 마지막');
}

/* 11. 한국어 결과 라벨과 모형 표면 */
{
 equal(ScreenerModel.version,'SCREENER-2026-12-02');
 const matchResult=evaluateWith(makeFrame());
 equal(matchResult.statusLabel,'조건 충족');
 equal(evaluateWith(makeFrame({sma20:125})).statusLabel,'조건 불충족');
 equal(evaluateWith(makeFrame(),{row:{status:'stale'}}).statusLabel,'판단 보류');
 match(matchResult.reason,/[가-힣]/,'결과 사유는 한국어');
 ok(Array.isArray(matchResult.reasons));
 ok(matchResult.reasons.length>0);
 ok(!Object.prototype.hasOwnProperty.call(matchResult.reviewFrame,'state')||Array.isArray(matchResult.reviewFrame.state));
}

{
 const frame=makeFrame(),entry=stub(candidate);
 const result=evaluate({
  asset:{symbol:'AAPL',name:'애플',kind:'stock'},
  row:{symbol:'AAPL',status:'ready',expectedDate:frame.lastConfirmedTime,frame},
  filters:{trend:true,volumeMin:null,strategy:'any'},
  settings:settings({}),
  evaluateEntry:entry
 });
 equal(result.status,'match');
 equal(entry.calls[0].now,null,'now가 없으면 시계를 읽지 않고 null을 넘긴다');
}

/* 12. 복기 결정 식별: 원본·설정 변형 및 미래 봉과 분리 */
{
 const frame=makeFrame({count:26}),basis=frame.candles[24].time;
 frame.lastConfirmedTime=basis;
 const chosen=settings({entryStrategies:['F','A'],entryMode:'any',entryMaxAtr:1});
 const first=evaluateWith(frame,{settings:chosen}),identity=first.decisionIdentity;
 equal(Object.keys(identity),['symbol','tf','source','basis','dataRevision','settingsId']);
 equal(identity.symbol,'AAPL');equal(identity.tf,'D');equal(identity.source,'yfinance');equal(identity.basis,basis);
 ok(Object.isFrozen(identity));same(identity,first.reviewFrame.decisionIdentity);
 equal(identity.settingsId,JSON.stringify(['legacy',['A','F'],'any',1]));
 equal(first.reviewFrame.settingsId,identity.settingsId);equal(first.reviewFrame.dataRevision,identity.dataRevision);
 assert.throws(()=>{identity.basis='2099-01-01';},TypeError);checks++;
 assert.throws(()=>{first.decisionIdentity={};},TypeError);checks++;
 const roundTrip=JSON.parse(JSON.stringify(first.reviewFrame));equal(roundTrip.decisionIdentity,identity,'차트 복사 뒤에도 여섯 필드 보존');
 frame.candles[25].close+=.25;frame.state[25].atr14=999;chosen.selected.reverse();
 equal(evaluateWith(frame,{settings:chosen}).decisionIdentity,identity,'미래 봉 및 전략 순서가 불변 판정 식별을 바꾸지 않음');
 frame.candles[0].volume++;
 ok(evaluateWith(frame,{settings:chosen}).decisionIdentity.dataRevision!==identity.dataRevision,'기준일까지의 원본 정정은 새 개정');
 chosen.maxAtr=2;
 ok(evaluateWith(frame,{settings:chosen}).decisionIdentity.settingsId!==identity.settingsId,'ATR 설정 변경은 새 설정 식별');
 equal(first.decisionIdentity,identity,'나중에 원본·설정이 바뀌어도 저장 결정 불변');
 frame.dataRevision='server-revision-7';
 equal(evaluateWith(frame).decisionIdentity.dataRevision,'server-revision-7','서버 개정이 있으면 그대로 사용');
 const low=evaluateWith(frame,{settings:settings({entryFamily:'low',lowStrategies:['H','R'],entryMode:'all'})});
 equal(low.decisionIdentity.settingsId,JSON.stringify(['low',['H','R'],'any',.5]),'저점 매수 기존 any 의미 유지');
}

/* 13. 실제 공통 판정기를 호출해 historical 설정 의미가 그대로인지 대조한다. */
{
 const vm=require('node:vm'),fs=require('node:fs');
 const ctx={EntryModel:require('../results/dashboard/entry-model.js'),ChartTiming:require('../results/dashboard/chart-timing.js'),
  LowEntryContext:require('../results/dashboard/low-entry-context.js'),document:{addEventListener(){}}};
 vm.createContext(ctx);vm.runInContext(fs.readFileSync(require.resolve('../results/dashboard/entry-panel.js'),'utf8'),ctx);
 const frame=makeFrame({count:65});frame.state[64].sigF='entry';frame.state[64].sigB='exit';
 for(const chart of [{entryStrategies:['F'],entryMaxAtr:.5},{entryStrategies:['F'],entryMaxAtr:5},
  {entryStrategies:['B','F'],entryMode:'all'},{entryStrategies:['B','F'],entryMode:'any'},
  {entryStrategies:[]},{entryFamily:'low',lowStrategies:['R']},{entryFamily:'low',lowStrategies:[]}]){
  const configuration=settings(chart);let actual;
  const result=evaluateWith(frame,{settings:configuration,filters:{trend:false,volumeMin:null,strategy:'candidate'},
   evaluateEntry:args=>(actual=ctx.evaluateEntryContext(args))});
  equal(actual.code,'historical');equal(actual.settingsId,result.decisionIdentity.settingsId);
  same(actual.decisionIdentity,result.decisionIdentity);
  const context={...configuration,frame:result.reviewFrame,index:64,symbol:'AAPL',tf:'D',
   historical:true,quote:null,lastError:null,enabled:false,now:NOW};
  const direct=ctx.evaluateEntryContext(context);
  same(direct.decisionIdentity,result.decisionIdentity);
  equal(JSON.parse(JSON.stringify(actual.setupDecision)),JSON.parse(JSON.stringify(direct.setupDecision)));
  equal(result.strategyCode,direct.setupDecision.code,'불변 식별 추가가 실제 당시 전략 판정을 바꾸지 않음');
  const earlier=ctx.evaluateEntryContext({...context,index:63});
  equal(earlier.basis,frame.candles[63].time);equal(earlier.code,'historical');
  ok(!earlier.decisionIdentity,'다른 봉의 과거 판정은 검색 당시 판정이 아님');
  for(const changed of [{maxAtr:2},{symbol:'MSFT'},{tf:'W'},
    {frame:{...context.frame,symbol:'MSFT'}},{frame:{...context.frame,tf:'W'}},
    {frame:{...context.frame,source:'toss'}},{frame:{...context.frame,dataRevision:'다른 개정'}},
    configuration.family==='low'?{lowSelected:['H']}:{selected:['C']}]){
   ok(!ctx.evaluateEntryContext({...context,...changed}).decisionIdentity,'다른 자료나 전략에 원래 식별을 붙이지 않음');
  }
  same(ctx.evaluateEntryContext(context).decisionIdentity,result.decisionIdentity,'원래 봉과 전략으로 돌아오면 같은 식별');
 }
}

console.log(`스크리너 모형 fixture 통과 · ${checks}개 검사`);
