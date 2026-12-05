const assert = require('assert');
const { verdictFor } = require('../results/dashboard/verdict.js');

const entry = (code, extra) => Object.assign({ code, label: 'x', reason: '기존 사유', continuation: false }, extra);
const market = (level, extra) => Object.assign({ available: true, applicable: true, level, value: 31, stale: false }, extra);

// 기본 대응: 기존 진입 코드 → 관망·홀드·매수·매도
assert.equal(verdictFor({ entry: entry('candidate') }).code, 'buy');
assert.equal(verdictFor({ entry: entry('candidate', { continuation: true }) }).code, 'hold');
assert.equal(verdictFor({ entry: entry('avoid') }).code, 'sell');
assert.equal(verdictFor({ entry: entry('avoid', { family: 'low' }) }).code, 'wait', '저점 매수는 매도 신호를 내지 않는다');
assert.equal(verdictFor({ entry: entry('wait', { family: 'legacy' }) }).label, '돌파 대기');
assert.equal(verdictFor({ entry: entry('wait') }).code, 'wait');
assert.equal(verdictFor({ entry: entry('chase') }).code, 'wait');
assert.equal(verdictFor({ entry: entry('blocked') }).code, 'blocked');
assert.equal(verdictFor({ entry: null }).code, 'blocked');
assert.equal(verdictFor({ entry: entry('candidate'), historical: true }).code, 'blocked');
assert.equal(verdictFor({ entry: entry('candidate'), lastError: { kind: 'provider' } }).code, 'blocked');

// 확인된 매도 신호는 시장 위험으로 뒤집지 않는다
assert.equal(verdictFor({ entry: entry('avoid'), market: market('high') }).code, 'sell');
// 판단 보류도 그대로 유지
assert.equal(verdictFor({ entry: entry('blocked'), market: market('high') }).code, 'blocked');

// 시장 위험 국면: 매수·홀드만 관망으로 낮춘다
const buyRisk = verdictFor({ entry: entry('candidate'), market: market('high') });
assert.equal(buyRisk.code, 'wait');
assert.equal(buyRisk.detail, '시장 위험');
const holdRisk = verdictFor({ entry: entry('candidate', { continuation: true }), market: market('high') });
assert.equal(holdRisk.code, 'wait');
// 관망은 매수로 올리지 않는다
assert.equal(verdictFor({ entry: entry('wait'), market: market('high') }).code, 'wait');

// 상승 국면은 라벨을 유지하되 사유에만 반영한다
const elevated = verdictFor({ entry: entry('candidate'), market: market('elevated') });
assert.equal(elevated.code, 'buy');
assert(elevated.reason.includes('시장 변동성'));

// 자료 없음·적용 대상 아님·오래된 자료는 기존 판단을 바꾸지 않는다
assert.equal(verdictFor({ entry: entry('candidate'), market: { available: false, applicable: true } }).code, 'buy');
assert.equal(verdictFor({ entry: entry('candidate'), market: market('high', { applicable: false }) }).code, 'buy');
assert.equal(verdictFor({ entry: entry('candidate'), market: market('high', { stale: true }) }).code, 'buy');
assert.equal(verdictFor({ entry: entry('candidate'), market: null }).code, 'buy');

const lowExit={strategy:'F',id:'prior-10-low',operator:'<',observed:67138.0938,reference:67653.07,status:'met'};
const btc=entry('avoid',{selected:['F'],exitEvidence:[lowExit],provisional:true});
const btcVerdict=verdictFor({entry:btc,formatPrice:n=>'$'+n.toLocaleString('en-US',{minimumFractionDigits:2,maximumFractionDigits:2})});
assert.equal(btcVerdict.code,'sell');
assert.equal(btcVerdict.evidenceText,'F 매도 조건: 종가 $67,138.09 < 직전 10봉 저점 $67,653.07 · 진행봉 잠정');
assert(btcVerdict.reason.includes('기대가 깨져')&&btcVerdict.reason.includes('추가 하락 위험'),'관측 사실과 전략의 인과 해석을 함께 설명한다');
assert(btcVerdict.reason.includes('마감 전에 회복하면'),'잠정 신호의 한계를 설명한다');
assert(!btcVerdict.reason.includes('$67,'),'수치는 주 설명이 아닌 보조 근거다');
assert(!btcVerdict.reason.includes('거래량'),'F 이탈에 거래량 조건을 만들어 넣지 않는다');
assert(!verdictFor({entry:btc,historical:true}).reason.includes('67,'));
assert(!verdictFor({entry:btc,lastError:{kind:'provider'}}).reason.includes('67,'));
assert.equal(verdictFor({entry:{...btc,code:'blocked',reason:'원천 확인 필요'}}).reason,'원천 확인 필요');
const both={...btc,selected:['C','F'],exitEvidence:[{...lowExit,strategy:'C'},lowExit],provisional:false};
assert.equal((verdictFor({entry:both}).reason.match(/기대가 깨져/g)||[]).length,1,'공유 조건의 인과 설명을 중복하지 않는다');
assert(verdictFor({entry:both}).evidenceText.startsWith('C/F 매도 조건:'));
assert(!verdictFor({entry:{...btc,selected:['A']}}).evidenceText,'미선택 전략 근거로 설명하지 않는다');
assert(!verdictFor({entry:{...btc,exitEvidence:[{...lowExit,status:'unverified'}]}}).evidenceText,'반올림으로 검증 불가한 값은 단정하지 않는다');
const rsi={strategy:'B',id:'rsi-cross-down-70',observed:69.4,reference:70,previousObserved:72.1,previousReference:70,status:'met'};
assert(verdictFor({entry:entry('avoid',{selected:['B'],exitEvidence:[rsi]})}).evidenceText.includes('72.10에서 69.40'));
assert(verdictFor({entry:entry('avoid',{selected:['B'],exitEvidence:[rsi]})}).reason.includes('상승 속도가 둔화'));
assert(verdictFor({entry:both}).reason.includes('하락을 보장하지는 않아요'));
console.log('종합판단·실제 매도 조건/수치·전략 선택·잠정/과거/오류 격리 검사 통과');

