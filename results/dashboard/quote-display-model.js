(function(root,factory){if(typeof module==='object'&&module.exports)module.exports=factory();else root.QuoteDisplay=factory();})(typeof self!=='undefined'?self:this,function(){
  'use strict';
  const positive = value => Number.isFinite(value) && value > 0;
  const exact = (a,b) => (typeof a === 'number' || typeof a === 'string') && typeof a === typeof b && a === b;
  const indexOf = (frame,time) => (frame?.candles || []).findIndex(bar => exact(bar.time,time));
  const currencyOf = symbol => /\.(KS|KQ)$/.test(symbol || '') || ['^KS11','^KQ11'].includes(symbol) ? 'KRW' : 'USD';
  function resolve(ctx,now) {
    const x = ctx || {}, daily = x.daily, quote = x.quote;
    const out = {kind:'unavailable',price:null,source:null,basisTime:null,comparisonTime:null,
      comparisonClose:null,changePct:null,title:'가격 자료 확인 중',health:'가격 자료 확인 중',reason:null};
    function finish(kind,frame,index,price,time,source,title,health,comparisonIndex) {
      out.kind=kind;out.price=positive(price)?price:null;out.basisTime=time ?? null;
      out.source=source === 'toss' || source === 'yfinance' ? source : null;
      out.title=title;out.health=health;
      const previous=frame?.candles?.[comparisonIndex];
      if(previous && positive(previous.close)) {
        out.comparisonTime=typeof previous.time === 'string' ? previous.time : null;
        out.comparisonClose=previous.close;
      }
      const currency=x.currency || daily?.currency || currencyOf(x.symbol);
      const sameCurrency=(!frame?.currency || frame.currency===currency) &&
        (kind!=='live-trade' || !quote.currency || quote.currency===currency);
      if(out.price!==null && out.comparisonClose!==null && sameCurrency) {
        const percent=(out.price/out.comparisonClose-1)*100;
        out.changePct=Number.isFinite(percent)?percent:null;
      }
      if(out.price===null)out.reason='선택 봉 가격 확인 불가';
      return out;
    }
    if(x.selectedAsOf != null) {
      const frame=Object.prototype.hasOwnProperty.call(x,'selectedFrame') ? x.selectedFrame :
        x.tf==='D' ? daily : x.tf==='W' ? daily?.weekly : x.tf==='M' ? daily?.monthly : null;
      const index=indexOf(frame,x.selectedAsOf),bar=frame?.candles?.[index];
      return finish('historical',frame,index,bar?.close,x.selectedAsOf,frame?.source,
        '선택 봉 가격 · '+x.selectedAsOf,'과거 선택 봉',index-1);
    }
    if(!daily) {out.reason='일봉 자료 없음';return out;}
    if(daily.symbol && daily.symbol!==x.symbol) {out.reason='같은 종목 일봉 확인 필요';return out;}
    if(daily.lastConfirmedTime == null) {out.reason='확정 일봉 시각 없음';return out;}
    const confirmedIndex=indexOf(daily,daily.lastConfirmedTime);
    const stamp=typeof quote?.timestamp==='string' ? Date.parse(quote.timestamp) : NaN;
    const age=now-stamp;
    const sameGeneration=quote?.generation==null || x.generation==null || quote.generation===x.generation;
    if(quote && quote.symbol===x.symbol && quote.kind==='trade' && quote.cached!==true &&
      quote.connection==='subscribed' && quote.enabled===true && x.autoRefresh===true && !x.hidden &&
      sameGeneration && Number.isFinite(stamp) && Number.isFinite(age) && age>=0 && age<15000 && positive(quote.price)) {
      return finish('live-trade',daily,confirmedIndex,quote.price,quote.timestamp,'toss',
        '토스 체결 · '+quote.timestamp,'실시간 체결 · 토스',confirmedIndex);
    }
    const confirmed=daily.candles?.[confirmedIndex];
    if(daily.source==='yfinance' && confirmed && positive(confirmed.close)) {
      return finish('confirmed-daily',daily,confirmedIndex,confirmed.close,daily.lastConfirmedTime,'yfinance',
        'Yahoo 확정 일봉 종가 · '+daily.lastConfirmedTime+' · 앱 조정계열 기준',
        'Yahoo 확정 일봉 종가 · '+daily.lastConfirmedTime,confirmedIndex-1);
    }
    out.reason=daily.source==='toss' ? 'toss-source · 토스 일봉은 확정 가격 대체 불가' :
      daily.source!=='yfinance' ? '일봉 공급처 확인 필요' : confirmedIndex<0 ? '확정 일봉 시각 불일치' : '확정 일봉 가격 확인 불가';
    return out;
  }
  return {resolve};
});
