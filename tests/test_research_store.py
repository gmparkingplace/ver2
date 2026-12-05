"""근거 저장소: 덮어쓰기 금지·시점 격리·인용 검증·기본 경로 분리."""
from pathlib import Path
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402
from ai_research import store as S  # noqa: E402


def make_store(tmp_path):
    return S.ResearchStore(tmp_path / 'evidence.sqlite')


def add_doc(s, doc_id='doc-1', published='2026-05-01T20:30:00Z', digest='a' * 64,
            kind='filing', publisher='SEC', url='https://www.sec.gov/a.htm'):
    return s.add_document(C.SourceDocument(
        doc_id=doc_id, publisher=publisher, kind=kind, url=url, title='10-Q',
        published_at=published, fetched_at='2026-06-01T00:00:00Z',
        content_hash=digest, license='SEC'))


def add_fact(s, **overrides):
    base = dict(company='AAPL', metric='revenue', value=1000, unit='USD', basis='reported',
                source_doc_id='doc-1', locator='us-gaap:Revenues', period_end='2026-03-31')
    base.update(overrides)
    item = C.Fact(**base)
    return item, s.add_fact(item)


def add_event(s, **overrides):
    base = dict(company='AAPL', kind='cumulative-signal', headline='신규 계약',
                occurred_at='2026-04-20', published_at='2026-04-21T12:00:00Z', novelty='new',
                cluster_key='cluster-1', source_doc_ids=('doc-1',))
    base.update(overrides)
    return s.add_event(C.Event(**base))


def add_hypothesis(s, evidence_for=(), **overrides):
    base = dict(company='AAPL', hypothesis_id='hyp-1', version=1, claim='매출 기반이 넓어진다',
                status='candidate', evidence_for=tuple(evidence_for),
                path=({'step': '계약→매출', 'status': 'assumed', 'evidence': [], 'note': ''},),
                assumptions=('계약이 취소되지 않는다',), verify_by='2026-11-30',
                invalidation='계약 축소 공시', created_at='2026-06-01T00:00:00Z')
    base.update(overrides)
    return s.add_hypothesis(C.Hypothesis(**base))


def test_document_idempotent_and_hash_conflict(tmp_path):
    with make_store(tmp_path) as s:
        assert add_doc(s) == 'added'
        assert add_doc(s) == 'unchanged'
        with pytest.raises(S.StoreError, match='document-hash-conflict'):
            add_doc(s, digest='b' * 64)


def test_fact_requires_existing_source(tmp_path):
    with make_store(tmp_path) as s:
        with pytest.raises(S.StoreError, match='fact-source-missing'):
            add_fact(s)
        add_doc(s)
        item, status = add_fact(s)
        assert status == 'added'
        assert item.fact_id.startswith('fact-')
        assert s.stats()['facts'] == 1
        assert add_fact(s)[1] == 'unchanged'


def test_event_rejects_source_published_after_event(tmp_path):
    with make_store(tmp_path) as s:
        add_doc(s, published='2026-05-02T00:00:00Z')
        with pytest.raises(S.StoreError, match='event-source-after-publication'):
            add_event(s, published_at='2026-05-01T00:00:00Z')
        assert add_event(s, published_at='2026-05-03T00:00:00Z') == 'added'


def test_hypothesis_evidence_and_version_rules(tmp_path):
    with make_store(tmp_path) as s:
        add_doc(s)
        fact, _ = add_fact(s)
        with pytest.raises(S.StoreError, match='hypothesis-evidence-missing'):
            add_hypothesis(s, evidence_for=('fact-999',))
        assert add_hypothesis(s, evidence_for=(fact.fact_id,)) == 'added'
        assert add_hypothesis(s, version=2, supersedes='hyp-1', status='path-checking',
                              created_at='2026-06-02T00:00:00Z',
                              evidence_for=(fact.fact_id,)) == 'added'
        with pytest.raises(S.StoreError, match='hypothesis-first-version-exists'):
            add_hypothesis(s, evidence_for=(fact.fact_id,))
        with pytest.raises(S.StoreError, match='hypothesis-previous-version-missing'):
            add_hypothesis(s, version=4, supersedes='hyp-1', created_at='2026-06-03T00:00:00Z',
                           evidence_for=(fact.fact_id,))


def test_hypothesis_transition_and_time_must_advance(tmp_path):
    with make_store(tmp_path) as s:
        add_doc(s)
        fact, _ = add_fact(s)
        add_hypothesis(s, evidence_for=(fact.fact_id,), status='refuted')
        with pytest.raises(C.ContractError, match='transition-forbidden'):
            add_hypothesis(s, version=2, supersedes='hyp-1', status='candidate',
                           created_at='2026-06-02T00:00:00Z', evidence_for=(fact.fact_id,))
        # 다른 가설 식별자로 시간 역행만 검사한다.
        add_hypothesis(s, hypothesis_id='hyp-2', evidence_for=(fact.fact_id,), status='candidate')
        with pytest.raises(S.StoreError, match='created-at-not-increasing'):
            add_hypothesis(s, hypothesis_id='hyp-2', version=2, supersedes='hyp-2',
                           status='path-checking', created_at='2026-06-01T00:00:00Z',
                           evidence_for=(fact.fact_id,))


