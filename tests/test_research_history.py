"""분석 이력·이전 분석 대비 변화·검증 기한 검사."""
from datetime import date, timedelta
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import analysis, analysis_history as H  # noqa: E402
from ai_research import contracts as C, store as S  # noqa: E402


def seed(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    db.add_document(C.SourceDocument(
        doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
        title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
        content_hash='a' * 64))
    for start, end in (('2025-01-01', '2025-03-31'), ('2025-04-01', '2025-06-30'),
                       ('2025-07-01', '2025-09-30'), ('2025-10-01', '2025-12-31')):
        db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:Revenues',
                           period_start=start, period_end=end))
    db.add_event(C.Event(company='AAPL', kind='financial-check', headline='10-Q 공시',
                         occurred_at='2026-02-01', published_at='2026-02-01T00:00:00Z',
                         novelty='new', cluster_key='filing-1', source_doc_ids=('sec-a',)))
    # 이후 공개된 새 공시와 수정 수치
    db.add_document(C.SourceDocument(
        doc_id='sec-b', publisher='SEC', kind='filing', url='https://www.sec.gov/b',
        title='10-Q', published_at='2026-03-01T00:00:00Z', fetched_at='2026-03-02T00:00:00Z',
        content_hash='b' * 64))
    db.add_fact(C.Fact(company='AAPL', metric='revenue', value=140, unit='USD',
                       basis='reported', source_doc_id='sec-b', locator='us-gaap:Revenues',
                       period_start='2025-10-01', period_end='2025-12-31'))
    db.add_event(C.Event(company='AAPL', kind='cumulative-signal', headline='신규 계약 공시',
                         occurred_at='2026-03-01', published_at='2026-03-01T00:00:00Z',
                         novelty='new', cluster_key='filing-2', source_doc_ids=('sec-b',)))
    return db


def payload(packet, fact_ids, verify):
    return {'headline': '매출 확인', 'summary': '매출 자료를 확인했습니다.',
            'paths': [{'id': 'path-1', 'claim': '매출 기반이 유지된다', 'evidence_for': fact_ids,
                       'evidence_against': [], 'steps': [{'step': '공시 확인', 'status': 'confirmed',
                                                          'evidence': fact_ids, 'note': ''}],
                       'assumptions': [], 'metrics': ['revenue-ttm'], 'verify_by': verify,
                       'invalidation': '자료가 사라지면 무효', 'note': ''}],
            'limitations': ['시장 기대 없음'], 'citations': fact_ids}


def test_compare_reports_new_events_and_metric_changes(tmp_path):
    with seed(tmp_path) as db:
        result = H.compare(db, 'AAPL', '2026-02-15T00:00:00Z', '2026-04-01T00:00:00Z')
        assert [item['headline'] for item in result['new_events']] == ['신규 계약 공시']
        changed = {item['id']: item for item in result['metric_changes']}
        assert 'revenue-ttm' in changed
        assert changed['revenue-ttm']['previous'] == 400
        assert changed['revenue-ttm']['current'] == 440


def test_compare_rejects_reverse_order(tmp_path):
    with seed(tmp_path) as db:
        try:
            H.compare(db, 'AAPL', '2026-04-01T00:00:00Z', '2026-02-01T00:00:00Z')
        except ValueError as exc:
            assert str(exc) == 'current-before-previous'
        else:
            raise AssertionError('역순 비교는 거부해야 한다')


def test_due_paths_flags_only_passed_dates():
    paths = [{'id': 'hyp-1', 'claim': 'a', 'verify_by': '2026-01-01'},
             {'id': 'hyp-2', 'claim': 'b', 'verify_by': '2099-01-01'}]
    due = H.due_paths(paths, today='2026-06-01')
    assert [item['id'] for item in due] == ['hyp-1']


def test_history_links_previous_run(tmp_path):
    with seed(tmp_path) as db:
        first = analysis.prepare(db, 'AAPL', '2026-02-15T00:00:00Z')['packet']
        ids = [item['fact_id'] for item in first['facts']][:2]
        analysis.import_payload(db, 'AAPL', payload(first, ids,
                                                    (date(2026, 2, 15) + timedelta(days=60)).isoformat()),
                                as_of='2026-02-15T00:00:00Z', created_at='2026-02-16T00:00:00Z')
        second = analysis.prepare(db, 'AAPL', '2026-04-01T00:00:00Z')['packet']
        ids2 = [item['fact_id'] for item in second['facts']][:2]
        report = analysis.import_payload(db, 'AAPL', payload(second, ids2,
                                                             (date(2026, 4, 1) + timedelta(days=60)).isoformat()),
                                         as_of='2026-04-01T00:00:00Z', created_at='2026-04-02T00:00:00Z')
        view = H.history(db, 'AAPL', db.run(report['run_id']), db.result(report['run_id']),
                         [{'id': 'hyp-x', 'claim': 'x', 'verify_by': '2026-01-01'}],
                         today='2026-06-01')
        assert view['run_count'] == 2
        assert view['compare']['new_event_count'] == 1
        assert view['compare']['previous_run_id'] != view['compare']['current_run_id']
        assert [item['id'] for item in view['due_paths']] == ['hyp-x']


def test_history_without_previous_run(tmp_path):
    with seed(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-04-01T00:00:00Z')['packet']
        ids = [item['fact_id'] for item in packet['facts']][:2]
        report = analysis.import_payload(db, 'AAPL', payload(packet, ids, '2026-06-01'),
                                         as_of='2026-04-01T00:00:00Z', created_at='2026-04-02T00:00:00Z')
        view = H.history(db, 'AAPL', db.run(report['run_id']), db.result(report['run_id']), [])
        assert view['run_count'] == 1 and view['compare'] is None