// 실제 패널과 발행기를 가짜 시계·타이머로 검사한다. 네트워크·브라우저는 사용하지 않는다.
{
 const fs=require('node:fs'),vm=require('node:vm');
 const nodes=new Map(),node=id=>{if(!nodes.has(id))nodes.set(id,{dataset:{},textContent:'',hidden:false});return nodes.get(id);};
 let clock=Date.parse('2026-12-02T21:31:00Z'),timerId=0,current;
 const timers=new Map(),posts=[];
 class Clock extends Date{static now(){return clock;}}
 const ctx={Date:Clock,console,S:{symbol:'AAPL',tf:'D',entryFamily:'legacy',entryStrategies:['F'],lowStrategies:['R','H'],entryMode:'all',entryMaxAtr:.5,autoRef:false},
  EntryModel:require('../results/dashboard/entry-model.js'),ChartTiming:require('../results/dashboard/chart-timing.js'),
  Verdict:require('../results/dashboard/verdict.js'),document:{hidden:false,getElementById:node,addEventListener(){}},
  fmtP:String,fmtT:String,fmtClock:String,latestTime:f=>f.candles.at(-1).time,currentObs:()=>current,
  setTimeout:fn=>{timers.set(++timerId,fn);return timerId;},clearTimeout:id=>timers.delete(id),
  fetch:(url,options)=>{posts.push({url,payload:JSON.parse(options.body)});return Promise.resolve({ok:true});}};
 ctx.window=ctx;vm.createContext(ctx);
 vm.runInContext(fs.readFileSync(require.resolve('../results/dashboard/entry-panel.js'),'utf8'),ctx);
 // 비공개 가격 계산은 시험 환경에서만 노출한다. 운영 공개 인터페이스는 바꾸지 않는다.
 const panel=fs.readFileSync(require.resolve('../results/dashboard/verdict-panel.js'),'utf8')
  .replace('  window.SignalPublisher =','  window.__plans = {stopPrice:stopPrice,lowTargets:lowTargets};\n  window.SignalPublisher =');
 vm.runInContext(panel,ctx);
 const dates=Array.from({length:22},(_,i)=>new Date(Date.UTC(2026,10,11+i)).toISOString().slice(0,10));
 const basis=dates[20],future=dates[21];
 const candles=dates.map(time=>({time,open:100,high:110,low:90,close:100,volume:1000}));
 candles[21]={time:future,open:60,high:62,low:50,close:60,volume:999999};
 const state=dates.map(()=>({sigF:'none',sigA:'none',sigB:'none',sigC:'none',atr14:2,don_hi:100,don_lo:90,rsi14:50,vol_ratio:2}));state[20].sigF='entry';state[21].atr14=20;
 const frame={candles,state,lines:{sma20:dates.map(time=>({time,value:99})),sma60:dates.map(time=>({time,value:98}))},
  levels:{atr14:20,sma20:[{time:future,value:500}],sma60:[{time:future,value:600}]},marks:{},source:'yfinance',
  fetchedAt:'2026-12-02T21:31:00Z',lastConfirmedTime:basis,marketSession:{state:'closed',scope:'regular',nextTransitionAt:'2026-12-03T14:30:00Z'}};
 current={f:frame,oi:21,model:{observationAsOf:future}};
 const flush=()=>{const jobs=[...timers.values()];timers.clear();jobs.forEach(fn=>fn());};
 assert.equal(ctx.entryEvaluation(current).basis,basis);
 ctx.VerdictPanel.render(current);assert(node('verdictMeta').textContent.includes('손절 참고 96'),'미확정 저가 50/종가60/ATR20을 섞지 않음');flush();
 assert.equal(posts.length,1);assert(ctx.SignalPublisher.last().startsWith('AAPL|D|'),'기존 공개 서명 형식 유지');const first=posts[0].payload;
 assert.equal(first.verdict.code,'buy');assert.equal(first.price.value,100);assert.equal(first.basis,basis);assert.equal(first.as_of,basis+'T00:00:00Z');
 assert.equal(first.levels.atr14,2);assert.equal(first.levels.sma20,99);assert.equal(first.levels.sma60,98);assert.equal(first.levels.low10,90);assert.equal(first.levels.stopPrice,96);
 const plan=ctx.__plans.lowTargets(current,ctx.entryEvaluation(current));assert(plan);assert.equal(plan.stop,89);assert.equal(plan.rr,10/11);
 const savedPlan=JSON.stringify(plan);frame.candles[21].low=1;frame.candles[21].close=10000;frame.levels.atr14=500;
 assert.equal(JSON.stringify(ctx.__plans.lowTargets(current,ctx.entryEvaluation(current))),savedPlan,'다음 봉 변경은 기준봉 목표·손익비를 바꾸지 않음');
 assert.equal(ctx.__plans.stopPrice(current,{basis:'없는 날짜'}),null,'판정봉이 없으면 관찰봉으로 대체하지 않음');
 // 같은 basis·code라도 실제 근거/자료가 바뀌면 새 장면이다.
 frame.state[20].sigF='exit';const sell=ctx.entryEvaluation(current);ctx.VerdictPanel.render(current);flush();
 assert.equal(posts.length,2);assert.equal(posts[1].payload.verdict.code,'sell');
 assert.equal(posts[1].payload.evidence[0].basis,basis);assert.deepEqual(posts[1].payload.evidence,JSON.parse(JSON.stringify(sell.exitEvidence)));
 frame.state[20].sigF='entry';frame.state[20].atr14=3;
 ctx.VerdictPanel.render(current);assert.equal(timers.size,1);ctx.S.screenerReview={basis};flush();assert.equal(posts.length,2,'예약 후 복기로 이동하면 발행 0');
 delete ctx.S.screenerReview;ctx.VerdictPanel.render(current);ctx.S.selectedAsOf=basis;flush();assert.equal(posts.length,2,'예약 후 일반 과거 봉 선택도 발행 0');
 ctx.S.selectedAsOf=null;ctx.VerdictPanel.render(current);ctx.S.screenerReview={basis};ctx.VerdictPanel.render(current);assert.equal(timers.size,0,'복기 렌더 때 기존 예약 즉시 취소');delete ctx.S.screenerReview;
 ctx.VerdictPanel.render(current);ctx.S.symbol='MSFT';flush();assert.equal(posts.length,2,'예약 후 종목 변경 발행 0');ctx.S.symbol='AAPL';
 ctx.VerdictPanel.render(current);ctx.S.entryMaxAtr=1;flush();assert.equal(posts.length,2,'예약 후 설정 변경 발행 0');ctx.S.entryMaxAtr=.5;
 ctx.VerdictPanel.render(current);frame.candles[20].close=100.25;flush();assert.equal(posts.length,2,'예약 후 같은 프레임 가격 정정 발행 0');frame.candles[20].close=100;
 ctx.VerdictPanel.render(current);clock=Date.parse(frame.marketSession.nextTransitionAt);flush();assert.equal(posts.length,2,'대기 중 다음 장 경계를 넘으면 옛 매수 발행 0');
 assert.equal(ctx.entryEvaluation(current).timingReason,'session-expired');
 ctx.VerdictPanel.render(current);assert.equal(node('verdictPanel').dataset.verdict,'blocked');flush();
 assert.equal(posts.at(-1).payload.verdict.code,'blocked','자동 갱신 꺼짐·같은 일봉 주기에서 오래된 closed로 매수를 새 발행하지 않음');
 ctx.S.lastErr={kind:'provider'};ctx.VerdictPanel.render(current);assert.equal(node('verdictPanel').dataset.verdict,'blocked','만료 후 조회 오류가 있어도 저장 매수 캐시를 복원하지 않음');flush();ctx.S.lastErr=null;
 // 복기의 historical 식별·기존 당시 판정은 현재 장 경계와 분리한다.
 ctx.S.screenerReview={basis};current={...current,oi:20};const past=ctx.entryEvaluation(current);assert.equal(past.code,'historical');assert.equal(past.setupDecision.code,'candidate');
 const count=posts.length;ctx.VerdictPanel.render(current);flush();assert.equal(posts.length,count);
}
console.log('판정봉 가격·ATR·무효화·발행 근거, 지연 발행의 복기·장 경계 격리 검사 통과');
