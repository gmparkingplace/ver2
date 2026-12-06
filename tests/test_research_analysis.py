"""AI 출력 계약·연결부·분석 실행 검사. 실제 AI·네트워크는 호출하지 않는다."""
from datetime import date, timedelta
from pathlib import Path
import json
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import analysis, contracts as C, providers, store as S, synthesis  # noqa: E402


def build_store(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    db.add_document(C.SourceDocument(
        doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
        title='10-Q', published_at='2025-02-01T00:00:00Z', fetched_at='2025-02-02T00:00:00Z',
        content_hash='a' * 64))
    periods = [('2024-01-01', '2024-03-31'), ('2024-04-01', '2024-06-30'),
               ('2024-07-01', '2024-09-30'), ('2024-10-01', '2024-12-31'),
               ('2025-01-01', '2025-03-31'), ('2025-04-01', '2025-06-30'),
               ('2025-07-01', '2025-09-30'), ('2025-10-01', '2025-12-31')]
    for index, (start, end) in enumerate(periods):
        db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100 + index * 10, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:Revenues',
                           period_start=start, period_end=end))
        db.add_fact(C.Fact(company='AAPL', metric='operating_cash_flow', value=30, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:OCF',
                           period_start=start, period_end=end))
        db.add_fact(C.Fact(company='AAPL', metric='capex', value=10, unit='USD',
                           basis='reported', source_doc_id='sec-a', locator='us-gaap:Capex',
                           period_start=start, period_end=end))
    db.add_fact(C.Fact(company='AAPL', metric='cash', value=500, unit='USD', basis='reported',
                       source_doc_id='sec-a', locator='us-gaap:Cash', period_end='2025-12-31'))
    db.add_event(C.Event(company='AAPL', kind='financial-check', headline='10-Q 공시',
                         occurred_at='2025-02-01', published_at='2025-02-01T00:00:00Z',
                         novelty='new', cluster_key='filing-1', source_doc_ids=('sec-a',)))
    return db


class FakeProvider:
    name = 'fake-model'

    def __init__(self, payload):
        self.payload = payload
        self.messages = None

    def complete(self, messages):
        self.messages = messages
        if isinstance(self.payload, str):
            return self.payload
        return json.dumps(self.payload, ensure_ascii=False)


def valid_payload(packet):
    fact_ids = [item['fact_id'] for item in packet['facts']]
    as_of = date.fromisoformat(packet['as_of'][:10])
    verify = (as_of + timedelta(days=90)).isoformat()
    return {
        'headline': '매출 증가와 현금창출이 함께 확인됨',
        'summary': '최근 4분기 매출과 영업현금흐름이 함께 늘었습니다. 다만 현금흐름 대비 설비투자 부담은 남아 있습니다.',
        'paths': [
            {'id': 'path-1', 'claim': '현금창출이 유지되면 설비투자 여력을 확보한다',
             'evidence_for': fact_ids[:4], 'evidence_against': [], 'status': 'candidate',
             'steps': [{'step': '매출 증가', 'status': 'confirmed',
                        'evidence': fact_ids[:2], 'note': '4분기 연속 증가'},
                       {'step': '영업현금흐름 개선', 'status': 'assumed',
                        'evidence': [], 'note': '추가 분기 확인 필요'}],
             'assumptions': ['설비투자가 같은 수준으로 유지된다'], 'metrics': ['revenue-ttm'],
             'verify_by': verify, 'invalidation': '영업현금흐름이 2분기 연속 감소', 'note': ''},
            {'id': 'path-2', 'claim': '설비투자가 늘면 잉여현금흐름이 줄 수 있다',
             'evidence_for': fact_ids[4:6], 'evidence_against': [],
             'steps': [{'step': '설비투자 확대', 'status': 'assumed', 'evidence': [], 'note': ''}],
             'assumptions': ['매출 성장에 비례해 투자가 늘어난다'], 'metrics': ['free-cash-flow-ttm'],
             'verify_by': verify, 'invalidation': '잉여현금흐름률이 10% 아래로 하락', 'note': ''},
        ],
        'scenarios': {'status': 'insufficient', 'reason': '희석후 주식수와 사업별 평가 근거가 없습니다.', 'cases': []},
        'limitations': ['시장 기대·밸류에이션 자료가 없다'],
        'citations': fact_ids[:4],
    }


