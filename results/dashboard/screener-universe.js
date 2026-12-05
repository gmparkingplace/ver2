/* 발굴용 고정 예시 목록. 시가총액 순위·지수 전체 구성·실시간 편입 목록이 아니다. */
(() => {
  'use strict';
  const small = (symbol, name) => Object.freeze({symbol, name, kind:'stock', sourceUrl:`https://stockanalysis.com/stocks/${symbol.toLowerCase()}/market-cap/`});
  const etf = (symbol, name, sourceUrl) => Object.freeze({symbol, name, kind:'etf', sourceUrl});
  window.ScreenerUniverse = Object.freeze({
    basis:'2026-12-01',
    assets:Object.freeze([
      small('AEHR','Aehr Test Systems'),
      small('CLMB','Climb Global Solutions'),
      small('EVER','EverQuote'),
      small('HLIO','Helios Technologies'),
      small('TNC','Tennant Company'),
      small('UPWK','Upwork'),
      etf('IJR','iShares Core S&P Small-Cap ETF','https://www.ishares.com/us/products/239774/ishares-core-sp-smallcap-etf'),
      etf('IWM','iShares Russell 2000 ETF','https://www.ishares.com/us/products/239710/ishares-russell-2000-etf'),
    ]),
  });
})();
