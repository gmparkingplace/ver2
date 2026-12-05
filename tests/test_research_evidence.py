"""근거 묶음 계산: 4분기 합계·전년 비교·마진·현금흐름·누락 처리."""
from pathlib import Path
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import evidence as E  # noqa: E402
from ai_research import store as S  # noqa: E402


def fact(metric, value, start, end, doc='sec-a', fid=None):
    return {'fact_id': fid or f'fact-{metric}-{end}', 'metric': metric, 'value': value,
            'unit': 'USD', 'period_start': start, 'period_end': end, 'source_doc_id': doc,
            'basis': 'reported', 'locator': 'us-gaap:X', 'company': 'AAPL', 'scope': 'consolidated'}


def quarterly(metric, values, year=2025):
    rows = []
    starts = [f'{year}-01-01', f'{year}-04-01', f'{year}-07-01', f'{year}-10-01']
    ends = [f'{year}-03-31', f'{year}-06-30', f'{year}-09-30', f'{year}-12-31']
    for value, start, end in zip(values, starts, ends):
        rows.append(fact(metric, value, start, end, fid=f'fact-{metric}-{end}'))
    return rows


def test_four_quarter_sum_and_year_over_year():
    prior = quarterly('revenue', [80, 90, 100, 110], year=2024)
    current = quarterly('revenue', [100, 110, 120, 130], year=2025)
    result = E.build(prior + current, [], '2026-02-01T00:00:00Z')
    values = {item['id']: item for item in result['derived']}
    assert values['revenue-ttm']['value'] == 460
    assert values['revenue-ttm']['method'] == 'sum-last-4-quarters'
    assert len(values['revenue-ttm']['sources']) == 4
    assert values['revenue-quarter']['value'] == 130
    assert values['revenue-yoy']['value'] == 18.18
    assert values['revenue-ttm-yoy']['value'] == 21.05


def test_gap_blocks_ttm_and_records_limitation():
    rows = quarterly('revenue', [100, 110, 120, 130])[:2] + quarterly('revenue', [150], year=2025)[:1]
    rows.append(fact('revenue', 200, '2026-01-01', '2026-03-31'))
    result = E.build(rows, [], '2026-06-01T00:00:00Z')
    assert not any(item['id'] == 'revenue-ttm' for item in result['derived'])
    assert any('최근 12개월 매출' in text for text in result['limitations'])


def test_margins_use_ratio_of_sums_not_average():
    current = quarterly('revenue', [100, 100, 100, 100])
    gross = quarterly('gross_profit', [50, 50, 40, 40])
    current += gross
    result = E.build(current, [], '2026-02-01T00:00:00Z')
    values = {item['id']: item for item in result['derived']}
    assert values['gross-margin-ttm']['value'] == 45.0


def test_free_cash_flow_and_missing_capex():
    rows = quarterly('revenue', [100, 100, 100, 100])
    rows += quarterly('operating_cash_flow', [30, 30, 30, 30])
    rows += quarterly('capex', [10, 10, 10, 10])
    result = E.build(rows, [], '2026-02-01T00:00:00Z')
    values = {item['id']: item for item in result['derived']}
    assert values['free-cash-flow-ttm']['value'] == 80
    assert values['free-cash-flow-margin-ttm']['value'] == 20.0
    without = E.build(rows[:4] + rows[4:8], [], '2026-02-01T00:00:00Z')
    assert not any(item['id'] == 'free-cash-flow-ttm' for item in without['derived'])
    assert any('잉여현금흐름' in text for text in without['limitations'])


def test_share_dilution_and_balance_sheet():
    rows = quarterly('shares_diluted', [100, 100, 100, 105], year=2024)
    rows += quarterly('shares_diluted', [110, 112, 114, 116], year=2025)
    rows.append(fact('cash', 500, None, '2025-12-31'))
    rows.append(fact('debt_long_term', 200, None, '2025-12-31'))
    result = E.build(rows, [], '2026-02-01T00:00:00Z')
    values = {item['id']: item for item in result['derived']}
    assert values['shares-diluted-yoy']['value'] == 10.48
    assert values['cash-latest']['value'] == 500
    assert values['debt-latest']['value'] == 200


def test_missing_metrics_are_listed_not_zeroed():
    result = E.build(quarterly('revenue', [100, 100, 100, 100]), [], '2026-02-01T00:00:00Z')
    assert 'net_income' in result['missing']
    assert any('net_income' in text for text in result['limitations'])
    assert all(item['value'] is not None for item in result['derived'])


def test_packet_respects_as_of(tmp_path):
    from ai_research import contracts as C
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        db.add_document(C.SourceDocument(
            doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
            title='10-Q', published_at='2026-05-01T00:00:00Z', fetched_at='2026-05-02T00:00:00Z',
            content_hash='a' * 64))
        for row in quarterly('revenue', [100, 100, 100, 100]):
            db.add_fact(C.Fact(company='AAPL', metric=row['metric'], value=row['value'],
                               unit='USD', basis='reported', source_doc_id='sec-a',
                               locator='us-gaap:Revenues', period_end=row['period_end'],
                               period_start=row['period_start']))
        packet = E.packet(db, 'AAPL', '2026-06-01T00:00:00Z')
        assert packet['company'] == {'ticker': 'AAPL', 'as_of': '2026-06-01T00:00:00Z'}
        assert any(item['id'] == 'revenue-ttm' for item in packet['derived'])
        assert packet['coverage']['limitations']
        assert all(cid for cid in packet['citations'])
        early = E.packet(db, 'AAPL', '2026-04-01T00:00:00Z')
        assert early['facts'] == [] and early['derived'] == []
