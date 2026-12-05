"""자료 계약 검사: 시각·식별자·근거 요구·상태 전이."""
from datetime import date, datetime, timezone
from pathlib import Path
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402


def doc(**overrides):
    base = dict(doc_id='doc-1', publisher='SEC', kind='filing', url='https://www.sec.gov/a.htm',
                title='10-Q', published_at='2026-05-01T20:30:00+00:00',
                fetched_at='2026-06-01T00:00:00Z', content_hash='a' * 64, license='SEC')
    base.update(overrides)
    return C.SourceDocument(**base)


def fact(**overrides):
    base = dict(company='AAPL', metric='revenue', value=1000, unit='USD', basis='reported',
                source_doc_id='doc-1', locator='us-gaap:Revenues', period_end='2026-03-31')
    base.update(overrides)
    return C.Fact(**base)


def hypothesis(**overrides):
    base = dict(company='AAPL', hypothesis_id='hyp-1', version=1,
                claim='서비스 매출 비중이 높아지면 마진이 개선된다', status='candidate',
                evidence_for=('fact-1',), path=({'step': '서비스 매출 증가', 'status': 'confirmed',
                                                'evidence': ['fact-1'], 'note': ''},),
                assumptions=('신규 고객 유지비가 낮다',), verify_by='2026-11-30',
                invalidation='서비스 매출 성장률이 5% 아래로 둔화', created_at='2026-06-01T00:00:00Z')
    base.update(overrides)
    return C.Hypothesis(**base)


def test_utc_requires_timezone_and_normalizes():
    assert C.utc('2026-05-01T09:30:00+09:00') == '2026-05-01T00:30:00Z'
    with pytest.raises(C.ContractError, match='timezone-required'):
        C.utc('2026-05-01T09:30:00')
    with pytest.raises(C.ContractError):
        C.utc(datetime(2026, 5, 1))  # naive datetime
    assert C.utc(datetime(2026, 5, 1, tzinfo=timezone.utc)) == '2026-05-01T00:00:00Z'


def test_day_rejects_datetime_and_invalid():
    assert C.day('2026-03-31') == '2026-03-31'
    assert C.day(date(2026, 3, 31)) == '2026-03-31'
    with pytest.raises(C.ContractError, match='expects-date'):
        C.day(datetime(2026, 3, 31, tzinfo=timezone.utc))
    with pytest.raises(C.ContractError):
        C.day('2026-02-30')


def test_number_rejects_bool_nan_and_none():
    with pytest.raises(C.ContractError):
        C.number(True)
    with pytest.raises(C.ContractError, match='not-finite'):
        C.number(float('nan'))
    with pytest.raises(C.ContractError):
        C.number(None)


def test_url_rejects_non_http_and_credentials():
    with pytest.raises(C.ContractError):
        C.url('javascript:alert(1)')
    with pytest.raises(C.ContractError, match='credentials-forbidden'):
        C.url('https://user:secret@example.com/a')
    assert C.url('https://data.sec.gov/a.json') == 'https://data.sec.gov/a.json'


def test_document_hash_and_kind_validation():
    with pytest.raises(C.ContractError, match='content-hash-invalid'):
        doc(content_hash='xyz')
    with pytest.raises(C.ContractError, match='kind-unsupported'):
        doc(kind='blog')
    with pytest.raises(C.ContractError, match='timezone-required'):
        doc(published_at='2026-05-01T20:30:00')


def test_fact_id_is_deterministic_and_value_sensitive():
    first = fact()
    assert first.fact_id.startswith('fact-') and len(first.fact_id) == 37
    assert fact().fact_id == first.fact_id
    assert fact(value=1001).fact_id != first.fact_id
    assert fact(basis='guidance').fact_id != first.fact_id
    with pytest.raises(C.ContractError, match='locator-empty'):
        fact(locator='')
    with pytest.raises(C.ContractError, match='period-reversed'):
        fact(period_start='2026-04-01', period_end='2026-03-31')


def test_event_requires_source_and_publication_order():
    base = dict(company='AAPL', kind='cumulative-signal', headline='신규 고객 계약',
                occurred_at='2026-05-20', published_at='2026-05-21T12:00:00Z', novelty='new',
                cluster_key='cluster-1', source_doc_ids=('doc-1',))
    event = C.Event(**base)
    assert event.event_id.startswith('evt-')
    assert C.Event(**base).event_id == event.event_id
    with pytest.raises(C.ContractError, match='source_doc_ids-too-few'):
        C.Event(**{**base, 'source_doc_ids': ()})
    with pytest.raises(C.ContractError, match='novelty-unsupported'):
        C.Event(**{**base, 'novelty': 'rumor'})


def test_hypothesis_requires_evidence_path_and_invalidation():
    item = hypothesis()
    assert item.path[0]['status'] == 'confirmed'
    with pytest.raises(C.ContractError, match='confirmed-step-requires-evidence'):
        hypothesis(path=({'step': 'x', 'status': 'confirmed', 'evidence': [], 'note': ''},))
    with pytest.raises(C.ContractError, match='path-empty'):
        hypothesis(path=())
    with pytest.raises(C.ContractError, match='invalidation-empty'):
        hypothesis(invalidation='')
    with pytest.raises(C.ContractError, match='first-version-cannot-supersede'):
        hypothesis(supersedes='hyp-1')
    with pytest.raises(C.ContractError, match='supersedes-required'):
        hypothesis(version=2)
    with pytest.raises(C.ContractError, match='supersedes-mismatch'):
        hypothesis(version=2, supersedes='hyp-2')
    assert hypothesis(version=2, supersedes='hyp-1').version == 2


def test_hypothesis_transitions():
    assert C.transition('candidate', 'path-checking') == 'path-checking'
    assert C.transition('weakened', 'business-confirmed') == 'business-confirmed'
    with pytest.raises(C.ContractError, match='transition-forbidden'):
        C.transition('refuted', 'candidate')
    with pytest.raises(C.ContractError, match='transition-forbidden'):
        C.transition('candidate', 'durability-checking')


def test_result_requires_limitations_and_citations():
    base = dict(run_id='run-1', headline='해석', summary='요약', paths=('hyp-1',),
                limitations=('공매도 자료 지연',), citations=('fact-1',),
                created_at='2026-06-01T00:00:00Z')
    assert C.Result(**base).limitations == ('공매도 자료 지연',)
    with pytest.raises(C.ContractError, match='limitations-required'):
        C.Result(**{**base, 'limitations': ()})
    with pytest.raises(C.ContractError, match='citations-too-few'):
        C.Result(**{**base, 'citations': ()})
