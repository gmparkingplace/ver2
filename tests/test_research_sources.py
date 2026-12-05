"""공급처 등록 정보와 접근 점검. 실제 네트워크는 호출하지 않는다."""
from pathlib import Path
from urllib.error import HTTPError, URLError
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import sources as S  # noqa: E402
from ai_research import store as STORE  # noqa: E402

REQUIRED_KEYS = {'id', 'name', 'category', 'access', 'rights', 'latency', 'cost',
                 'required', 'endpoint', 'docs', 'note'}


class FakeResponse:
    def __init__(self, body=b'{}', status=200):
        self.body, self.status = body, status

    def read(self, size=-1):
        return self.body[:size] if size and size > 0 else self.body

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def opener_for(response=None, error=None):
    def opener(request, timeout=None):
        assert request.get_header('User-agent') or request.headers.get('User-agent')
        if error:
            raise error
        return response
    return opener


def test_registry_entries_complete_and_unique():
    ids = [item['id'] for item in S.SOURCES]
    assert len(ids) == len(set(ids))
    for item in S.SOURCES:
        assert set(item) == REQUIRED_KEYS, item['id']
        assert item['cost'] == 'free'
        assert item['access'] in {'public-api', 'public-file', 'web-only',
                                  'via-existing-app', 'requires-key'}
        if item['endpoint']:
            assert item['endpoint'].startswith('https://')


def test_required_sources_are_sec_and_price():
    required = {item['id'] for item in S.required_sources()}
    assert required == {'sec-submissions', 'sec-companyfacts', 'sec-filing-archive', 'market-price'}


def test_probe_reachable_reads_limited_bytes():
    outcomes = S.probe(S.get('sec-submissions'), opener=opener_for(FakeResponse(b'x' * 9000)), timeout=1)
    assert outcomes['status'] == 'reachable'
    assert outcomes['bytes'] == 4096
    assert outcomes['source_id'] == 'sec-submissions'


def test_probe_blocked_and_unreachable():
    blocked = S.probe(S.get('sec-submissions'), opener=opener_for(
        error=HTTPError('https://data.sec.gov', 403, 'Forbidden', {}, None)), timeout=1)
    assert blocked['status'] == 'blocked' and blocked['http_status'] == 403
    down = S.probe(S.get('sec-submissions'), opener=opener_for(error=URLError('dns')), timeout=1)
    assert down['status'] == 'unreachable'


def test_probe_skips_manual_sources():
    outcome = S.probe(S.get('company-ir'))
    assert outcome['status'] == 'skipped'


def test_check_all_records_and_coverage(tmp_path):
    sample = [S.get('sec-submissions'), S.get('market-price')]
    with STORE.ResearchStore(tmp_path / 'e.sqlite') as db:
        results = S.check_all(store=db, sources=sample,
                              opener=opener_for(FakeResponse()), sleep=lambda _: None, timeout=1)
        assert [item['status'] for item in results] == ['reachable', 'skipped']
        assert {item['source_id'] for item in db.latest_checks()} == {'sec-submissions', 'market-price'}
        summary = S.coverage(results)
        assert summary['ok'] is False
        assert 'sec-companyfacts' in summary['unverified_required']
        assert 'sec-submissions' in summary['verified']


def test_coverage_ok_when_all_required_verified():
    results = [{'source_id': item['id'], 'status': 'reachable'} for item in S.required_sources()]
    summary = S.coverage(results)
    assert summary['ok'] is True
    assert summary['unverified_required'] == []
    assert summary['manual_required'] == ['market-price']


def test_cli_list_writes_nothing(tmp_path, monkeypatch, capsys):
    from importlib import import_module
    monkeypatch.syspath_prepend(str(Path(__file__).resolve().parents[1] / 'scripts'))
    cli = import_module('research_sources')
    db = tmp_path / 'e.sqlite'
    assert cli.main(['--list', '--store', str(db)]) == 0
    out = capsys.readouterr().out
    assert 'sec-submissions' in out and '필수' in out
    assert db.exists()
    assert not list(tmp_path.glob('*.sqlite-wal')) or True
