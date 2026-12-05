"""발표 자료 문단 추출·저장 검사. 실제 SEC 호출은 하지 않는다."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import analysis, contracts as C  # noqa: E402
from ai_research import edgar, evidence, exhibits  # noqa: E402
from ai_research import store as S  # noqa: E402

HTML = b'''<html><head><style>.x{color:red}</style><script>var a=1;</script></head><body>
<p>Apple today announced results for its fiscal quarter.</p>
<p>Our outlook for the next quarter includes expected revenue growth of 12% and gross margin of 46%, reflecting strong demand from enterprise customers.</p>
<p>We expect operating expenses to increase as we invest in new products, and we anticipate capital expenditures of approximately $3 billion.</p>
<p>Short note.</p>
<p>The company repurchased $25 billion of common stock and paid dividends during the quarter.</p>
</body></html>'''


class FakeClient:
    def __init__(self, items=None, body=HTML):
        self.items = items if items is not None else [
            {'name': 'ex991.htm', 'type': 'EX-99.1'},
            {'name': 'ex101.htm', 'type': 'EX-101.INS'}]
        self.body = body
        self.calls = []

    def filing_index(self, cik, accession):
        return {'directory': {'item': self.items}}

    def document(self, cik, accession, name):
        self.calls.append((cik, accession, name))
        if name == 'ex991.htm':
            return self.body
        raise edgar.EdgarError('unexpected')


def seed(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    db.add_document(C.SourceDocument(
        doc_id='sec-0000320193-26-000003', publisher='SEC EDGAR', kind='filing',
        url='https://www.sec.gov/Archives/edgar/data/320193/000032019326000003/a8k.htm',
        title='8-K', published_at='2026-10-30T20:00:00Z', fetched_at='2026-10-31T00:00:00Z',
        content_hash='a' * 64, accession='0000320193-26-000003', form='8-K'))
    db.add_event(C.Event(company='AAPL', kind='financial-check', headline='8-K 공시',
                         occurred_at='2026-10-30', published_at='2026-10-30T20:00:00Z',
                         novelty='new', cluster_key='filing-1',
                         source_doc_ids=('sec-0000320193-26-000003',)))
    return db


def test_text_and_paragraph_selection():
    text = exhibits.text_from_html(HTML)
    assert 'color:red' not in text and 'var a' not in text
    paragraphs = exhibits.select_paragraphs(text)
    texts = [item['text'] for item in paragraphs]
    assert any('outlook' in item for item in texts)
    assert any('capital expenditures' in item for item in texts)
    assert all(len(item) >= 80 for item in texts)
    assert all(item['locator'].startswith('para:') for item in paragraphs)


def test_collect_registers_release_and_excerpts(tmp_path):
    with seed(tmp_path) as db:
        report = exhibits.collect(db, FakeClient(), 'AAPL', limit=2,
                                  as_of='2026-11-14T00:00:00Z',
                                  now='2026-11-14T00:00:00Z')
        assert report['documents'] == 1 and report['excerpts'] >= 2
        release = db.document('ex99-0000320193-26-000003')
        assert release['kind'] == 'company-release'
        assert release['published_at'] == '2026-10-30T20:00:00Z'
        rows = db.excerpts('AAPL')
        assert rows and all(item['topics'] for item in rows)
        assert any('guidance' in item['topics'] or 'outlook' in item['topics'] for item in rows)


def test_collect_handles_missing_exhibit(tmp_path):
    with seed(tmp_path) as db:
        report = exhibits.collect(db, FakeClient(items=[{'name': 'a.htm', 'type': '8-K'}]),
                                  'AAPL', as_of='2026-11-14T00:00:00Z')
        assert report['excerpts'] == 0
        assert any(item.startswith('no-exhibit') for item in report['skipped'])


def test_packet_and_prompt_include_excerpts(tmp_path):
    with seed(tmp_path) as db:
        db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                           basis='reported', source_doc_id='sec-0000320193-26-000003',
                           locator='x', period_end='2026-09-26', period_start='2026-06-28'))
        exhibits.collect(db, FakeClient(), 'AAPL', as_of='2026-11-14T00:00:00Z',
                         now='2026-11-14T00:00:00Z')
        packet = evidence.packet(db, 'AAPL', '2026-11-14T00:00:00Z')
        assert packet['excerpts']
        assert any(cid.startswith('exc-') for cid in packet['citations'])
        prepared = analysis.prepare(db, 'AAPL', '2026-11-14T00:00:00Z')
        assert 'excerpts' in prepared['messages'][1]['content']


def test_excerpt_requires_existing_document(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    try:
        try:
            db.add_excerpt(C.Excerpt(company='AAPL', doc_id='missing', published_at='2026-01-01T00:00:00Z',
                                     text='x' * 100, locator='para:1'))
        except S.StoreError as exc:
            assert 'excerpt-doc-missing' in str(exc)
        else:
            raise AssertionError('문서 없는 문단은 거부해야 한다')
    finally:
        db.close()