def test_snapshot_excludes_future_material(tmp_path):
    with make_store(tmp_path) as s:
        add_doc(s, doc_id='doc-old', published='2026-05-01T00:00:00Z')
        add_doc(s, doc_id='doc-new', published='2026-07-01T00:00:00Z')
        fact, _ = add_fact(s, source_doc_id='doc-old')
        add_fact(s, source_doc_id='doc-new', value=2000)
        add_event(s, source_doc_ids=('doc-old',), published_at='2026-05-02T12:00:00Z')
        add_hypothesis(s, evidence_for=(fact.fact_id,))
        early = s.snapshot('AAPL', '2026-06-01T00:00:00Z')
        assert [f['value'] for f in early['facts']] == [1000]
        assert [e['headline'] for e in early['events']] == ['신규 계약']
        assert len(early['hypotheses']) == 1
        late = s.snapshot('AAPL', '2026-08-01T00:00:00Z')
        assert sorted(f['value'] for f in late['facts']) == [1000, 2000]
        assert s.snapshot('MSFT', '2026-08-01T00:00:00Z')['facts'] == []


def test_result_immutable_and_verification(tmp_path):
    with make_store(tmp_path) as s:
        add_doc(s)
        fact, _ = add_fact(s)
        add_hypothesis(s, evidence_for=(fact.fact_id,))
        run = C.Run(run_id='run-1', company='AAPL', as_of='2026-06-01T00:00:00Z',
                    status='complete', started_at='2026-06-01T00:00:00Z',
                    prompt_version='v1', source_doc_ids=('doc-1',))
        assert s.save_run(run) == 'added'
        result = C.Result(run_id='run-1', headline='해석', summary='요약', paths=('hyp-1',),
                          limitations=('공매도 자료 지연',), citations=(fact.fact_id,),
                          created_at='2026-06-01T00:00:00Z')
        assert s.save_result(result) == 'added'
        assert s.save_result(result) == 'unchanged'
        with pytest.raises(S.StoreError, match='result-immutable'):
            s.save_result(C.Result(**{**result.to_dict(), 'summary': '다른 요약'}))
        assert s.verify_run('run-1') == {'ok': True, 'problems': []}


def test_verify_run_flags_future_citation_and_missing_result(tmp_path):
    with make_store(tmp_path) as s:
        add_doc(s, published='2026-07-01T00:00:00Z')
        fact, _ = add_fact(s)
        add_hypothesis(s, evidence_for=(fact.fact_id,))
        run = C.Run(run_id='run-1', company='AAPL', as_of='2026-06-01T00:00:00Z',
                    status='complete', started_at='2026-06-01T00:00:00Z', prompt_version='v1')
        s.save_run(run)
        assert s.verify_run('run-1')['problems'] == ['result-missing']
        s.save_result(C.Result(run_id='run-1', headline='해석', summary='요약', paths=('hyp-1',),
                               limitations=('자료 지연',), citations=(fact.fact_id,),
                               created_at='2026-06-01T00:00:00Z'))
        problems = s.verify_run('run-1')['problems']
        assert f'citation-after-as-of:{fact.fact_id}' in problems


def test_result_requires_existing_run_and_references(tmp_path):
    with make_store(tmp_path) as s:
        s.save_run(C.Run(run_id='run-1', company='AAPL', as_of='2026-06-01T00:00:00Z',
                         status='complete', started_at='2026-06-01T00:00:00Z', prompt_version='v1'))
        with pytest.raises(S.StoreError, match='result-run-missing'):
            s.save_result(C.Result(run_id='run-404', headline='해석', summary='요약', paths=('hyp-1',),
                                   limitations=('지연',), citations=('fact-1',),
                                   created_at='2026-06-01T00:00:00Z'))
        with pytest.raises(S.StoreError, match='result-reference-missing'):
            s.save_result(C.Result(run_id='run-1', headline='해석', summary='요약', paths=('hyp-1',),
                                   limitations=('지연',), citations=('fact-1',),
                                   created_at='2026-06-01T00:00:00Z'))


def test_run_identity_immutable(tmp_path):
    with make_store(tmp_path) as s:
        run = C.Run(run_id='run-1', company='AAPL', as_of='2026-06-01T00:00:00Z',
                    status='collecting', started_at='2026-06-01T00:00:00Z', prompt_version='v1')
        assert s.save_run(run) == 'added'
        updated = C.Run(**{**run.to_dict(), 'status': 'verifying', 'cost_usd': 0.01})
        assert s.save_run(updated) == 'updated'
        assert s.run('run-1')['status'] == 'verifying'
        with pytest.raises(S.StoreError, match='run-identity-change-forbidden'):
            s.save_run(C.Run(**{**updated.to_dict(), 'as_of': '2026-07-01T00:00:00Z'}))


def test_source_checks_append_and_latest(tmp_path):
    with make_store(tmp_path) as s:
        s.record_source_check('sec-submissions', 'unreachable', 'URLError', checked_at='2026-06-01T00:00:00Z')
        s.record_source_check('sec-submissions', 'reachable', '200 OK', checked_at='2026-06-02T00:00:00Z')
        checks = s.latest_checks()
        assert len(checks) == 1 and checks[0]['status'] == 'reachable'


def test_default_path_is_runtime_not_frozen(monkeypatch, tmp_path):
    monkeypatch.delenv('CHART_RESEARCH_STORE', raising=False)
    path = S.default_path(tmp_path)
    assert path == tmp_path / 'work' / 'ai-research' / 'evidence.sqlite'
    assert 'data' not in path.parts and 'results' not in path.parts
    monkeypatch.setenv('CHART_RESEARCH_STORE', str(tmp_path / 'custom.sqlite'))
    assert S.default_path(tmp_path) == tmp_path / 'custom.sqlite'