def test_prepare_builds_packet_and_prompt(tmp_path):
    with build_store(tmp_path) as db:
        prepared = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')
        assert prepared['packet']['derived']
        assert prepared['messages'][0]['role'] == 'system'
        assert 'allowed_ids' in prepared['messages'][1]['content']


def test_analyze_saves_verified_result(tmp_path):
    with build_store(tmp_path) as db:
        provider = FakeProvider(valid_payload(analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']))
        report = analysis.analyze(db, 'AAPL', provider, as_of='2026-06-01T00:00:00Z',
                                  created_at='2026-06-02T00:00:00Z')
        assert report['verification'] == {'ok': True, 'problems': []}
        assert db.run(report['run_id'])['status'] == 'complete'
        assert len(db.latest_hypotheses('AAPL')) == 2
        result = db.result(report['run_id'])
        assert result['paths'] == [f"hyp-{report['run_id']}-1", f"hyp-{report['run_id']}-2"]
        assert any('한계' in item or '자료' in item for item in result['limitations'])


def test_analyze_rejects_unknown_citation_and_saves_nothing(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        payload['citations'] = ['fact-invented']
        payload['paths'][0]['evidence_for'] = ['fact-invented']
        before = db.stats()
        with pytest.raises(synthesis.SynthesisError, match='not-allowed|required'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z',
                             created_at='2026-06-02T00:00:00Z')
        after = db.stats()
        assert after['results'] == 0 and after['hypotheses'] == 0
        assert after['runs'] == before['runs'] + 1
        failed = [db.run(row[0]) for row in db.db.execute('SELECT run_id FROM runs')]
        assert [item['status'] for item in failed] == ['failed']


def test_confirmed_step_requires_evidence(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        payload['paths'][0]['steps'][0]['evidence'] = []
        with pytest.raises(synthesis.SynthesisError, match='confirmed-without-evidence'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z',
                             created_at='2026-06-02T00:00:00Z')


def test_verify_by_must_be_inside_window(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        payload['paths'][0]['verify_by'] = '2028-01-01'
        with pytest.raises(synthesis.SynthesisError, match='verify-by-out-of-range'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z',
                             created_at='2026-06-02T00:00:00Z')


def test_invented_number_produces_warning(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        payload['summary'] += ' 매출 성장률은 47.3%입니다.'
        report = analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z',
                                  created_at='2026-06-02T00:00:00Z')
        assert any('47.3' in item for item in report['warnings'])
        assert report['verification']['ok'] is True


def test_import_payload_and_export(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        report = analysis.import_payload(db, 'AAPL', payload, as_of='2026-06-01T00:00:00Z',
                                         created_at='2026-06-02T00:00:00Z')
        assert db.result(report['run_id'])['headline'] == payload['headline']
        out = analysis.export(db, 'AAPL', tmp_path / 'out', as_of='2026-06-01T00:00:00Z')
        assert out['packet'].is_file() and out['prompt'].is_file()
        assert 'JSON' in out['prompt'].read_text(encoding='utf-8')


def test_new_generation_requires_scenarios_but_old_import_still_loads(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        del payload['scenarios']
        with pytest.raises(synthesis.SynthesisError, match='scenarios-required'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z')
        assert db.stats()['results'] == 0
        report = analysis.import_payload(db, 'AAPL', payload, as_of='2026-06-01T00:00:00Z')
        assert db.result(report['run_id'])['scenarios']['status'] == 'legacy'


def test_duplicate_run_id_is_refused(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = valid_payload(packet)
        analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z',
                         created_at='2026-06-02T00:00:00Z', run_id='run-fixed')
        with pytest.raises(S.StoreError, match='first-version-exists'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of='2026-06-01T00:00:00Z',
                             created_at='2026-06-02T00:00:00Z', run_id='run-fixed')


def test_provider_http_contract():
    calls = []

    class Response:
        status = 200

        def read(self):
            return json.dumps({'choices': [{'message': {'content': '{"ok":true}'}}]}).encode()

        def __enter__(self):
            return self

        def __exit__(self, *exc):
            return False

    def opener(request, timeout=None):
        calls.append(json.loads(request.data))
        return Response()

    provider = providers.OpenAICompatible('http://127.0.0.1:11434/v1', 'qwen', opener=opener)
    assert provider.complete([{'role': 'user', 'content': 'x'}]) == '{"ok":true}'
    assert calls[0]['response_format'] == {'type': 'json_object'}
    assert calls[0]['model'] == 'qwen'


def test_codex_cli_uses_read_only_output_file(tmp_path):
    calls = []
    fake_codex = tmp_path / 'codex'
    fake_codex.write_text('#!/bin/sh\nexit 0\n')
    fake_codex.chmod(0o755)

    class Done:
        returncode = 0
        stdout = ''
        stderr = ''

    def runner(argv, input=None, text=None, capture_output=None, timeout=None):
        calls.append((argv, input, timeout))
        path = Path(argv[argv.index('-o') + 1])
        path.write_text('{"ok": true}', encoding='utf-8')
        return Done()

    provider = providers.CodexCli(command=str(fake_codex), runner=runner)
    assert provider.complete([{'role': 'user', 'content': 'x'}]) == '{"ok": true}'
    argv, prompt, timeout = calls[0]
    assert Path(argv[0]).name == 'codex' and argv[1] == 'exec'
    assert 'read-only' in argv and '--ephemeral' in argv
    assert '[user]' in prompt and timeout == 900


def test_find_codex_override_and_missing(tmp_path, monkeypatch):
    tool = tmp_path / 'codex'
    tool.write_text('#!/bin/sh\nexit 0\n')
    tool.chmod(0o755)
    monkeypatch.setenv('CHART_CODEX_COMMAND', str(tool))
    assert providers.find_codex() == str(tool)
    monkeypatch.setenv('CHART_CODEX_COMMAND', str(tmp_path / 'missing'))
    assert providers.find_codex() is None


def test_find_codex_searches_user_tool_dirs(tmp_path, monkeypatch):
    tool = tmp_path / '.local' / 'share' / 'pi-node' / 'node-v1' / 'bin' / 'codex'
    tool.parent.mkdir(parents=True)
    tool.write_text('#!/bin/sh\nexit 0\n')
    tool.chmod(0o755)
    monkeypatch.delenv('CHART_CODEX_COMMAND', raising=False)
    monkeypatch.setenv('HOME', str(tmp_path))
    monkeypatch.setenv('PATH', '/nonexistent')
    assert providers.find_codex() == str(tool)


def test_codex_cli_missing_binary(monkeypatch):
    monkeypatch.setenv('CHART_CODEX_COMMAND', '/nonexistent/codex')
    provider = providers.CodexCli()
    try:
        provider.complete([{'role': 'user', 'content': 'x'}])
    except providers.ProviderError as exc:
        assert str(exc) == 'codex-not-installed'
    else:
        raise AssertionError('실행 파일이 없으면 실패해야 한다')


def test_codex_cli_reports_failure(tmp_path):
    fake_codex = tmp_path / 'codex'
    fake_codex.write_text('#!/bin/sh\nexit 0\n')
    fake_codex.chmod(0o755)

    class Failed:
        returncode = 1
        stdout = ''
        stderr = 'not logged in'

    provider = providers.CodexCli(command=str(fake_codex), runner=lambda *a, **k: Failed())
    try:
        provider.complete([{'role': 'user', 'content': 'x'}])
    except providers.ProviderError as exc:
        assert 'codex-failed' in str(exc) and 'not logged in' in str(exc)
    else:
        raise AssertionError('실패를 숨기면 안 된다')


def test_provider_rejects_key_in_config(tmp_path):
    config = tmp_path / 'ai-config.json'
    config.write_text(json.dumps({'external': {'api_key': 'secret'}}))
    with pytest.raises(providers.ProviderError, match='store-key-in-env'):
        providers.load_config(config)


def test_external_provider_requires_env_key(monkeypatch, tmp_path):
    monkeypatch.delenv('OPENAI_API_KEY', raising=False)
    config = {'external': {**providers.DEFAULT_EXTERNAL, 'api_key_env': 'OPENAI_API_KEY'},
              'local': dict(providers.DEFAULT_LOCAL), 'configured': True}
    with pytest.raises(providers.ProviderError, match='api-key-env-missing'):
        providers.for_scope('external', config)
