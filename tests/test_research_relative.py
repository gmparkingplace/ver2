"""상대 성과 계산과 근거 연결. 실제 시세 공급처는 호출하지 않는다."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402
from ai_research import evidence  # noqa: E402
from ai_research import relative  # noqa: E402
from ai_research import store as S  # noqa: E402


def series(days=260, start=100.0, step=1.0):
    from datetime import date, timedelta
    first = date(2025, 11, 1)
    return [{'date': (first + timedelta(days=index)).isoformat(), 'close': start + index * step}
            for index in range(days)]


class FakeClient:
    def __init__(self, stock=None, spy=None, sector=None, sector_name='Technology'):
        self.stock = stock if stock is not None else series(step=2)
        self.spy = spy if spy is not None else series(step=1)
        self.sector_series = sector if sector is not None else series(step=1.5)
        self.sector_name = sector_name
        self.calls = []

    def history(self, symbol, period='1y'):
        self.calls.append(symbol)
        if symbol == 'AAPL':
            return self.stock
        if symbol == 'SPY':
            return self.spy
        return self.sector_series

    def sector(self, symbol):
        return self.sector_name


def test_returns_and_summary():
    stock = series(step=2)
    spy = series(step=1)
    assert relative.returns(stock)[21] > relative.returns(spy)[21]
    result = relative.summary(
        [{'metric': 'close', 'period_end': item['date'], 'value': item['close']} for item in stock],
        [{'metric': 'close', 'period_end': item['date'], 'value': item['close']} for item in spy],
        [])
    assert result['excess'][63] > 0
    assert result['benchmark'] == 'SPY'
    assert '업종 비교' in ' '.join(result['limitations'])


def test_summary_without_prices_is_limited():
    result = relative.summary([], [], [])
    assert result['excess'] == {}
    assert result['limitations']


def test_ingest_registers_series_and_sector(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        report = relative.ingest(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z')
        assert report['sector'] == 'Technology' and report['sector_etf'] == 'XLK'
        assert db.get_meta('sector:AAPL') == 'XLK'
        assert db.snapshot('XLK', '2026-11-14T00:00:00Z')['facts']
        assert db.stats()['facts'] > 700


def test_ingest_without_sector_records_limitation(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        report = relative.ingest(db, FakeClient(sector_name=None), 'AAPL',
                                 as_of='2026-11-14T00:00:00Z')
        assert report['sector_etf'] is None
        assert 'sector-unavailable' in report['skipped']


def test_packet_includes_relative_view(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        db.add_document(C.SourceDocument(
            doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
            title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
            content_hash='a' * 64))
        db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:Revenues',
                           period_end='2025-12-31', period_start='2025-10-01'))
        relative.ingest(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z')
        packet = evidence.packet(db, 'AAPL', '2026-11-14T00:00:00Z')
        view = packet['market']['relative']
        assert view['excess'][63] > 0
        assert view['sector_etf'] == 'XLK'
        assert any('상대 성과' in text for text in packet['coverage']['limitations'])


def test_price_facts_respect_as_of(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        relative.ingest(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z')
        early = db.snapshot('SPY', '2026-11-01T00:00:00Z')
        assert all(item['period_end'] <= '2026-11-01' for item in early['facts'])
        assert early['facts']
