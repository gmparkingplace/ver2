"""가격대 계산: PSR 배수표와 적자 기업 대체 규칙."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import price_zone  # noqa: E402

SIGNAL = {'available': True, 'price': {'value': 3.0},
          'levels': {'low10': 2.8, 'sma20': 3.1, 'sma60': 3.4, 'high20': 3.6}}
FACTS = [{'metric': 'shares_outstanding', 'value': 20_000_000},
         {'metric': 'equity', 'value': 40_000_000},
         {'metric': 'cash', 'value': 10_000_000}]


def test_loss_maker_uses_psr_table():
    derived = [{'id': 'revenue-ttm', 'value': 60_000_000},
               {'id': 'eps-diluted-ttm', 'value': -0.5},
               {'id': 'free-cash-flow-ttm', 'value': -10_000_000}]
    zone = price_zone.build(SIGNAL, {'metrics': []}, derived, FACTS)
    assert zone['psr']['current'] == 1.0
    assert [row['multiple'] for row in zone['psr']['table']] == [1, 2, 3, 5, 10]
    assert zone['psr']['table'][1]['price'] == 6.0
    assert zone['valuation']['methods'] == ['PSR 1~5배']
    assert zone['valuation']['low'] == 3.0 and zone['valuation']['high'] == 15.0
    assert zone['technical']['low'] <= zone['technical']['high']


def test_profitable_uses_earnings_not_psr_range():
    derived = [{'id': 'revenue-ttm', 'value': 60_000_000},
               {'id': 'eps-diluted-ttm', 'value': 2.0},
               {'id': 'free-cash-flow-ttm', 'value': 20_000_000}]
    zone = price_zone.build(SIGNAL, {'metrics': []}, derived, FACTS)
    assert zone['valuation']['methods'][0].startswith('P/E')
    assert 'PSR 1~5배' not in zone['valuation']['methods']
    assert zone['psr'] is None or zone['psr']['current'] is not None


def test_latest_shares_and_market_price_fallback():
    facts = [
        {'metric': 'shares_outstanding', 'value': 10_000_000, 'period_end': '2024-12-31'},
        {'metric': 'shares_outstanding', 'value': 20_000_000, 'period_end': '2025-12-31'},
    ]
    derived = [{'id': 'revenue-ttm', 'value': 60_000_000}]
    zone = price_zone.build(None, {'price': {'close': 6}, 'metrics': []}, derived, facts)
    assert zone['psr']['current'] == 2
    assert zone['psr']['revenuePerShare'] == 3
    assert zone['technical'] is None


def test_no_revenue_falls_back_to_book_and_cash():
    derived = [{'id': 'eps-diluted-ttm', 'value': -1.0}]
    zone = price_zone.build(SIGNAL, {'metrics': []}, derived, FACTS)
    assert '자본 1~3배' in zone['valuation']['methods'] or '주당 현금' in zone['valuation']['methods']
    assert zone['valuation']['low'] <= zone['valuation']['high']
