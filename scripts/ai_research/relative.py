"""시장·업종 대비 상대 성과. 기존 시세 공급처(Yahoo)를 그대로 사용한다.

가격은 수정주가 종가이며, 상대 성과는 같은 기간의 단순 수익률 차이다.
상관관계를 원인으로 해석하지 않는다.
"""
from datetime import date, datetime, timezone
from hashlib import sha256
import json

from . import contracts as C

SECTOR_ETFS = {
    'technology': 'XLK', 'financial services': 'XLF', 'healthcare': 'XLV',
    'consumer cyclical': 'XLY', 'consumer defensive': 'XLP', 'energy': 'XLE',
    'industrials': 'XLI', 'basic materials': 'XLB', 'communication services': 'XLC',
    'utilities': 'XLU', 'real estate': 'XLRE',
}
LOOKBACKS = (21, 63, 252)
LABELS = {21: '1개월', 63: '3개월', 252: '12개월'}
BENCHMARK = 'SPY'


class PriceError(RuntimeError):
    """가격 자료 수집 실패."""


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


class YahooClient:
    """yfinance를 감싼 최소 인터페이스. 테스트에서는 다른 구현을 주입한다."""

    def history(self, symbol, period='2y'):
        try:
            import yfinance as yf
        except ImportError as exc:
            raise PriceError('yfinance-unavailable') from exc
        try:
            frame = yf.Ticker(symbol).history(period=period, interval='1d', auto_adjust=True)
        except Exception as exc:
            raise PriceError(f'history-failed:{symbol}') from exc
        rows = []
        for index, row in frame.iterrows():
            close = row.get('Close')
            if close is None or close != close:
                continue
            rows.append({'date': index.date().isoformat(), 'close': float(close)})
        if not rows:
            raise PriceError(f'history-empty:{symbol}')
        return rows

    def sector(self, symbol):
        try:
            import yfinance as yf
            info = yf.Ticker(symbol).info or {}
        except Exception:
            return None
        value = info.get('sector')
        return str(value).strip() if value else None


def returns(rows, lookbacks=LOOKBACKS):
    closes = [item['close'] for item in rows]
    result = {}
    for days in lookbacks:
        if len(closes) > days and closes[-days - 1]:
            result[days] = round((closes[-1] / closes[-days - 1] - 1) * 100, 2)
        else:
            result[days] = None
    return result


def _register(store, symbol, rows, fetched_at):
    recent = rows[-253:]
    last = recent[-1]
    payload = json.dumps([{'date': item['date'], 'close': item['close']} for item in recent],
                         sort_keys=True).encode()
    document = C.SourceDocument(
        doc_id=f'yf-{symbol.lower()}-{last["date"]}-{sha256(payload).hexdigest()[:8]}',
        publisher='Yahoo Finance',
        kind='market-price', url=f'https://finance.yahoo.com/quote/{symbol}/history',
        title=f'{symbol} 수정주가 일별 종가', published_at=f"{last['date']}T21:30:00Z",
        fetched_at=fetched_at, content_hash=sha256(payload).hexdigest(),
        license='Yahoo 이용 조건 확인 필요')
    store.add_document(document)
    for item in recent:
        store.add_fact(C.Fact(company=symbol, metric='close', value=item['close'], unit='USD',
                              basis='reported', source_doc_id=document.doc_id,
                              locator=f'Yahoo adjusted close {item["date"]}',
                              period_end=item['date'], scope='market-price'))
    return document


def ingest(store, client, ticker, sector_etf=None, as_of=None):
    ticker = C.ticker(ticker.upper())
    as_of = C.utc(as_of or _now(), 'as_of')
    fetched_at = _now()
    report = {'ticker': ticker, 'as_of': as_of, 'benchmark': BENCHMARK,
              'sector': None, 'sector_etf': None, 'skipped': []}
    try:
        stock = client.history(ticker)
    except PriceError as exc:
        report['skipped'].append(str(exc))
        return report
    _register(store, ticker, stock, fetched_at)
    try:
        benchmark = client.history(BENCHMARK)
        _register(store, BENCHMARK, benchmark, fetched_at)
    except PriceError as exc:
        report['skipped'].append(str(exc))
        benchmark = None

    sector_name = client.sector(ticker)
    etf = sector_etf or SECTOR_ETFS.get((sector_name or '').lower())
    report['sector'] = sector_name
    if etf and etf not in (ticker, BENCHMARK):
        try:
            _register(store, etf, client.history(etf), fetched_at)
            report['sector_etf'] = etf
            store.set_meta(f'sector:{ticker}', etf)
        except PriceError as exc:
            report['skipped'].append(str(exc))
    if not report['sector_etf']:
        report['skipped'].append('sector-unavailable')
    return report


def summary(stock_facts, spy_facts, sector_facts, sector_etf=None):
    result = {'benchmark': BENCHMARK, 'sector_etf': sector_etf, 'excess': {}, 'limitations': []}

    def closes(facts):
        rows = sorted((item for item in facts if item['metric'] == 'close'),
                      key=lambda item: item['period_end'])
        return [{'date': item['period_end'], 'close': item['value']} for item in rows]

    stock = closes(stock_facts)
    spy = closes(spy_facts)
    if not stock or not spy:
        result['limitations'].append('가격 자료가 없어 시장 대비 성과를 계산하지 않았습니다.')
        return result
    stock_returns, spy_returns = returns(stock), returns(spy)
    for days in LOOKBACKS:
        if stock_returns.get(days) is None or spy_returns.get(days) is None:
            continue
        result['excess'][days] = round(stock_returns[days] - spy_returns[days], 2)
    result['stock_returns'] = stock_returns
    result['benchmark_returns'] = spy_returns
    if sector_facts:
        sector = closes(sector_facts)
        sector_returns = returns(sector)
        result['sector_returns'] = sector_returns
        excess = {}
        for days in LOOKBACKS:
            if stock_returns.get(days) is None or sector_returns.get(days) is None:
                continue
            excess[days] = round(stock_returns[days] - sector_returns[days], 2)
        result['sector_excess'] = excess
    else:
        result['limitations'].append('업종 비교 자료가 없어 시장 전체 비교만 제공합니다.')
    return result


def limitation_notes(result):
    notes = list(result.get('limitations') or [])
    if result.get('excess'):
        notes.append('상대 성과는 같은 기간 수익률 차이이며 향후 방향을 보장하지 않습니다.')
    return notes
