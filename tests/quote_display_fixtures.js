'use strict';
const assert=require('node:assert/strict');
const {resolve}=require('../results/dashboard/quote-display-model');
let checks=0;
const equal=(actual,expected,message)=>{assert.deepEqual(actual,expected,message);checks++;};
const now=Date.parse('2026-12-02T01:05:04Z');
const daily={symbol:'AAPL',source:'yfinance',lastConfirmedTime:'2026-12-01',confirmed:false,
  candles:[{time:'2026-11-30',close:98},{time:'2026-12-01',close:100},{time:'2026-12-02',close:103}]};
const quote={symbol:'AAPL',kind:'trade',cached:false,connection:'subscribed',enabled:true,generation:7,
  timestamp:new Date(now).toISOString(),price:102};
const ctx={symbol:'AAPL',tf:'D',selectedAsOf:null,daily,quote,autoRefresh:true,hidden:false,generation:7};
const check=(patch={},q={})=>resolve({...ctx,...patch,quote:{...quote,...q}},now);
for(const age of [0,14999])equal(check({}, {timestamp:new Date(now-age).toISOString()}).kind,'live-trade','15초 미만 체결 허용');
for(const age of [15000,15001,-1,-15000])equal(check({}, {timestamp:new Date(now-age).toISOString()}).kind,'confirmed-daily','만료·미래 체결은 확정 일봉 복귀');
for(const q of [{cached:true},{kind:'quote'},{connection:'connecting'},{connection:'reconnecting'},{enabled:false},
  {symbol:'MSFT'},{generation:8},{timestamp:'잘못된 시각'},{price:0},{price:Infinity},{price:NaN}])
  equal(check({},q).kind,'confirmed-daily','비적격 메시지는 실시간 아님');
for(const patch of [{autoRefresh:false},{hidden:true}])equal(check(patch).kind,'confirmed-daily','중지·숨김은 실시간 아님');
const live=check();equal(live.price,102);equal(live.changePct.toFixed(2),'2.00');equal(live.comparisonClose,100);
equal(live.comparisonTime,'2026-12-01');equal(live.basisTime,quote.timestamp);equal(live.source,'toss');
const fallback=resolve({...ctx,quote:null},now);
equal(fallback.price,100,'오늘 진행봉이 아닌 확정 거래일 종가');equal(fallback.changePct.toFixed(2),'2.04');
equal(fallback.comparisonClose,98);equal(fallback.basisTime,'2026-12-01');equal(fallback.source,'yfinance');
for(const d of [null,{...daily,lastConfirmedTime:null},{...daily,lastConfirmedTime:'2026-11-29'},{...daily,source:'toss'}]) {
 const result=resolve({...ctx,daily:d,quote:{...quote,timestamp:new Date(now-15000).toISOString()}},now);
 equal(result.kind,'unavailable');equal(result.price,null);equal(result.changePct,null);
}
equal(resolve({...ctx,daily:null},now).kind,'unavailable','일봉 없는 실시간 차단');
equal(check({daily:{...daily,lastConfirmedTime:null}}).kind,'unavailable','확정 근거 없는 실시간 차단');
equal(check({daily:{...daily,lastConfirmedTime:'없는 날짜'}}).changePct,null,'실시간 분모를 추측하지 않음');
equal(resolve({...ctx,quote:null,daily:{...daily,source:'toss'}},now).reason.includes('toss-source'),true);
equal(check({currency:'USD'},{currency:'KRW'}).changePct,null,'통화 충돌은 등락률 없음');
equal(check({}, {currency:'USD'}).changePct.toFixed(2),'2.00');
const weekly={source:'yfinance',candles:[{time:'2026-11-16',close:80},{time:'2026-11-23',close:88},{time:'2026-11-30',close:120}]};
for(const tf of ['D','W','M','M5','M15','M30','H1','H2','H4']) {
 const selectedFrame=tf==='D'?daily:weekly;
 equal(check({tf,selectedFrame}).price,102,'최신 체결은 모든 주기에서 동일');
 equal(check({tf,selectedFrame},{kind:'quote'}).price,100,'확정 일봉은 모든 주기에서 동일');
 equal(check({tf,selectedFrame}).changePct.toFixed(2),'2.00');
 equal(check({tf,selectedFrame},{kind:'quote'}).changePct.toFixed(2),'2.04');
}
const past=check({tf:'W',selectedAsOf:'2026-11-23',selectedFrame:weekly});
equal(past.kind,'historical');equal(past.price,88);equal(past.changePct.toFixed(2),'10.00');equal(past.comparisonClose,80);
equal(check({selectedAsOf:'2026-11-29',selectedFrame:daily}).price,null,'없는 선택 시각은 마지막 봉 대체 금지');
equal(check({selectedAsOf:'2026-12-01',selectedFrame:null}).price,null,'선택 주기 조회 중은 일봉 대체 금지');
equal(check({selectedAsOf:'2026-11-30',selectedFrame:daily}).changePct,null,'첫 봉 분모 없음');
const intraday={source:'toss',candles:[{time:100,close:20},{time:200,close:22},{time:300,close:999}]};
equal(check({tf:'M5',selectedAsOf:200,selectedFrame:intraday}).price,22);
equal(check({tf:'M5',selectedAsOf:200,selectedFrame:intraday}).changePct.toFixed(2),'10.00');
equal(check({tf:'M5',selectedAsOf:'200',selectedFrame:intraday}).price,null,'숫자·문자 시각은 변환하지 않음');
equal(check({tf:'M5',selectedAsOf:250,selectedFrame:intraday}).price,null,'직전 봉·미래 봉 대체 없음');
equal(check({daily:null,tf:'M5',selectedAsOf:200,selectedFrame:intraday}).price,22,'과거는 일봉 관문과 독립');
const keys=Object.keys(fallback).sort();
for(const output of [live,past,check({daily:null})])equal(Object.keys(output).sort(),keys,'반환 모양 일정');
const frozen=JSON.stringify({daily,quote,weekly});check();check({selectedAsOf:'2026-11-23',selectedFrame:weekly});
equal(JSON.stringify({daily,quote,weekly}),frozen,'입력 불변');
console.log(`가격 표시 모의 시험 ${checks}개 통과`);
