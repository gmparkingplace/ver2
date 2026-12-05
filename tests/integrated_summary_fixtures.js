'use strict';
const assert=require('node:assert/strict');
const {build}=require('../results/dashboard/integrated-summary');
const ai={ticker:'AAPL',headline:'수주 전환과 현금 소요 확인',asOf:'2026-11-15T00:00:00Z',verification:{ok:true},
  scenarios:{status:'ready',cases:['bear','base','bull'].map((id,i)=>({id,horizon:'2027-11-15',inputs:{multiple:i+2},computed:{price:10+i*20}}))}};
const technical={code:'wait',label:'돌파 대기'};
let out=build({ticker:'AAPL',technical,ai,formatPrice:n=>'$'+n});
assert.equal(out.status,'combined');
for(const text of ['돌파 대기','수주 전환','하락 $10','기준 $30','상승 $50','미래 배수 3배','별도 대기'])assert(out.text.includes(text),text);
assert.equal(technical.code,'wait','AI로 기술적 신호를 변경하지 않는다');
assert.equal(build({ticker:'SATL',technical,ai}).status,'missing');
assert.equal(build({ticker:'AAPL',technical,ai,historical:true}).status,'historical');
assert.equal(build({ticker:'AAPL',technical,ai:{...ai,verification:{ok:false}}}).status,'unverified');
assert(build({ticker:'AAPL',technical:{code:'sell',label:'매도'},ai}).text.includes('이탈 위험'));
assert(build({ticker:'AAPL',technical,ai:{...ai,scenarios:null}}).text.includes('이전 분석'));
// 같은 차트의 조회 실패로 기술적 판단이 유지돼도 AI 업데이트는 막히지 않는다.
const fs=require('node:fs'),vm=require('node:vm');
const elements=Object.fromEntries(['verdictPanel','verdictLabel','verdictReason','verdictMeta','verdictEvidence','integratedSummary'].map(id=>[id,{textContent:'',dataset:{},hidden:false}]));
const state={symbol:'AAPL',tf:'D',entryFamily:'legacy',entryStrategies:['F'],lowStrategies:['R','H'],autoRef:true};
const obs={f:{candles:[{time:'2026-11-13',close:10,low:9,high:11}]},oi:0};
const context={S:state,document:{getElementById:id=>elements[id]},entryEvaluation:()=>({code:'wait',family:'legacy'}),fmtP:n=>'$'+n,
  setTimeout:()=>0,clearTimeout(){},fetch:()=>Promise.resolve(),IntegratedSummary:{build},
  Verdict:{verdictFor:()=>({code:'wait',label:'돌파 대기',reason:'기술 조건 대기',tone:'neutral'})}};
context.window=context;vm.createContext(context);vm.runInContext(fs.readFileSync(require('node:path').join(__dirname,'../results/dashboard/verdict-panel.js'),'utf8'),context);
context.VerdictPanel.render(obs);context.S.lastErr={kind:'provider'};context.__researchSummary=ai;context.VerdictPanel.render(obs);
assert(elements.integratedSummary.textContent.includes('수주 전환'),'저장 판단 유지 경로에서도 AI 요약 갱신');
context.S.symbol='SATL';context.VerdictPanel.render(obs);
assert(!elements.integratedSummary.textContent.includes('수주 전환'),'다른 종목 AI 요약 차단');
console.log('차트·AI 통합 요약, 과거·종목·인용 격리와 조회 오류 중 갱신 검사 통과');
