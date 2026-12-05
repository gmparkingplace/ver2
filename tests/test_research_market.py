"""VIX·공매도 수집과 근거 연결. 실제 네트워크는 호출하지 않는다."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402
from ai_research import evidence  # noqa: E402
from ai_research import market  # noqa: E402
from ai_research import store as S  # noqa: E402

VIX_HEADER = 'DATE,OPEN,HIGH,LOW,CLOSE\n'
SI_HEADER = ('accountingYearMonthNumber,symbolCode,issueName,issuerServicesGroupExchangeCode,'
             'marketClassCode,currentShortPositionQuantity,previousShortPositionQuantity,'
             'stockSplitFlag,averageDailyVolumeQuantity,daysToCoverQuantity,revisionFlag,'
             'changePercent,changePreviousNumber,settlementDate\n')


def vix_csv(days=30, start=10.0):
    from datetime import date, timedelta
    rows = [VIX_HEADER]
    first = date(2026, 1, 2)
    for index in range(days):
        day = first + timedelta(days=index)
        rows.append(f"{day.strftime('%m/%d/%Y')},{start},{start},{start},"
                    f"{start + index * 0.1:.2f}\n")
    return ''.join(rows)


def si_csv(symbol='AAPL', settlement='2026-10-30'):
    return SI_HEADER + (f'20261030,{symbol},Apple Inc.,R,NNM,144791472,131591865,,43085075,'
                        f'3.36,,10.03,13199607,{settlement}\n')


class FakeClient:
    def __init__(self, vix=None, short=None):
        self._vix = vix if vix is not None else vix_csv()
        self._short = short if short is not None else si_csv()
        self.asked = []

    def vix_csv(self):
        return self._vix

    def short_interest(self, symbol, settlement):
        self.asked.append((symbol, settlement))
        return self._short if settlement == '2026-10-30' else ''


def test_parse_vix_and_summary():
    rows = market.parse_vix(vix_csv(30))
    assert rows[0] == {'date': '2026-01-02', 'close': 10.0}
    result = market.vix_summary(rows)
    assert result['close'] == 12.9
    assert result['change_20d'] == round((12.9 / rows[-21]['close'] - 1) * 100, 2)
    assert 0 <= result['percentile_1y'] <= 100


def test_parse_short_interest_filters_symbol():
    assert market.parse_short_interest(si_csv('MSFT'), 'AAPL') is None
    row = market.parse_short_interest(si_csv(), 'AAPL')
    assert row['shares'] == 144791472 and row['days_to_cover'] == 3.36
    assert row['settlement'] == '2026-10-30'
    assert market.parse_short_interest('{"error":1}', 'AAPL') is None
    assert market.parse_short_interest('', 'AAPL') is None


def test_collect_registers_documents_and_facts(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        report = market.collect(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z')
        assert report['vix']['close'] > 0
        assert report['short_interest']['settlement'] == '2026-10-30'
        assert report['skipped'] == []
        vix = db.snapshot('VIX', '2026-11-14T00:00:00Z')['facts']
        assert len(vix) == 30 and {item['metric'] for item in vix} == {'vix_close'}
        short = [item for item in db.snapshot('AAPL', '2026-11-14T00:00:00Z')['facts']
                 if item['metric'] in ('short_interest_shares', 'days_to_cover')]
        assert {item['metric'] for item in short} == {'short_interest_shares', 'days_to_cover'}
        document = db.document('finra-si-AAPL-2026-10-30')
        assert document['published_at'] == '2026-11-11T00:00:00Z', '결제일이 아니라 추정 공개일을 쓴다'


def test_short_interest_hidden_before_estimated_publication(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        market.collect(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z')
        early = db.snapshot('AAPL', '2026-11-01T00:00:00Z')
        assert [item for item in early['facts']
                if item['metric'] == 'short_interest_shares'] == []


def test_collect_skips_when_sources_empty(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        report = market.collect(db, FakeClient(vix='DATE,OPEN,HIGH,LOW,CLOSE\n', short=''),
                                'AAPL', as_of='2026-11-14T00:00:00Z')
        assert report['vix'] is None and report['short_interest'] is None
        assert set(report['skipped']) == {'vix-empty', 'short-interest-empty'}


def test_short_interest_candidates_search_backwards():
    candidates = market._settlement_candidates('2026-11-14T00:00:00Z')
    assert candidates[0] <= '2026-11-14'
    assert '2026-10-30' in candidates
    assert candidates == sorted(candidates, reverse=True)


def test_packet_includes_market_and_limitations(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        db.add_document(C.SourceDocument(
            doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
            title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
            content_hash='a' * 64))
        db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:Revenues',
                           period_end='2025-12-31', period_start='2025-10-01'))
        market.collect(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z')
        packet = evidence.packet(db, 'AAPL', '2026-11-14T00:00:00Z')
        assert packet['market']['vix']['close'] > 0
        assert packet['market']['short_interest']['shares'] == 144791472
        assert any('VIX' in text for text in packet['coverage']['limitations'])
        assert any('공매도' in text for text in packet['coverage']['limitations'])
        assert any(cid.startswith('fact-') for cid in packet['citations'])
