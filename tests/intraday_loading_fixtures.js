'use strict';
const assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const mod=require('../results/dashboard/intraday-loading');
assert(mod.describe({status:'collecting',pages:12,rows:2400,bars:20,targetBars:260},true).includes('12페이지'));
assert(mod.describe({status:'unknown'},false).includes('꺼져'));
assert(mod.describe({status:'error'},true).includes('중단'));
(async()=>{
  let release;const timers=new Map();let timerId=0;
  const overlay={hidden:false,dataset:{},append(n){nodes[n.id]=n;}};
  const nodes={chartOverlay:overlay};
  const ctx={S:{symbol:'NVDA',tf:'H4',intraProvider:'auto',autoRef:true,refreshing:true},serverMode:true,API:'/',AbortController,
    intraFrame:()=>null,document:{getElementById:id=>nodes[id],createElement:()=>({setAttribute(){},textContent:''})},
    setTimeout:fn=>{timers.set(++timerId,fn);return timerId;},clearTimeout:id=>timers.delete(id),
    fetch:()=>new Promise(resolve=>release=resolve)};
  ctx.window=ctx;vm.createContext(ctx);vm.runInContext(fs.readFileSync(path.join(__dirname,'../results/dashboard/intraday-loading.js'),'utf8'),ctx);
  ctx.IntradayLoading.begin('NVDA','H4');
  ctx.S.symbol='AAPL';
  release({ok:true,json:async()=>({symbol:'NVDA',timeframe:'H4',status:'collecting',pages:77})});
  await new Promise(r=>setImmediate(r));
  assert(!nodes.intraProgress,'늦은 종목 진행 응답 격리');ctx.IntradayLoading.stop();assert.equal(timers.size,0,'시간제한·진행 타이머 정리');
  ctx.S.symbol='NVDA';ctx.IntradayLoading.begin('NVDA','H4');
  release({ok:true,json:async()=>({symbol:'NVDA',timeframe:'H4',status:'collecting',pages:12,rows:2400,bars:20,targetBars:260})});
  await new Promise(r=>setImmediate(r));assert(nodes.intraProgress.textContent.includes('12페이지'));
  ctx.IntradayLoading.stop();assert.equal(timers.size,0);
  console.log('분봉 수집 진행 표시·자동 꺼짐·늦은 종목 응답 격리·타이머 정리 검사 통과');
})().catch(e=>{console.error(e);process.exitCode=1;});
