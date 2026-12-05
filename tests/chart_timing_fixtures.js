const assert=require('assert'),{assess}=require('../results/dashboard/chart-timing.js');
const now=Date.parse('2026-09-07T06:00:05Z');
const x={symbol:'126340.KQ',tf:'D',basis:'2026-09-07',now,source:'toss',barAsOf:null,fetchedAt:new Date(now).toISOString(),marketSession:{state:'open'},snapshotEligible:true,enabled:true};
assert.equal(assess(x).judgmentMode,'live-snapshot');
assert.equal(assess(x).realtimeReady,false);
assert.equal(assess({...x,now:now+90001}).judgmentReady,false);
assert.equal(assess({...x,enabled:false}).judgmentReady,false);
assert.equal(assess({...x,lastError:'failed'}).reason,'request-error');
assert.equal(assess({...x,marketSession:{state:'unknown'},confirmed:true}).judgmentReady,false);
assert.equal(assess({...x,marketSession:{state:'closed'},confirmed:true}).judgmentMode,'closed-confirmed');
assert.equal(assess({...x,marketSession:{state:'closed'},confirmed:false}).judgmentReady,false);
assert.equal(assess({...x,snapshotEligible:false}).judgmentReady,false);
assert.equal(assess({...x,marketSession:{state:'break'}}).judgmentMode,'live-snapshot');
assert.equal(assess({...x,historical:true,lastError:'failed'}).judgmentMode,'historical');
const quote={symbol:x.symbol,timestamp:new Date(now).toISOString(),kind:'trade',connection:'subscribed',enabled:true};
assert.equal(assess({...x,quote}).syncReason,'bar-sync-unverified');
assert.equal(assess({...x,quote,barAsOf:quote.timestamp}).realtimeReady,true);
for(const age of [14999,15000]) {
 const timestamp=new Date(now-age).toISOString();
 const actual=assess({...x,quote:{...quote,timestamp},barAsOf:timestamp});
 assert.equal(actual.realtimeReady,age===14999,'체결·봉의 정확한 15초 경계');
 assert.equal(actual.syncReason,age===14999?'aligned':'not-live');
 assert.equal(actual.judgmentMode,'live-snapshot','기존 스냅샷 판단 모드는 변경하지 않음');
}
for(const age of [14999,15000]) {
 const actual=assess({...x,quote:{...quote,timestamp:new Date(now-14999).toISOString()},barAsOf:new Date(now-age).toISOString()});
 assert.equal(actual.realtimeReady,age===14999);
 assert.equal(actual.syncReason,age===14999?'aligned':'bar-sync-unverified');
}
console.log('판단 시각·독립 동기화·14.999초와 15.000초 경계 시험 통과');

// 닫힌 장 상태의 유효성은 봉 주기와 별개다. 자동 갱신이 꺼져도 다음 장을 추정하지 않는다.
for(const tf of ['D','W','M','H4']){
 const boundary=now+3600000;
 const closed={...x,tf,confirmed:true,enabled:false,marketSession:{state:'closed',nextTransitionAt:new Date(boundary).toISOString()}};
 assert.equal(assess({...closed,now:boundary-1}).judgmentMode,'closed-confirmed');
 for(const offset of [0,1,86400000]){
  const expired=assess({...closed,now:boundary+offset});
  assert.equal(expired.reason,'session-expired');assert.equal(expired.judgmentReady,false);
 }
 assert.equal(assess({...closed,now:boundary+1,historical:true}).judgmentMode,'historical','과거 조건 비교에는 현재 장 경계를 적용하지 않음');
}
console.log('같은 봉 주기의 다음 장 경계 직전·동시·이후와 historical 유지 검사 통과');
