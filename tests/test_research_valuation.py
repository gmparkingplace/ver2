"""가치 지표 계산 검사. 적자·음수 현금흐름·자료 불일치를 0으로 대체하지 않는지 확인."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402
from ai_research import evidence  # noqa: E402
from ai_research import store as S  # noqa: E402
from ai_research import valuation  # noqa: E402


def fact(metric, value, end='2026-09-26', scope='consolidated', fid=None, start=None):
    item = {'fact_id': fid or f'fact-{metric}', 'metric': metric, 'value': value, 'unit': 'USD',
            'period_start': start, 'period_end': end, 'source_doc_id': 'sec-a',
            'basis': 'reported', 'locator': 'x', 'company': 'AAPL', 'scope': scope}
    return item


def derived(**overrides):
    base = {'eps-diluted-ttm': {'id': 'eps-diluted-ttm', 'value': 9.0, 'sources': ['fact-eps']},
            'free-cash-flow-ttm': {'id': 'free-cash-flow-ttm', 'value': 100e9,
                                   'sources': ['fact-fcf']}}
    base.update(overrides)
    return list(base.values())


def price(value=200.0, end='2026-11-13'):
    return [fact('close', value, end=end, scope='market-price', fid='fact-price')]


def business(**overrides):
    rows = [fact('shares_outstanding', 15e9, end='2026-09-26', fid='fact-shares'),
            fact('cash', 50e9, fid='fact-cash'),
            fact('debt_long_term', 80e9, fid='fact-debt'),
            fact('equity', 60e9, fid='fact-equity')]
    rows += overrides.get('extra', [])
    return rows


def test_basic_multiples():
    result = valuation.build(business(), price(), derived())
    values = {item['id']: item['value'] for item in result['metrics']}
    assert values['market-cap'] == 200 * 15e9
    assert values['pe-ttm'] == 22.2
    assert values['earnings-yield-ttm'] == 4.5
    assert values['fcf-yield-ttm'] == round(100e9 / (200 * 15e9) * 100, 2)
    assert values['enterprise-value'] == 200 * 15e9 + 80e9 - 50e9
    assert values['price-to-book'] == round(200 / (60e9 / 15e9), 1)
    assert result['price']['date'] == '2026-11-13'
    assert '배수' in ' '.join(result['limitations'])


def test_negative_eps_skips_pe_with_limitation():
    result = valuation.build(business(), price(), derived(**{
        'eps-diluted-ttm': {'id': 'eps-diluted-ttm', 'value': -1.2, 'sources': ['fact-eps']}}))
    ids = {item['id'] for item in result['metrics']}
    assert 'pe-ttm' not in ids and 'earnings-yield-ttm' not in ids
    assert any('주당이익이 0 이하' in text for text in result['limitations'])


def test_missing_price_returns_no_metrics():
    result = valuation.build(business(), [], derived())
    assert result['metrics'] == [] and result['price'] is None
    assert any('가격 자료' in text for text in result['limitations'])


def test_diluted_shares_fallback_is_marked():
    rows = [fact('shares_diluted', 15.2e9, start='2026-06-28', fid='fact-shares-diluted'),
            fact('cash', 50e9, fid='fact-cash'), fact('debt_long_term', 80e9, fid='fact-debt'),
            fact('equity', 60e9, fid='fact-equity')]
    result = valuation.build(rows, price(), derived())
    assert any('희석주식수' in text for text in result['limitations'])
    assert any('근사' in text for text in result['limitations'])


def test_stale_share_date_is_reported():
    rows = business()
    rows[0] = fact('shares_outstanding', 15e9, end='2025-09-27', fid='fact-shares')
    result = valuation.build(rows, price(), derived())
    assert any('기준일' in text and '근사' in text for text in result['limitations'])


def test_packet_includes_valuation_and_citations(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        db.add_document(C.SourceDocument(
            doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
            title='10-K', published_at='2026-10-30T00:00:00Z', fetched_at='2026-10-31T00:00:00Z',
            content_hash='a' * 64))
        db.add_document(C.SourceDocument(
            doc_id='yf-aapl-2026-11-13', publisher='Yahoo Finance', kind='market-price',
            url='https://finance.yahoo.com/quote/AAPL/history', title='AAPL 종가',
            published_at='2026-11-13T21:30:00Z', fetched_at='2026-11-14T00:00:00Z',
            content_hash='b' * 64))
        for row in (('revenue', 400e9), ('shares_outstanding', 15e9), ('cash', 50e9),
                    ('debt_long_term', 80e9), ('equity', 60e9)):
            db.add_fact(C.Fact(company='AAPL', metric=row[0], value=row[1], unit='USD',
                               basis='reported', source_doc_id='sec-a', locator='x',
                               period_end='2026-09-26'))
        db.add_fact(C.Fact(company='AAPL', metric='close', value=200.0, unit='USD',
                           basis='reported', source_doc_id='yf-aapl-2026-11-13',
                           locator='Yahoo close', period_end='2026-11-13', scope='market-price'))
        packet = evidence.packet(db, 'AAPL', '2026-11-14T00:00:00Z')
        view = packet['market']['valuation']
        assert view['price']['close'] == 200.0
        assert any(item['id'] == 'market-cap' for item in view['metrics'])
        assert any(cid.startswith('fact-') for cid in packet['citations'])
        assert any('가정' in text or '배수' in text for text in packet['coverage']['limitations'])
