"""SEC 수집 계층: XBRL 정규화, 공시 등록, 사건 분류. 네트워크는 호출하지 않는다."""
from pathlib import Path
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import edgar  # noqa: E402
from ai_research import facts as F  # noqa: E402
from ai_research import ingest  # noqa: E402
from ai_research import store as S  # noqa: E402

ACC_10K = '0000320193-25-000079'
ACC_10Q = '0000320193-26-000010'
ACC_8K = '0000320193-26-000003'
ACC_8KA = '0000320193-26-000004'


def entry(value, start, end, accn, filed, form='10-Q', fy=2026, fp='Q1'):
    row = {'val': value, 'end': end, 'accn': accn, 'filed': filed, 'form': form, 'fy': fy, 'fp': fp}
    if start:
        row['start'] = start
    return row


def payload():
    return {'facts': {'us-gaap': {
        'RevenueFromContractWithCustomerExcludingAssessedTax': {'units': {'USD': [
            entry(400, '2025-01-01', '2025-12-31', ACC_10K, '2025-11-01', '10-K', 2025, 'FY'),
            entry(120, '2025-10-01', '2025-12-31', ACC_10Q, '2026-02-01', 2025, 'Q1'),
            entry(120, '2025-10-01', '2025-12-31', ACC_10Q, '2026-02-01', 2025, 'Q1'),
            entry(100, '2025-10-01', '2025-12-31', '0000320193-24-000009', '2025-02-01'),
            entry(999, '2026-01-01', '2026-03-31', ACC_10Q, '2026-06-01', 2026, 'Q2'),
        ]}},
        'CashAndCashEquivalentsAtCarryingValue': {'units': {'USD': [
            {'val': 30, 'end': '2025-12-31', 'accn': ACC_10K, 'filed': '2025-11-01', 'form': '10-K'},
        ]}},
        'OperatingIncomeLoss': {'units': {'USD': [
            entry(50, '2025-10-01', '2025-12-31', ACC_10Q, '2026-02-01', 2025, 'Q1'),
        ]}},
    }}}


DOC_MAP = {ACC_10K: 'sec-' + ACC_10K, ACC_10Q: 'sec-' + ACC_10Q}


def test_extract_keeps_periods_dedupes_and_respects_as_of():
    rows, skipped = F.extract(payload(), DOC_MAP, as_of='2026-03-01')
    revenue = [row for row in rows if row['metric'] == 'revenue']
    assert len(revenue) == 2, '중복·미등록·기준일 이후 공시는 제외한다'
    assert {row['period_start'] for row in revenue} == {'2025-01-01', '2025-10-01'}
    assert skipped['unregistered-accession'] == 1
    assert all(row['source_doc_id'].startswith('sec-') for row in rows)
    assert all(row['basis'] == 'reported' for row in rows)
    cash = [row for row in rows if row['metric'] == 'cash'][0]
    assert cash['period_start'] is None and cash['value'] == 30
    assert cash['currency'] == 'USD'
    assert rows[0]['locator'].startswith('us-gaap:')


def test_extract_skips_unregistered_accessions_entirely():
    rows, _ = F.extract(payload(), {})
    assert rows == []


def test_ticker_and_filing_parsing():
    directory = edgar.parse_tickers({'0': {'cik_str': 320193, 'ticker': 'AAPL', 'title': 'Apple Inc.'}})
    assert directory == {'AAPL': {'cik': '0000320193', 'title': 'Apple Inc.'}}
    recent = {
        'accessionNumber': ['0000320193-25-000079', '0000320193-26-000003', '0000320193-26-000004'],
        'form': ['10-K', '8-K', '8-K/A'],
        'filingDate': ['2025-10-31', '2026-01-10', '2026-01-12'],
        'reportDate': ['2025-09-27', '2026-01-10', ''],
        'acceptanceDateTime': ['2025-10-30T18:06:42.000Z', '2026-01-10T21:00:00.000Z', '2026-01-12T12:00:00.000Z'],
        'primaryDocument': ['aapl-20250927.htm', 'a8k.htm', 'a8ka.htm'],
        'primaryDocDescription': ['10-K', 'Results', 'Amendment'],
        'items': ['', '2.02', '2.02'],
        'isXBRL': [1, 0, 0], 'isInlineXBRL': [1, 0, 0],
    }
    filings = edgar.parse_filings({'filings': {'recent': recent}})
    assert [item['form'] for item in filings] == ['8-K/A', '8-K', '10-K']
    assert filings[0]['items'] == ['2.02']
    assert edgar.filing_url('0000320193', ACC_10K, 'aapl.htm') == (
        'https://www.sec.gov/Archives/edgar/data/320193/000032019325000079/aapl.htm')


