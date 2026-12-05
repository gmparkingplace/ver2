(function(root,factory){if(typeof module==='object'&&module.exports)module.exports=factory();else root.ScreenerModel=factory();})(typeof self!=='undefined'?self:this,function(){
 'use strict';
 /*
  * 스크리너 판정 모형 (순수 계산 · 네트워크/날짜 추정/개인 정보 없음)
  *
  * 계약
  *  - ScreenerModel.settings(S): 현재 차트 설정의 복사본
  *      {family, lowSelected, selected, mode, maxAtr}
  *  - ScreenerModel.evaluate({asset,row,filters,settings,evaluateEntry,now}):
  *      {symbol,name,kind,status,reason,reasons,reasonCode,basis,expectedDate,
  *       source,fetchedAt,close,sma20,sma60,volumeRatio,strategyCode,
  *       strategyLabel,reviewFrame}
  *      (+ statusLabel, rowStatus, rowReason, reviewReady, conditions)
  *  - ScreenerModel.sort(rows,key,direction): 새 배열, 지원 키 symbol/close/volumeRatio/basis
  *
  * 판정 자료 조건(모두 통과해야 match/miss 판정)
  *  - row.status === 'ready', row.symbol === asset.symbol, frame.symbol이 있으면 같은 코드
  *  - frame.tf가 있으면 'D'여야 한다. 주·월봉 frame은 일봉 스크리너에 쓰지 않는다.
  *  - fetchedAt 나이로 임의 TTL을 만들지 않는다. 지연 여부는 API의 row.status/stale/
  *    lastError로만 판단한다(일봉 확정 자료는 조회일과 기준일이 다를 수 있음).
  *  - 일봉 frame.source === 'yfinance', frame.lastConfirmedTime === row.expectedDate
  *  - 일봉 날짜는 YYYY-MM-DD 달력 날짜, 전체 봉이 시간 오름차순이고 OHLCV 기본 유효
  *  - 가격은 소수 4자리 전송이므로 고저 관계에서 0.0001 반올림 폭만 허용한다.
  *  - 확정 봉이 실제 candles 안에 존재
  *  자료 이상·지연·확정 누락·전략 blocked·활성 조건 지표 부족은 pending이며
  *  조건 불충족(miss)과 구분한다. pending에서도 확인된 기준일의 종가·평균·거래량
  *  배수는 표시할 수 있지만, reviewFrame은 위 자료 조건을 모두 통과한 경우에만 준다.
  *
  * 추세
  *  - 종가 > SMA20 > SMA60 (엄격한 >). 값은 frame.lines.sma20/sma60의 같은 날짜 값을
  *    그대로 쓰며, 없으면 종가로 합성하지 않고 추세 조건을 보류한다.
  *
  * 거래량 배수
  *  - 확정일 거래량 / 직전 20개 저장 일봉의 평균(확정일 봉 제외)
  *  - 평균은 20개 양의 정수 거래량의 비반올림 평균이다. 휴일 봉을 만들지 않는다.
  *  - 서버가 누락 거래량을 0으로 보낼 수 있으므로 확정일 또는 직전 20봉 중 하나라도
  *    0이면 배수를 확정하지 않고 pending(volume-zero)으로 둔다.
  *  - volumeMin 비교는 반올림하지 않은 배수로 ratio >= volumeMin이다.
  *
  * 전략
  *  - 확정 인덱스에서 evaluateEntry({...settings,frame:reviewFrame,
  *    index,symbol,tf:'D',historical:true,quote:null,lastError:null,enabled:false,now})를
  *    호출하고 setupDecision.code/label/reason만 판정에 쓴다(entry.code의 'historical'은 무시).
  *  - setupDecision.code === 'blocked' 또는 판단 불가는 pending(strategy-blocked/
  *    strategy-unavailable)이며 miss가 아니다.
  *  - filters.strategy === 'any'이면 전략 보류가 추세·거래량 판정을 막지 않는다.
  *
  * reviewFrame
  *  - 기준일까지 candles/state/lines/marks만 복사해 자른다. 미래 봉·미래 평균선·
  *    미래 마커는 넣지 않는다. weekly/monthly, 패턴/lifespan, 서버 작업 참조,
  *    개인 자료는 복사하지 않는다.
  *  - symbol/tf/source/fetchedAt/lastConfirmedTime과 평가에 필요한 state를 포함한다.
  *
  * 정렬
  *  - 방향은 'asc'(기본) 또는 'desc'. 결측은 방향과 관계없이 항상 마지막이고,
  *    값이 같으면 symbol 오름차순으로 안정 정렬한다. 원본 배열과 행은 바꾸지 않는다.
  */
 const MODEL_VERSION='SCREENER-2026-12-02';
 const STATUS_LABEL=Object.freeze({match:'조건 충족',miss:'조건 불충족',pending:'판단 보류'});
 // API row.status 코드는 유지하고, 화면 사유에는 한국어 상태를 쓴다.
 const ROW_STATUS_LABEL=Object.freeze({missing:'저장 일봉 없음',calendar:'거래 달력 확인 불가',
  'cache-error':'저장 일봉 이상',unsupported:'지원하지 않는 자료',stale:'이전 저장값 또는 갱신 지연',
  unconfirmed:'확정 대기',ready:'확정 자료'});
 const STRATEGY_FILTERS=Object.freeze(['any','candidate','wait','avoid','chase']);
 const STRATEGY_CODES=Object.freeze(['candidate','wait','avoid','chase']);
 const SORT_KEYS=Object.freeze(['symbol','close','volumeRatio','basis']);
 const DAY_RE=/^\d{4}-\d{2}-\d{2}$/;
 // 서버는 가격을 소수 4자리로 전송한다. 그 반올림 폭만 고저 관계에서 허용한다.
 const PRICE_ROUNDING=1e-4;

 function object(value){return value!==null&&typeof value==='object'&&!Array.isArray(value)?value:null;}
 function text(value){return typeof value==='string'&&value.length>0?value:null;}
 function finiteNumber(value){return typeof value==='number'&&Number.isFinite(value);}
 function positiveNumber(value){return finiteNumber(value)&&value>0;}
 function dayValue(value){
  if(typeof value!=='string'||!DAY_RE.test(value))return null;
  const year=Number(value.slice(0,4)),month=Number(value.slice(5,7)),day=Number(value.slice(8,10));
  const stamp=new Date(Date.UTC(year,month-1,day));
  return stamp.getUTCFullYear()===year&&stamp.getUTCMonth()===month-1&&stamp.getUTCDate()===day?value:null;
 }
 function numberText(value){
  if(!finiteNumber(value))return '—';
  // 표시만 8유효숫자로 줄인다. 판정 비교는 원래 값을 그대로 쓴다.
  return String(Number(value.toPrecision(8)));
 }
 function copyObject(value){return object(value)?{...value}:value;}

 /* 결정 식별은 원천 개정 또는 확정일까지의 자료 내용에 고정한다. */
 function canonical(value){
  if(Array.isArray(value))return '['+value.map(canonical).join(',')+']';
  if(object(value))return '{'+Object.keys(value).sort().map(key=>JSON.stringify(key)+':'+canonical(value[key])).join(',')+'}';
  return JSON.stringify(value)??'null';
 }
 function revisionOf(frame,reviewFrame){
  if(text(frame.dataRevision))return frame.dataRevision;
  const input=canonical({candles:reviewFrame.candles,state:reviewFrame.state,lines:reviewFrame.lines,marks:reviewFrame.marks});
  let hash=0xcbf29ce484222325n;
  for(let i=0;i<input.length;i++)hash=BigInt.asUintN(64,(hash^BigInt(input.charCodeAt(i)))*0x100000001b3n);
  return 'screener-fnv1a64:'+hash.toString(16).padStart(16,'0');
 }
 function settingsIdOf(s){
  const allowed=s.family==='low'?['R','H']:['A','B','C','F'];
  const selected=[...new Set(s.family==='low'?s.lowSelected:s.selected)].filter(id=>allowed.includes(id)).sort();
  return JSON.stringify([s.family,selected,s.family==='low'?'any':s.mode,s.maxAtr]);
 }
 function pinIdentity(target,identity){
  Object.defineProperty(target,'decisionIdentity',{value:identity,enumerable:true,writable:false,configurable:false});
 }
 /* 현재 차트 S에서 스크리너가 공통으로 쓰는 전략 설정만 복사한다. */
 function settings(source){
  const s=object(source)||{};
  return {
   family:s.entryFamily==='low'?'low':'legacy',
   lowSelected:Array.isArray(s.lowStrategies)?s.lowStrategies.slice():['R','H'],
   selected:Array.isArray(s.entryStrategies)?s.entryStrategies.slice():['F'],
   mode:s.entryMode==='any'?'any':'all',
   maxAtr:positiveNumber(s.entryMaxAtr)?s.entryMaxAtr:.5
  };
 }
 function normalizedSettings(input){
  const s=object(input);
  if(!s)return settings(null);
  if('family' in s||'selected' in s||'lowSelected' in s||'mode' in s||'maxAtr' in s){
   return {
    family:s.family==='low'?'low':'legacy',
    lowSelected:Array.isArray(s.lowSelected)?s.lowSelected.slice():['R','H'],
    selected:Array.isArray(s.selected)?s.selected.slice():['F'],
    mode:s.mode==='any'?'any':'all',
    maxAtr:positiveNumber(s.maxAtr)?s.maxAtr:.5
   };
  }
  return settings(s);
 }
 function normalizedFilters(input){
  if(input===null||input===undefined)
   return {error:'화면의 검색 조건이 없어 판정하지 않습니다.',filters:null};
  const f=object(input);
  if(!f)return {error:'화면의 검색 조건 형식이 올바르지 않아 판정하지 않습니다.',filters:null};
  if(f.trend!==null&&f.trend!==undefined&&typeof f.trend!=='boolean')
   return {error:'화면의 추세 조건 값이 Boolean이 아니어서 판정하지 않습니다.',filters:null};
  let volumeMin=null;
  if(f.volumeMin!==null&&f.volumeMin!==undefined){
   if(!finiteNumber(f.volumeMin))return {error:'화면의 거래량 기준이 숫자가 아니어서 판정하지 않습니다.',filters:null};
   volumeMin=f.volumeMin;
  }
  let strategy='any';
  if(f.strategy!==null&&f.strategy!==undefined){
   if(!STRATEGY_FILTERS.includes(f.strategy))return {error:'화면의 전략 조건 값이 올바르지 않아 판정하지 않습니다.',filters:null};
   strategy=f.strategy;
  }
  return {error:null,filters:{trend:f.trend===true,volumeMin,strategy}};
 }

 /* 일봉 전체의 날짜·정렬·OHLCV 기본 계약. 주식/코인 저장 일봉에 같은 규칙을 쓴다. */
 function validateCandles(candles){
  if(!Array.isArray(candles)||candles.length===0)return {code:'frame-missing',message:'일봉 자료가 없어 판정하지 않습니다.'};
  let previous=null;
  for(const candle of candles){
   if(!object(candle))return {code:'candles-invalid',message:'일봉 형식이 올바르지 않아 판정하지 않습니다.'};
   const stamp=dayValue(candle.time);
   if(!stamp)return {code:'candles-invalid',message:'일봉 날짜가 YYYY-MM-DD 형식이 아니어서 판정하지 않습니다.'};
   if(previous!==null&&stamp<=previous)return {code:'candles-unsorted',message:'일봉이 시간 오름차순으로 정렬되어 있지 않아 판정하지 않습니다.'};
   for(const key of ['open','high','low','close'])if(!positiveNumber(candle[key]))
    return {code:'candles-invalid',message:`일봉 ${key} 값이 양수가 아니어서 판정하지 않습니다.`};
   if(!(candle.high+PRICE_ROUNDING>=candle.low&&candle.high+PRICE_ROUNDING>=candle.open&&
     candle.high+PRICE_ROUNDING>=candle.close&&candle.low-PRICE_ROUNDING<=candle.open&&
     candle.low-PRICE_ROUNDING<=candle.close))
    return {code:'candles-invalid',message:'일봉 고가·저가와 시가·종가의 관계가 올바르지 않아 판정하지 않습니다.'};
   if(!Number.isInteger(candle.volume)||candle.volume<0)
    return {code:'candles-invalid',message:'일봉 거래량이 정수가 아니어서 판정하지 않습니다.'};
   previous=stamp;
  }
  return null;
 }

 function lineValue(lines,key,time){
  const list=object(lines)&&Array.isArray(lines[key])?lines[key]:[];
  for(const point of list){
   if(object(point)&&point.time===time)return finiteNumber(point.value)?point.value:null;
  }
  return null;
 }

 /* 확정일 봉을 제외한 직전 20개 저장 일봉만 쓴다. 0은 누락으로 본다. */
 function volumeStats(candles,index){
  if(!Array.isArray(candles)||index<0)
   return {ratio:null,code:'volume-history-missing',message:'확정 봉 위치를 확인할 수 없어 거래량 배수를 계산하지 않습니다.'};
  if(index<20)
   return {ratio:null,code:'volume-history-missing',message:'확정일 이전 저장 일봉이 20개 미만이라 거래량 배수를 계산하지 않습니다.'};
  const basis=candles[index];
  if(!Number.isInteger(basis.volume)||basis.volume<=0)
   return {ratio:null,code:'volume-zero',message:'확정일 거래량이 0이거나 정수가 아니에요. 누락으로 보고 배수를 계산하지 않습니다.'};
  let sum=0;
  for(let i=index-20;i<index;i++){
   const volume=candles[i].volume;
   if(!Number.isInteger(volume)||volume<=0)
    return {ratio:null,code:'volume-zero',message:`직전 ${index-i}번째 저장 일봉의 거래량이 0이거나 정수가 아니에요. 누락으로 보고 배수를 계산하지 않습니다.`};
   sum+=volume;
  }
  const average=sum/20;
  if(!finiteNumber(average)||average<=0)
   return {ratio:null,code:'volume-history-missing',message:'직전 20개 저장 일봉의 평균 거래량이 양수가 아니어서 배수를 계산하지 않습니다.'};
  const ratio=basis.volume/average;
  if(!finiteNumber(ratio)||ratio<0)
   return {ratio:null,code:'volume-history-missing',message:'거래량 배수를 유한한 값으로 계산하지 못했습니다.'};
  return {ratio,code:null,message:null};
 }

 /* 기준일까지 필요한 필드만 복사한다. 원본 frame은 읽기만 한다. */
 function makeReviewFrame({source,frame,symbol,candles,basisIndex}){
  const allowed=new Set(candles.slice(0,basisIndex+1).map(candle=>candle.time));
  const lines={},marks={};
  for(const key of ['sma20','sma60']){
   const list=object(frame.lines)&&Array.isArray(frame.lines[key])?frame.lines[key]:[];
   lines[key]=list.filter(point=>object(point)&&allowed.has(point.time)).map(point=>({...point}));
  }
  for(const key of ['A','B','C','F']){
   const list=object(frame.marks)&&Array.isArray(frame.marks[key])?frame.marks[key]:[];
   marks[key]=list.filter(mark=>object(mark)&&allowed.has(mark.time)).map(mark=>({...mark}));
  }
  return {
   symbol,
   tf:'D',
   candles:candles.slice(0,basisIndex+1).map(candle=>({...candle})),
   state:Array.isArray(frame.state)?frame.state.slice(0,basisIndex+1).map(copyObject):[],
   lines,
   marks,
   source,
   fetchedAt:text(frame.fetchedAt),
   lastConfirmedTime:frame.lastConfirmedTime
  };
 }
 function evaluateStrategy(evaluateEntry,args){
  const unavailable=()=>({ok:false,pending:true,pendingCode:'strategy-unavailable',code:null,label:null,reason:null});
  if(typeof evaluateEntry!=='function')return unavailable();
  try{
   const result=evaluateEntry(args),decision=object(result)&&object(result.setupDecision);
   if(!decision||!text(decision.code))return unavailable();
   const code=decision.code,label=text(decision.label),reason=text(decision.reason);
   if(code==='blocked')
    return {ok:false,pending:true,pendingCode:'strategy-blocked',code,label,reason};
   if(!STRATEGY_CODES.includes(code))
    return {ok:false,pending:true,pendingCode:'strategy-unavailable',code,label,reason};
   return {ok:true,pending:false,pendingCode:null,code,label,reason};
  }catch(_error){
   return unavailable();
  }
 }

 function evaluate(input){
  const x=object(input)||{};
  const asset=object(x.asset)||{};
  const row=object(x.row)||{};
  const frame=object(row.frame);
  const expectedDate=text(row.expectedDate);
  const frameSource=text(frame&&frame.source);
  const symbol=text(asset.symbol);
  const name=text(asset.name)||text(row.name)||symbol||'';
  const kind=text(asset.kind)||text(row.kind)||'stock';
  const settingsValue=normalizedSettings(x.settings);
  const filterValue=normalizedFilters(x.filters);
  const out={
   symbol:symbol||null,name,kind,
   status:'pending',statusLabel:STATUS_LABEL.pending,
   rowStatus:text(row.status),rowReason:text(row.reason),
   reason:'',reasons:[],reasonCode:'frame-missing',
   basis:null,expectedDate,
   source:frameSource||text(row.source),
   fetchedAt:text(frame&&frame.fetchedAt)||text(row.fetchedAt),
   close:null,sma20:null,sma60:null,volumeRatio:null,
   strategyCode:null,strategyLabel:null,
   reviewFrame:null,reviewReady:false,dataRevision:null,settingsId:null,
   conditions:{
    trend:{active:false,state:'off',reasonCode:null,reason:null},
    volume:{active:false,state:'off',reasonCode:null,reason:null},
    strategy:{active:false,state:'off',reasonCode:null,reason:null}
   }
  };
  function pending(code,message){
   out.status='pending';out.statusLabel=STATUS_LABEL.pending;
   out.reasonCode=code;out.reason=message;out.reasons=[message];
   out.reviewFrame=null;out.reviewReady=false;
   return out;
  }

  if(!symbol)return pending('symbol-missing','종목 코드를 확인할 수 없어 판정하지 않습니다.');
  if(!frame)return pending('frame-missing','일봉 자료가 없어 판정하지 않습니다.');
  if(frame.symbol!=null&&frame.symbol!==symbol)
   return pending('symbol-mismatch','일봉 종목 코드가 선택 종목과 달라 판정하지 않습니다.');
  if(text(row.symbol)!==symbol)
   return pending('symbol-mismatch','목록의 종목 코드가 선택 종목과 달라 판정하지 않습니다.');
  if(frame.tf!=null&&frame.tf!=='D')
   return pending('timeframe-mismatch','일봉이 아닌 자료여서 판정하지 않습니다.');

  const candles=Array.isArray(frame.candles)?frame.candles:null;
  const dataIssue=validateCandles(candles);
  let basisIndex=-1,volume=null;
  if(!dataIssue&&dayValue(frame.lastConfirmedTime)){
   basisIndex=candles.findIndex(candle=>candle.time===frame.lastConfirmedTime);
   if(basisIndex>=0){
    out.basis=frame.lastConfirmedTime;
    out.close=positiveNumber(candles[basisIndex].close)?candles[basisIndex].close:null;
    out.sma20=lineValue(frame.lines,'sma20',out.basis);
    out.sma60=lineValue(frame.lines,'sma60',out.basis);
    volume=volumeStats(candles,basisIndex);
    out.volumeRatio=volume.ratio;
   }
  }

  if(row.status!=='ready'){
   const status=text(row.status)||'상태 없음';
   const label=Object.prototype.hasOwnProperty.call(ROW_STATUS_LABEL,status)?ROW_STATUS_LABEL[status]:status;
   return pending('row-not-ready',`${label} 상태로 판정하지 않습니다.`);
  }
  if(row.stale===true||frame.stale===true)
   return pending('row-stale','이전 저장값 또는 지연 자료여서 판정하지 않습니다.');
  if(row.lastError||frame.lastError)
   return pending('last-error','최근 조회 오류가 남아 있어 판정하지 않습니다.');
  if(frameSource!=='yfinance')
   return pending('source-mismatch',`일봉 공급처가 yfinance가 아니라서 판정하지 않습니다(${out.source||'공급처 없음'}).`);
  if(!expectedDate)return pending('expected-date-missing','기대 기준일이 없어 확정 봉을 확인할 수 없습니다.');
  if(!dayValue(expectedDate))return pending('expected-date-invalid','기대 기준일이 일봉 날짜(YYYY-MM-DD) 형식이 아니어서 판정하지 않습니다.');
  if(typeof frame.lastConfirmedTime!=='string')return pending('confirmed-missing','확정 일봉 시각이 없어 판정하지 않습니다.');
  if(!dayValue(frame.lastConfirmedTime))return pending('confirmed-invalid','확정 일봉 시각이 일봉 날짜(YYYY-MM-DD) 형식이 아니어서 판정하지 않습니다.');
  if(dataIssue)return pending(dataIssue.code,dataIssue.message);
  if(basisIndex<0)return pending('confirmed-invalid','확정 일봉 시각이 일봉 목록에 없어 판정하지 않습니다.');
  if(expectedDate!==frame.lastConfirmedTime)
   return pending('date-mismatch',`확정 봉 ${frame.lastConfirmedTime}이 기대일 ${expectedDate}와 달라 판정하지 않습니다.`);
  if(filterValue.error)return pending('filter-invalid',filterValue.error);

  const filters=filterValue.filters;
  const reviewFrame=makeReviewFrame({source:frameSource,frame,symbol,candles,basisIndex});
  const dataRevision=revisionOf(frame,reviewFrame),settingsId=settingsIdOf(settingsValue);
  const identity=Object.freeze({symbol,tf:'D',source:frameSource,basis:out.basis,dataRevision,settingsId});
  pinIdentity(out,identity);pinIdentity(reviewFrame,identity);
  out.dataRevision=reviewFrame.dataRevision=dataRevision;
  out.settingsId=reviewFrame.settingsId=settingsId;
  out.reviewFrame=reviewFrame;out.reviewReady=true;

  /* entry-panel의 evaluateEntryContext에 그대로 넘길 문맥. reviewFrame은 원본의 복사본이라
     evaluator가 변형해도 원본 frame은 바뀌지 않는다. */
  const entry=evaluateStrategy(x.evaluateEntry,{
   ...settingsValue,
   frame:reviewFrame,
   index:basisIndex,
   symbol,
   tf:'D',
   historical:true,
   quote:null,
   lastError:null,
   enabled:false,
   now:finiteNumber(x.now)?x.now:null
  });
  out.strategyCode=entry.code||null;
  out.strategyLabel=entry.label||null;

  const trend=out.conditions.trend;
  if(filters.trend){
   trend.active=true;
   if(out.close===null||out.sma20===null||out.sma60===null){
    trend.state='pending';trend.reasonCode='indicator-missing';
    trend.reason='추세 보류 · 기준일 종가 또는 차트의 SMA20·SMA60 값이 없어 계산하지 않습니다.';
   }else if(out.close>out.sma20&&out.sma20>out.sma60){
    trend.state='pass';
    trend.reason=`추세 충족 · 종가 ${numberText(out.close)} > SMA20 ${numberText(out.sma20)} > SMA60 ${numberText(out.sma60)}`;
   }else{
    trend.state='fail';
    trend.reason=`추세 불충족 · 종가 ${numberText(out.close)} · SMA20 ${numberText(out.sma20)} · SMA60 ${numberText(out.sma60)} (종가 > SMA20 > SMA60 아님)`;
   }
  }

  const volumeCondition=out.conditions.volume;
  if(filters.volumeMin!==null){
   volumeCondition.active=true;
   if(!volume)volume=volumeStats(candles,basisIndex);
   if(volume.ratio===null){
    volumeCondition.state='pending';volumeCondition.reasonCode=volume.code;
    volumeCondition.reason=`거래량 보류 · ${volume.message}`;
   }else if(volume.ratio>=filters.volumeMin){
    volumeCondition.state='pass';
    volumeCondition.reason=`거래량 충족 · 확정일 거래량이 직전 20거래일 평균의 ${numberText(volume.ratio)}배입니다(기준 ${numberText(filters.volumeMin)}배 이상).`;
   }else{
    volumeCondition.state='fail';
    volumeCondition.reason=`거래량 불충족 · ${numberText(volume.ratio)}배 < 기준 ${numberText(filters.volumeMin)}배`;
   }
  }

  const strategy=out.conditions.strategy;
  if(filters.strategy!=='any'){
   strategy.active=true;
   if(!entry.ok){
    strategy.state='pending';strategy.reasonCode=entry.pendingCode||'strategy-unavailable';
    const label=entry.label||'자료 부족',detail=entry.reason?` — ${entry.reason}`:'';
    strategy.reason=`전략 보류 · ${label}${detail}`;
   }else if(entry.code===filters.strategy){
    strategy.state='pass';
    strategy.reason=`전략 충족 · ${entry.label||entry.code}${entry.reason?` — ${entry.reason}`:''}`;
   }else{
    strategy.state='fail';
    strategy.reason=`전략 불충족 · ${entry.label||entry.code}${entry.reason?` — ${entry.reason}`:''}`;
   }
  }

  const active=[trend,volumeCondition,strategy].filter(condition=>condition.active);
  const pendingConditions=active.filter(condition=>condition.state==='pending');
  const failedConditions=active.filter(condition=>condition.state==='fail');
  const passedConditions=active.filter(condition=>condition.state==='pass');
  if(pendingConditions.length){
   out.status='pending';out.statusLabel=STATUS_LABEL.pending;
   out.reasons=pendingConditions.map(condition=>condition.reason).filter(Boolean);
   out.reason=out.reasons.join(' ');
   out.reasonCode=pendingConditions[0].reasonCode||'data-pending';
  }else if(failedConditions.length){
   out.status='miss';out.statusLabel=STATUS_LABEL.miss;
   out.reasons=failedConditions.map(condition=>condition.reason).filter(Boolean);
   out.reason=out.reasons.join(' ');
   out.reasonCode='ok';
  }else{
   out.status='match';out.statusLabel=STATUS_LABEL.match;
   out.reasons=passedConditions.map(condition=>condition.reason).filter(Boolean);
   out.reason=out.reasons.length?out.reasons.join(' '):'적용한 조건이 없어 자료 상태만 확인했어요.';
   if(!out.reasons.length)out.reasons=[out.reason];
   out.reasonCode='ok';
  }
  return out;
 }

 function compareSymbol(a,b){
  const left=text(a&&a.symbol)||'',right=text(b&&b.symbol)||'';
  return left<right?-1:left>right?1:0;
 }
 function isMissing(key,value){
  if(key==='symbol'||key==='basis')return !text(value);
  return !finiteNumber(value);
 }
 /* 새 배열을 돌려주며 입력 행/배열은 바꾸지 않는다. 결측은 방향과 무관하게 마지막. */
 function sort(rows,key,direction){
  const list=Array.isArray(rows)?rows.slice():[];
  const sortKey=SORT_KEYS.includes(key)?key:'symbol';
  const sign=direction==='desc'?-1:1;
  list.sort((a,b)=>{
   const left=a&&a[sortKey],right=b&&b[sortKey];
   const leftMissing=isMissing(sortKey,left),rightMissing=isMissing(sortKey,right);
   if(leftMissing&&rightMissing)return compareSymbol(a,b);
   if(leftMissing)return 1;
   if(rightMissing)return -1;
   const compared=sortKey==='symbol'||sortKey==='basis'
    ?(left<right?-1:left>right?1:0)
    :left-right;
   return compared?compared*sign:compareSymbol(a,b);
  });
  return list;
 }

 return {version:MODEL_VERSION,settings,evaluate,sort};
});
