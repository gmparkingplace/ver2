"""화면 요약 API: 근거 지표·최신 분석·없음 상태."""
from datetime import date, timedelta
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import analysis, contracts as C, research_api, store as S  # noqa: E402


def build(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    db.add_document(C.SourceDocument(
        doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
        title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
        content_hash='a' * 64, form='10-Q'))
    for start, end in (('2025-01-01', '2025-03-31'), ('2025-04-01', '2025-06-30'),
                       ('2025-07-01', '2025-09-30'), ('2025-10-01', '2025-12-31')):
        db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:Revenues',
                           period_start=start, period_end=end))
    db.add_event(C.Event(company='AAPL', kind='financial-check', headline='10-Q 공시',
                         occurred_at='2026-02-01', published_at='2026-02-01T00:00:00Z',
                         novelty='new', cluster_key='filing-1', source_doc_ids=('sec-a',)))
    return db


def payload(packet):
    fact_ids = [item['fact_id'] for item in packet['facts']]
    verify = (date.fromisoformat(packet['as_of'][:10]) + timedelta(days=60)).isoformat()
    return {'headline': '매출 기반 확인', 'summary': '최근 12개월 매출 자료를 확인했습니다.',
            'paths': [{'id': 'path-1', 'claim': '매출 자료가 네 분기 연속 존재한다',
                       'evidence_for': fact_ids[:2], 'evidence_against': [],
                       'steps': [{'step': '공시 확인', 'status': 'confirmed',
                                  'evidence': fact_ids[:2], 'note': ''}],
                       'assumptions': [], 'metrics': ['revenue-ttm'], 'verify_by': verify,
                       'invalidation': '자료가 사라지면 무효', 'note': ''}],
            'limitations': ['시장 기대 자료 없음'], 'citations': fact_ids[:2]}


def test_summary_reports_metrics_without_analysis(tmp_path):
    with build(tmp_path) as db:
        data = research_api.summary(db, 'aapl', '2026-03-01T00:00:00Z')
        assert data['available'] is True and data['ticker'] == 'AAPL'
        assert data['coverage'] == {'documents': 1, 'facts': 4, 'events': 1, 'excerpts': 0,
                                     'userExcerpts': 0}
        assert any(item['id'] == 'revenue-ttm' for item in data['metrics'])
        assert data['analysis'] is None
        assert data['filings'][0]['form'] == '10-Q'


def test_summary_includes_latest_verified_analysis(tmp_path):
    with build(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-03-01T00:00:00Z')['packet']
        report = analysis.import_payload(db, 'AAPL', payload(packet),
                                         as_of='2026-03-01T00:00:00Z',
                                         created_at='2026-03-02T00:00:00Z')
        data = research_api.summary(db, 'AAPL', '2026-03-03T00:00:00Z')
        assert data['analysis']['run_id'] == report['run_id']
        assert data['analysis']['verification']['ok'] is True
        path = data['analysis']['paths'][0]
        assert path['verify_by'] > '2026-03-01'
        assert path['steps'][0]['status'] == 'confirmed'
        assert data['analysis']['limitations']


def test_summary_without_evidence(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    try:
        data = research_api.summary(db, 'AAPL', '2026-03-01T00:00:00Z')
        assert data['available'] is False and data['reason'] == 'no-evidence'
        assert data['metrics'] == [] and data['analysis'] is None
    finally:
        db.close()