def test_filing_url_rejects_bad_input():
    with pytest.raises(edgar.EdgarError):
        edgar.filing_url('0000320193', 'bad', 'x.htm')
    with pytest.raises(edgar.EdgarError):
        edgar.filing_url('0000320193', ACC_10K, '../etc/passwd')
    with pytest.raises(edgar.EdgarError):
        edgar.cik10('abc')


class FakeClient:
    def __init__(self, documents=None):
        self.documents = documents or {}
        self.calls = []

    def tickers(self):
        return {'AAPL': {'cik': '0000320193', 'title': 'Apple Inc.'}}

    def submissions(self, cik):
        return {'filings': {'recent': {
            'accessionNumber': [ACC_10K, ACC_10Q, ACC_8K, ACC_8KA],
            'form': ['10-K', '10-Q', '8-K', '8-K/A'],
            'filingDate': ['2025-10-31', '2026-02-01', '2026-02-10', '2026-02-12'],
            'reportDate': ['2025-09-27', '2025-12-27', '2026-02-10', '2026-02-10'],
            'acceptanceDateTime': ['2025-10-30T18:06:42.000Z', '2026-01-31T20:00:00.000Z',
                                   '2026-02-10T21:00:00.000Z', '2026-02-12T12:00:00.000Z'],
            'primaryDocument': ['aapl-20250927.htm', 'aapl-20251227.htm', 'a8k.htm', 'a8ka.htm'],
            'primaryDocDescription': ['10-K', '10-Q', 'Results', 'Amendment'],
            'items': ['', '', '2.02', '2.02'],
            'isXBRL': [1, 1, 0, 0], 'isInlineXBRL': [1, 1, 0, 0],
        }}}

    def document(self, cik, accession, name):
        self.calls.append((cik, accession, name))
        return self.documents.get(accession, f'<html>{name}</html>'.encode())

    def filing_index(self, cik, accession):
        return {'directory': {'name': accession}}

    def companyfacts(self, cik):
        return payload()


def test_collect_registers_documents_events_and_facts(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        report = ingest.collect(db, FakeClient(), 'AAPL', limit=10,
                                as_of='2026-03-01T00:00:00Z',
                                now='2026-03-02T00:00:00Z')
        assert report['cik'] == '0000320193'
        assert report['documents'] == 4 and report['events'] == 4
        assert report['facts'] >= 2
        snapshot = db.snapshot('AAPL', '2026-03-01T00:00:00Z')
        kinds = {(item['cluster_key'], item['kind']) for item in snapshot['events']}
        assert ('filing-' + ACC_8K, 'financial-check') in kinds
        assert ('filing-' + ACC_8KA, 'financial-check') in kinds
        amendments = [item for item in snapshot['events'] if item['novelty'] == 'correction']
        assert len(amendments) == 1
        assert all(item['published_at'] <= '2026-03-01T00:00:00Z' for item in snapshot['events'])
        assert snapshot['facts'] and all(f['company'] == 'AAPL' for f in snapshot['facts'])
        assert report['coverage']['present']


def test_collect_is_idempotent(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        client = FakeClient()
        ingest.collect(db, client, 'AAPL', limit=10, as_of='2026-03-01T00:00:00Z',
                       now='2026-03-02T00:00:00Z')
        before = db.stats()
        ingest.collect(db, client, 'AAPL', limit=10, as_of='2026-03-01T00:00:00Z',
                       now='2026-03-03T00:00:00Z')
        assert db.stats() == before


def test_collect_metadata_only_hashes_index(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        client = FakeClient()
        report = ingest.collect(db, client, 'AAPL', limit=2, as_of='2026-03-01T00:00:00Z',
                                now='2026-03-02T00:00:00Z', download=False)
        assert report['documents'] == 2
        assert client.calls == []
        doc = db.document(ingest.doc_id(ACC_10Q))
        assert '색인' in doc['title'] and doc['url'].endswith('index.json')


def test_collect_rejects_unknown_ticker(tmp_path):
    with S.ResearchStore(tmp_path / 'e.sqlite') as db:
        with pytest.raises(edgar.EdgarError, match='ticker-not-found'):
            ingest.collect(db, FakeClient(), 'NOPE', limit=2)
