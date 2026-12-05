"""수집 명령의 외부 호출 없이 경로, 기준 시각, 출력, 자원 정리를 확인한다."""
import importlib
import json
import sqlite3

import pytest


REPORTS = {
    'exhibits': dict(ticker='TEST', documents=2, excerpts=4, skipped=['누락']),
    'market': dict(ticker='TEST', as_of='시점', vix=None, short_interest=None, skipped=['누락']),
    'relative': dict(ticker='TEST', as_of='시점', benchmark='SPY', sector=None,
                     sector_etf=None, skipped=['누락']),
    'ingest': dict(ticker='TEST', name='가상', cik='123', documents=2, events=1, facts=0,
                   coverage=dict(present=[], missing=['매출']), skipped={'이미 저장': 1}),
}
TEXT = {
    'exhibits': 'TEST · 발표 자료 2건 · 문단 4개\n제외: 누락\n',
    'market': 'TEST · 기준 시점\nVIX: 확인하지 못함\n공매도: 확인하지 못함\n제외: 누락\n',
    'relative': 'TEST · 기준 시점\n시장 기준 SPY · 업종 미확인\n제외: 누락\n',
    'ingest': ('TEST (가상) · CIK 123\n기준 시각 2025-01-01T03:00:00Z\n문서 2 · 사건 1 · 수치 0\n'
               '확보 지표: 없음\n누락 지표: 매출\n제외: 이미 저장=1\n'),
}


@pytest.mark.parametrize('command', REPORTS)
@pytest.mark.parametrize('mode', ['text', 'json', 'error'])
def test_offline_collection_cli(command, mode, monkeypatch, tmp_path, capsys):
    cli = importlib.import_module('scripts.research_' + command)
    monkeypatch.setenv('HOME', str(tmp_path))
    monkeypatch.setenv('CHART_RESEARCH_STORE', str(tmp_path / 'fallback.sqlite'))
    monkeypatch.setattr(cli, 'ROOT', tmp_path)
    calls = []
    target = getattr(cli, command)
    has_cache = command != 'relative'
    client_module, client_name = ((cli.edgar, 'EdgarClient') if command in ('exhibits', 'ingest') else
                                  (target, 'Client' if command == 'market' else 'YahooClient'))
    monkeypatch.setattr(client_module, client_name, lambda *paths: paths)

    def collect(database, client, ticker, **opts):
        calls.append((database, client, ticker, opts))
        if mode == 'error':
            raise ValueError('합성 조회 실패')
        return REPORTS[command]

    monkeypatch.setattr(target, 'ingest' if command == 'relative' else 'collect', collect)
    args = ['--ticker', 'TEST']
    if mode != 'error':
        args += ['--as-of', '2025-01-01T12:00:00+09:00', '--store', '~/explicit.sqlite']
        if has_cache:
            args += ['--cache', '~/http']
    if mode == 'error':
        with pytest.raises(ValueError, match='합성 조회 실패'):
            cli.main(args)
    else:
        json_mode = mode == 'json'
        assert cli.main(args + (['--json'] if json_mode else [])) == 0
        assert capsys.readouterr().out == (json.dumps(REPORTS[command], ensure_ascii=False, indent=2) + '\n'
                                            if json_mode else TEXT[command])

    (database, client, ticker, opts), = calls
    assert ticker == 'TEST'
    assert database.path == tmp_path / ('fallback.sqlite' if mode == 'error' else 'explicit.sqlite')
    cache = tmp_path / ('work/ai-research/http-cache' if mode == 'error' else 'http')
    assert client == ((cache,) if has_cache else ())
    if mode != 'error':
        assert opts['as_of'] == '2025-01-01T03:00:00Z'
    elif command == 'ingest':
        assert opts['as_of'].endswith('Z')
    else:
        assert opts['as_of'] is None
    if command == 'exhibits':
        assert opts['limit'] == 3
    if command == 'relative':
        assert opts['sector_etf'] is None
    if command == 'ingest':
        assert opts['limit'] == 12 and opts['download'] is True
        assert opts['forms'] == cli.edgar.DOCUMENT_FORMS
    with pytest.raises(sqlite3.ProgrammingError, match='closed'):
        database.db.execute('SELECT 1')


def test_list_without_store_does_not_create_file(monkeypatch, tmp_path, capsys):
    from scripts import research_sources as cli
    path = tmp_path / 'not-created.sqlite'
    monkeypatch.setenv('CHART_RESEARCH_STORE', str(path))
    assert cli.main(['--list', '--no-store']) == 0
    listed = capsys.readouterr().out
    assert '공급처' in listed and '점검 기록:' not in listed and not path.exists()
    assert cli.main(['--list']) == 0
    assert capsys.readouterr().out == listed + f'\n점검 기록: {path}\n'
    assert path.is_file()


def test_export_failure_has_no_side_effect_files(tmp_path, capsys):
    from scripts import research_analyze as cli
    target = tmp_path / 'export'
    args = ['--ticker', 'TEST', '--as-of', '2025-01-01T12:00:00+09:00',
            '--store', str(tmp_path / 'empty.sqlite'), '--export', str(target)]
    assert cli.main(args) == 1
    captured = capsys.readouterr()
    assert captured.out == ''
    assert captured.err == '분석을 저장하지 않았습니다: no-evidence; 먼저 공시·재무를 수집하세요\n'
    assert not target.exists()
