"""섹터 API 합성 자료 시험. 개인 캐시·DB·공급처·설정에 접근하지 않는다."""
from copy import deepcopy
from datetime import date, datetime, timedelta, timezone
import json
from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import sector_screener as sector

NOW = datetime(2026, 12, 2, 23, tzinfo=timezone.utc)
AS_OF = '2026-12-02'


def observation(code):
    return dict(symbol=code, state='neutral', reason='중립', drawdown=0.0,
                returnShort=0.0, returnMid=0.0, returnLong=0.0,
                relShort=0.0, relMid=0.0, relLong=0.0, aboveMa=False)


def engine_value(request):
    if request['op'] == 'bundle':
        return bundle_value(request, request['sector'], request['groups'])
    codes = request.get('sectorSymbols', [code for code in request['bars'] if code != 'IWM'])
    values = [observation(code) for code in codes]
    for item in values:
        if request['op'] == 'observe':
            groups = request['bundles'].get(item['symbol'])
            item['bundle'] = bundle_value(request, item['symbol'], groups) if groups else None
    result = dict(asOf=request['asOf'], benchmark='IWM', sectors=values)
    if request['op'] == 'observe':
        result['focus'] = []
    return result


def bundle_value(request, code, groups):
    members = [code for group in groups for code in group['symbols']]
    return dict(sector=code, asOf=request['asOf'],
                groups=[dict(name=group['name'], members=len(group['symbols']), evaluated=0,
                             above=0, below=0, insufficient=len(group['symbols']), breadth=None,
                             state='insufficient') for group in groups],
                members=[dict(symbol=code, state='insufficient', aboveMa=None, reason='no-bars') for code in members],
                summary=dict(evaluated=0, above=0, breadth=None, breadthChange=None,
                             pairedEvaluated=0, spread=None, groupsEvaluated=0))


@pytest.fixture
def saved(monkeypatch, tmp_path):
    # 달력만 실제 로컬 XNYS를 쓴다. 시세와 등록 목록은 모두 이 시험의 합성 값이다.
    sessions = sector._sessions(AS_OF)
    value = dict(version=1, benchmark='IWM', sectors=[])
    for code, name in sector.SECTORS.items():
        groups = [dict(name='합성 그룹', members=[dict(symbol=s, name=s, source='https://example.test')
                  for s in ['AEHR', 'PLTR', 'AMD', 'NVDA', 'TSM', 'INTC', 'MU']])] if code == 'XLK' else []
        value['sectors'].append(dict(symbol=code, name=name, groups=groups))
    path = tmp_path / 'catalog.json'
    path.write_text(json.dumps(value), encoding='utf-8')
    monkeypatch.setattr(sector, 'CATALOG', path)
    # 이 시험은 v1 형식·이동 호환을 고정한다. v2 원본 시험은 test_sector_explorer.py가 맡는다.
    monkeypatch.setattr(sector, 'CATALOG_V2', tmp_path / 'missing-v2.json')
    # 사용자의 `.local.json`·환경 변수와 무관하게 v1 파일 경로를 고정한다.
    monkeypatch.setattr(sector.sector_feature, 'enabled', lambda: False)
    real_frames = sector.screener_data.frames
    real_expected = sector.screener_data.expected_date
    monkeypatch.setattr(sector.screener_data, 'expected_date', lambda code, now: AS_OF)
    rows = {}
    for code in ['IWM', *sector.SECTORS, 'AEHR', 'PLTR', 'AMD', 'NVDA', 'TSM', 'INTC', 'MU']:
        bars = [dict(time=day, open=100 + i, high=102 + i, low=99 + i, close=101 + i, volume=1000)
                for i, day in enumerate(sessions)]
        rows[code] = dict(symbol=code, status='ready', expectedDate=AS_OF,
                          frame=dict(symbol=code, source='yfinance', tf='D', candles=bars,
                                     fetchedAt=NOW.isoformat(), state=[], lines={}, marks={}))
    calls = []
    def frames(codes, provider, now):
        calls.append((list(codes), provider, now))
        return dict(rows=[deepcopy(rows[code]) for code in codes], checkedAt=now.isoformat())
    monkeypatch.setattr(sector.screener_data, 'frames', frames)
    return SimpleNamespace(rows=rows, calls=calls, catalog=value, path=path, sessions=sessions,
                           real_frames=real_frames, real_expected=real_expected)


@pytest.fixture
def engine(monkeypatch):
    calls = []
    def run(request):
        calls.append(deepcopy(request))
        return engine_value(request)
    monkeypatch.setattr(sector, '_run', run)
    return calls


def by_symbol(payload, code):
    return next(item for item in payload['sectors'] if item['symbol'] == code)


def row_by_symbol(payload, code):
    return next(item for item in payload['rows'] if item['symbol'] == code)


def test_overview_has_all_etfs_and_only_benchmark_and_ready_etfs(saved, engine):
    payload = sector.snapshot(provider='yfinance', now=NOW)
    assert payload['schema'] == 'sector-screener-v1'
    assert payload['mode'] == 'overview' and payload['asOf'] == AS_OF
    assert payload['benchmark'] == 'IWM' and payload['benchmarkStatus'] == 'ready'
    assert payload['source'] == 'yfinance' and payload['engineStatus'] == 'ready'
    assert len(payload['sectors']) == 11
    assert len(engine) == 1 and engine[0]['op'] == 'sectors'
    assert set(engine[0]['bars']) == {'IWM', *sector.SECTORS}
    assert by_symbol(payload, 'XLK')['memberCount'] == 7
    assert saved.calls[0][1] == 'yfinance'


def test_detail_observe_one_call_and_members_remain_in_denominator(saved, engine):
    saved.rows['PLTR'].update(status='missing', frame=None)
    saved.rows['AMD']['frame']['candles'] = saved.rows['AMD']['frame']['candles'][-10:]
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['mode'] == 'detail' and payload['sector']['memberCount'] == 7
    assert len(payload['assets']) == 7 and len(payload['rows']) == 7
    assert all(item['kind'] == 'stock' for item in payload['assets'])
    assert engine[0]['op'] == 'observe' and len(engine) == 1
    assert engine[0]['bars']['PLTR'] == []
    assert len(engine[0]['bars']['AMD']) == 10
    assert len(engine[0]['bundles']['XLK'][0]['symbols']) == 7
    assert payload['bundle']['groups'][0]['members'] == 7
    assert payload['focus'] is False


def test_short_consecutive_member_window_stays_ready_and_counted(saved, engine):
    saved.rows['AMD']['frame']['candles'] = saved.rows['AMD']['frame']['candles'][-10:]
    payload = sector.snapshot('XLK', now=NOW)
    assert row_by_symbol(payload, 'AMD')['status'] == 'ready'
    assert [bar['time'] for bar in engine[0]['bars']['AMD']] == saved.sessions[-10:]
    assert payload['bundle']['groups'][0]['members'] == 7
    assert payload['sector']['value'] is not None


def test_member_missing_recent_xnys_session_is_calendar_gap(saved, engine):
    missing = saved.sessions[-5]
    saved.rows['AEHR']['frame']['candles'] = [
        bar for bar in saved.rows['AEHR']['frame']['candles'] if bar['time'] != missing]
    payload = sector.snapshot('XLK', now=NOW)
    row = row_by_symbol(payload, 'AEHR')
    assert row['status'] == 'calendar-gap'
    assert row['reason'] == 'missing-trading-sessions'
    assert engine[0]['bars']['AEHR'] == []
    # 한 종목의 달력 누락이 다른 종목의 평가 분모와 섹터 관찰을 지우지 않는다.
    assert payload['sector']['value'] is not None
    assert payload['bundle']['groups'][0]['members'] == 7


def test_member_non_session_bar_is_calendar_gap(saved, engine):
    for index in range(len(saved.sessions) - 1, 0, -1):
        before = date.fromisoformat(saved.sessions[index - 1])
        after = date.fromisoformat(saved.sessions[index])
        if (after - before).days > 1:
            extra = (before + timedelta(days=1)).isoformat()
            break
    else:
        pytest.fail('최근 64거래일 사이에 비거래일이 없음')
    bars = saved.rows['AEHR']['frame']['candles']
    bars.insert(index, dict(bars[0], time=extra))
    payload = sector.snapshot('XLK', now=NOW)
    row = row_by_symbol(payload, 'AEHR')
    assert row['status'] == 'calendar-gap'
    assert row['reason'] == 'missing-trading-sessions'
    assert engine[0]['bars']['AEHR'] == []


@pytest.mark.parametrize('code', ['IWM', 'XLK'])
def test_missing_reference_still_calculates_bundle_without_observe(saved, engine, code):
    saved.rows[code].update(status='missing', reason='no-saved-frame', frame=None)
    payload = sector.snapshot('XLK', now=NOW)
    assert engine[0]['op'] == 'bundle' and len(engine) == 1
    assert set(engine[0]['bars']) == {'AEHR', 'PLTR', 'AMD', 'NVDA', 'TSM', 'INTC', 'MU'}
    assert payload['bundle'] is not None and payload['focus'] is False
    if code == 'IWM':
        assert payload['benchmarkStatus'] == 'missing'


def test_missing_iwm_suppresses_overview_and_never_uses_old_date(saved, engine):
    saved.rows['IWM']['expectedDate'] = '2026-12-01'
    payload = sector.snapshot(now=NOW)
    assert payload['asOf'] == AS_OF
    assert payload['benchmarkStatus'] == 'unconfirmed'
    assert payload['engineStatus'] == 'not-needed' and not engine
    assert all(item['value'] is None for item in payload['sectors'])


def test_future_candles_are_not_passed_or_mutated(saved, engine):
    future = dict(saved.rows['XLK']['frame']['candles'][-1], time='2026-12-03')
    saved.rows['XLK']['frame']['candles'].append(future)
    sector.snapshot('XLK', now=NOW)
    assert engine[0]['bars']['XLK'][-1]['time'] == AS_OF
    assert len(saved.rows['XLK']['frame']['candles']) == 65


@pytest.mark.parametrize('damage,reason', [
    ('source', 'unsupported-source'), ('date', 'expected-date-mismatch'),
    ('negative', 'invalid-ohlcv'), ('zero', 'invalid-ohlcv'), ('nan', 'invalid-ohlcv'),
    ('order', 'invalid-daily-order'), ('format', 'invalid-daily-dates'),
    ('calendar', 'invalid-daily-dates'), ('boolean', 'invalid-ohlcv'),
    ('ohlc', 'invalid-ohlcv'), ('missing', 'invalid-bars'),
])
def test_bad_etf_is_isolated_and_excluded_from_rust(saved, engine, damage, reason):
    row = saved.rows['XLK']
    bars = row['frame']['candles']
    if damage == 'source': row['frame']['source'] = 'toss'
    if damage == 'date': row['expectedDate'] = '2026-12-01'
    if damage == 'negative': bars[-1]['volume'] = -1
    if damage == 'zero': bars[-1]['volume'] = 0
    if damage == 'nan': bars[-1]['close'] = float('nan')
    if damage == 'order': bars[-2], bars[-1] = bars[-1], bars[-2]
    if damage == 'format': bars[-1]['time'] = '2026-12-2'
    if damage == 'calendar': bars[-1]['time'] = '2026-02-30'
    if damage == 'boolean': bars[-1]['open'] = True
    if damage == 'ohlc': bars[-1]['high'] = 1
    if damage == 'missing': del bars[-1]['volume']
    payload = sector.snapshot(now=NOW)
    item = by_symbol(payload, 'XLK')
    assert item['dataStatus'] != 'ready' and item['reason'] == reason
    assert item['value'] is None and by_symbol(payload, 'XLF')['value'] is not None
    assert 'XLK' not in engine[0]['bars']
    json.dumps(payload, allow_nan=False)


def test_shared_missing_session_detected_even_if_etf_and_iwm_match(saved, engine):
    for code in ['IWM', 'XLK']:
        # 65봉에서 같은 과거 거래일을 제거하여 개수는 64개여도 일정이 틀린 자료다.
        older = str(sector.exchange_sessions._calendar('US').previous_session(saved.sessions[0]))[:10]
        bars = saved.rows[code]['frame']['candles']
        bars.insert(0, dict(bars[0], time=older))
        del bars[30]
    payload = sector.snapshot(now=NOW)
    assert payload['benchmarkStatus'] == 'calendar-gap'
    assert by_symbol(payload, 'XLK')['reason'] == 'missing-trading-sessions'
    assert not engine


def test_bad_member_isolated_as_empty_bars_and_serializable_row(saved, engine):
    saved.rows['AEHR']['frame']['candles'][-1]['volume'] = float('nan')
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['rows'][0]['status'] == 'cache-error'
    assert payload['rows'][0]['frame'] is None
    assert engine[0]['bars']['AEHR'] == []
    assert payload['sector']['value'] is not None
    assert payload['bundle']['groups'][0]['members'] == 7
    json.dumps(payload, allow_nan=False)


@pytest.mark.parametrize('status', ['stale', 'unconfirmed', 'unsupported', 'cache-error'])
def test_nonready_etf_excluded_without_old_day_fallback(saved, engine, status):
    saved.rows['XLK'].update(status=status, reason='saved-frame-behind')
    payload = sector.snapshot(now=NOW)
    assert payload['asOf'] == AS_OF
    assert by_symbol(payload, 'XLK')['dataStatus'] == status
    assert by_symbol(payload, 'XLK')['value'] is None
    assert 'XLK' not in engine[0]['bars']


def test_short_window_is_distinct_from_gap(saved, engine):
    saved.rows['XLK']['frame']['candles'] = saved.rows['XLK']['frame']['candles'][1:]
    payload = sector.snapshot(now=NOW)
    assert by_symbol(payload, 'XLK')['reason'] == 'window-short'
    assert by_symbol(payload, 'XLK')['dataStatus'] == 'insufficient'


def test_calendar_failure_has_null_asof_and_no_engine(saved, engine, monkeypatch):
    monkeypatch.setattr(sector, '_sessions', lambda day: (_ for _ in ()).throw(ValueError()))
    payload = sector.snapshot(now=NOW)
    assert payload['asOf'] is None and payload['benchmarkStatus'] == 'calendar'
    assert not engine


def test_same_day_new_saved_bars_are_read_without_result_cache(saved, engine):
    saved.rows['AEHR'].update(status='missing', frame=None)
    sector.snapshot('XLK', now=NOW)
    saved.rows['AEHR'] = deepcopy(saved.rows['PLTR'])
    saved.rows['AEHR']['symbol'] = 'AEHR'
    saved.rows['AEHR']['frame']['symbol'] = 'AEHR'
    sector.snapshot('XLK', now=NOW)
    assert engine[0]['bars']['AEHR'] == [] and len(engine[1]['bars']['AEHR']) == 64
    assert len(saved.calls) == 2


def test_unconfigured_groups_are_distinct_and_only_observe_etf(saved, engine):
    payload = sector.snapshot('XLF', now=NOW)
    assert payload['groups'] == [] and payload['bundle'] is None and payload['assets'] == []
    assert set(engine[0]['bars']) == {'IWM', 'XLF'}
    assert payload['rows'] == []


def test_invalid_group_config_isolated_from_other_etfs(saved, engine):
    saved.catalog['sectors'][0]['groups'][0]['members'].append(dict(symbol='IWM', name='금지'))
    saved.path.write_text(json.dumps(saved.catalog), encoding='utf-8')
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['groupStatus'] == 'invalid-sector-groups'
    assert payload['groups'] == [] and payload['bundle'] is None
    assert payload['sector']['value'] is not None
    assert len(sector.snapshot(now=NOW)['sectors']) == 11


@pytest.mark.parametrize('status', ['unavailable', 'error'])
def test_engine_failure_is_explicit_without_python_fallback(saved, monkeypatch, status):
    def fail(request): raise sector.EngineError(status, 'engine-execution-failed')
    monkeypatch.setattr(sector, '_run', fail)
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['engineStatus'] == status and payload['bundle'] is None
    assert payload['sector']['value'] is None and payload['focus'] is False


class Handler:
    def __init__(self, path, command='GET'):
        self.path, self.command = path, command
    def _send_json(self, status, payload, headers):
        self.sent = status, payload, headers


@pytest.mark.parametrize('query', ['sector=xlk', 'sector=BAD', 'sector=XLK&sector=XLF',
    'sector=XLK&asOf=2026-12-01', 'sector=XLK&symbol=AMD', 'engine=/tmp/run', 'sector=',
    'sector=%58LK', 'sector=XLK&', 'x=' + 'a' * 4096])
def test_query_only_allows_fixed_sector(saved, monkeypatch, query):
    monkeypatch.setattr(sector, 'snapshot', lambda *a, **k: pytest.fail('잘못된 질의 계산 금지'))
    handler = Handler('/api/sector-screener?' + query)
    assert sector.handle(handler, lambda tf: pytest.fail('잘못된 질의 설정 접근 금지'))
    assert handler.sent[0] == 400
    assert ('Cache-Control', 'no-store') in handler.sent[2]


def test_get_passes_daily_provider_choice_and_preserves_contract(saved, engine):
    handler = Handler('/api/sector-screener?sector=XLK')
    calls = []
    def provider(tf):
        calls.append(tf)
        return 'toss'
    sector.handle(handler, provider)
    assert handler.sent[0] == 200 and calls == ['D']
    assert saved.calls[0][1] == 'toss'


def test_handler_does_not_accept_post_and_other_routes_untouched(saved):
    handler = Handler('/api/sector-screener', command='POST')
    sector.handle(handler, lambda tf: pytest.fail('POST 설정 확인 금지'))
    assert handler.sent[0] == 405
    assert sector.handle(Handler('/api/lookup'), lambda tf: None) is False


@pytest.fixture
def runner(monkeypatch, tmp_path):
    path = tmp_path / 'work' / 'sector-engine' / 'chart-sector'
    path.parent.mkdir(parents=True)
    path.write_bytes(b'test engine')
    monkeypatch.setattr(sector, 'ENGINE', path)
    sector._CALLS.clear()
    calls = []
    def run(args, **kwargs):
        calls.append((args, kwargs))
        request = json.loads(kwargs['input'])
        response = dict(ok=True, value=engine_value(request))
        kwargs['stdout'].write(json.dumps(response).encode() + b'\n')
        return SimpleNamespace(returncode=0)
    monkeypatch.setattr(sector.subprocess, 'run', run)
    return calls


def request_fixture(saved):
    return dict(op='sectors', asOf=AS_OF, benchmark='IWM',
                bars={code: saved.rows[code]['frame']['candles'] for code in ['IWM', 'XLK']})


def test_fixed_executable_shell_false_timeout_single_jsonl(saved, runner):
    value = sector._run(request_fixture(saved))
    assert value['sectors'][0]['symbol'] == 'XLK'
    args, kwargs = runner[0]
    assert args == [str(sector.ENGINE)] and kwargs['shell'] is False and kwargs['timeout'] == 3
    assert kwargs['cwd'] == str(sector.ROOT) and kwargs['stderr'] == subprocess.DEVNULL
    assert len(kwargs['input'].splitlines()) == 1 and kwargs['input'].endswith(b'\n')


def test_input_size_and_missing_install_do_not_launch(saved, runner, monkeypatch):
    monkeypatch.setattr(sector, 'MAX_INPUT', 4)
    with pytest.raises(sector.EngineError) as error:
        sector._run(request_fixture(saved))
    assert error.value.reason == 'engine-input-too-large' and not runner
    monkeypatch.setattr(sector, 'MAX_INPUT', 2 * 1024 * 1024)
    monkeypatch.setattr(sector, 'ENGINE', sector.ENGINE.parent / 'missing')
    with pytest.raises(sector.EngineError) as error:
        sector._run(request_fixture(saved))
    assert error.value.status == 'unavailable' and not runner


@pytest.mark.parametrize('response', [b'', b'{}\n{}\n', b'{"ok":false,"error":"secret"}\n',
    b'{"ok":true,"value":null}\n', b'{"ok":true,"ok":true,"value":{}}\n',
    b'{"ok":true,"value":{"asOf":"2026-12-02","benchmark":"IWM","sectors":[]}}\n'])
def test_malformed_output_rejected_and_lock_released(saved, runner, monkeypatch, response):
    original = sector.subprocess.run
    def bad(args, **kwargs):
        kwargs['stdout'].write(response)
        return SimpleNamespace(returncode=0)
    monkeypatch.setattr(sector.subprocess, 'run', bad)
    with pytest.raises(sector.EngineError): sector._run(request_fixture(saved))
    monkeypatch.setattr(sector.subprocess, 'run', original)
    assert sector._run(request_fixture(saved))['asOf'] == AS_OF


@pytest.mark.parametrize('failure', ['timeout', 'exit', 'missing', 'oversize'])
def test_process_errors_are_bounded_and_redacted(saved, runner, monkeypatch, failure):
    def bad(args, **kwargs):
        if failure == 'timeout': raise subprocess.TimeoutExpired(args, 3, stderr=b'secret')
        if failure == 'missing': raise OSError('secret')
        if failure == 'oversize': kwargs['stdout'].write(b'x' * (sector.MAX_OUTPUT + 1))
        return SimpleNamespace(returncode=3 if failure == 'exit' else 0)
    monkeypatch.setattr(sector.subprocess, 'run', bad)
    with pytest.raises(sector.EngineError) as error: sector._run(request_fixture(saved))
    assert error.value.reason == 'engine-execution-failed'


def test_rate_limit_and_active_execution_limit(saved, runner):
    assert sector._EXECUTION.acquire(blocking=False)
    try:
        with pytest.raises(sector.RequestError) as error: sector._run(request_fixture(saved))
        assert error.value.status == 429 and not runner
    finally:
        sector._EXECUTION.release()
    for _ in range(30): sector._run(request_fixture(saved))
    with pytest.raises(sector.RequestError) as error: sector._run(request_fixture(saved))
    assert error.value.status == 429 and len(runner) == 30


def test_observe_and_bundle_response_validation(saved):
    groups = [dict(name='합성', symbols=['AEHR', 'PLTR', 'AMD'])]
    request = dict(op='observe', asOf=AS_OF, benchmark='IWM', sectorSymbols=['XLK'],
                   bars={}, bundles={'XLK': groups})
    value = engine_value(request)
    assert sector._validate(value, request) == value
    value['sectors'][0]['bundle']['groups'][0]['members'] = 2
    with pytest.raises(ValueError): sector._validate(value, request)
    value = engine_value(request)
    value['focus'] = ['XLF']
    with pytest.raises(ValueError): sector._validate(value, request)
    value = engine_value(request)
    value['sectors'][0]['relShort'] = float('nan')
    with pytest.raises(ValueError): sector._validate(value, request)


def test_installed_engine_synthetic_full_execution(saved):
    if not sector.ENGINE.is_file():
        pytest.skip('설치 실행기가 아직 준비되지 않음')
    sector._CALLS.clear()
    overview = sector.snapshot(now=NOW)
    assert overview['engineStatus'] == 'ready'
    assert all(item['value']['state'] != 'insufficient' for item in overview['sectors'])
    detail = sector.snapshot('XLK', now=NOW)
    assert detail['engineStatus'] == 'ready' and detail['bundle']['summary']['evaluated'] == 7
    saved.rows['IWM'].update(status='missing', frame=None)
    for code in ['AEHR', 'PLTR', 'AMD', 'NVDA', 'TSM']:
        saved.rows[code].update(status='missing', frame=None)
    partial = sector.snapshot('XLK', now=NOW)
    assert partial['engineStatus'] == 'ready' and partial['bundle']['summary']['evaluated'] == 2
    assert partial['bundle']['summary']['breadth'] is None
    assert partial['bundle']['groups'][0]['members'] == 7
    assert partial['bundle']['groups'][0]['insufficient'] == 5
    assert partial['focus'] is False


def _sessions(count, end=AS_OF):
    calendar = sector.exchange_sessions._calendar('US')
    start = (date.fromisoformat(end) - timedelta(days=count * 2 + 30)).isoformat()
    return [str(label)[:10] for label in calendar.sessions_in_range(start, end)][-count:]


def test_zero_volume_before_64_session_window_does_not_drop_etf(saved, engine):
    older = str(sector.exchange_sessions._calendar('US').previous_session(saved.sessions[0]))[:10]
    for code in ('IWM', 'XLK'):
        bars = saved.rows[code]['frame']['candles']
        bars.insert(0, dict(bars[0], time=older, volume=0))
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['benchmarkStatus'] == 'ready'
    assert payload['sector']['dataStatus'] == 'ready'
    assert len(engine[0]['bars']['IWM']) == 64 and len(engine[0]['bars']['XLK']) == 64
    assert all(bar['volume'] > 0 for bar in engine[0]['bars']['IWM'])


def test_etf_strict_ohlcv_applies_only_to_used_64_sessions(saved, engine):
    older = str(sector.exchange_sessions._calendar('US').previous_session(saved.sessions[0]))[:10]
    for code in ('IWM', 'XLK'):
        bars = saved.rows[code]['frame']['candles']
        # 창 밖의 낡은 봉은 고저가·거래량이 손상돼도 계산에 쓰지 않는다.
        bars.insert(0, dict(bars[0], time=older, open=100, high=1, low=999,
                            close=100, volume=-1))
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['benchmarkStatus'] == 'ready'
    assert payload['sector']['dataStatus'] == 'ready'
    assert [bar['time'] for bar in engine[0]['bars']['IWM']] == saved.sessions[-64:]


@pytest.mark.parametrize('damage,reason', [
    ('format', 'invalid-daily-dates'),
    ('duplicate', 'invalid-daily-order'),
    ('reverse', 'invalid-daily-order'),
])
def test_etf_date_structure_checked_outside_used_window(saved, engine, damage, reason):
    older = str(sector.exchange_sessions._calendar('US').previous_session(saved.sessions[0]))[:10]
    bars = saved.rows['XLK']['frame']['candles']
    bars.insert(0, dict(bars[0], time=older))
    if damage == 'format':
        bars[0]['time'] = '2026-1-1'
    elif damage == 'duplicate':
        bars[0]['time'] = bars[1]['time']
    else:
        bars[0], bars[1] = bars[1], bars[0]
    payload = sector.snapshot(now=NOW)
    item = by_symbol(payload, 'XLK')
    assert item['dataStatus'] == 'cache-error' and item['reason'] == reason
    assert 'XLK' not in engine[0]['bars']


def test_member_history_longer_than_64_is_preserved_for_strategy(saved, engine):
    days = _sessions(100)
    bars = [dict(time=day, open=100 + index, high=102 + index, low=99 + index,
                 close=101 + index, volume=1000) for index, day in enumerate(days)]
    bars[0]['volume'] = 0
    saved.rows['AEHR']['frame']['candles'] = bars
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['rows'][0]['status'] == 'ready'
    assert len(engine[0]['bars']['AEHR']) == 100
    assert engine[0]['bars']['AEHR'][-1]['time'] == AS_OF
    assert engine[0]['bars']['AEHR'][0]['volume'] == 0


def test_member_zero_volume_is_not_a_cache_error(saved, engine):
    # 거래량 0은 결측 가능 값이다. 개별주 판정의 거래량 조건은 화면 모형이 보류한다.
    saved.rows['AEHR']['frame']['candles'][-1]['volume'] = 0
    payload = sector.snapshot('XLK', now=NOW)
    assert payload['rows'][0]['status'] == 'ready'
    assert engine[0]['bars']['AEHR'][-1]['volume'] == 0


def test_v1_catalog_uses_valid_v2_single_source(saved, monkeypatch):
    import sector_catalog
    monkeypatch.setattr(sector, 'CATALOG_V2', sector_catalog.CATALOG_V2)
    monkeypatch.setattr(sector, 'CATALOG', saved.path.parent / 'missing-v1.json')
    monkeypatch.setattr(sector.sector_feature, 'enabled', lambda: True)
    rows = sector._catalog()
    assert len(rows) == 11
    xlk = next(item for item in rows if item['symbol'] == 'XLK')
    assert [asset['symbol'] for asset in xlk['assets']] == ['AEHR', 'CLMB']
    assert all(asset['symbol'] != 'ITA' for item in rows for asset in item['assets'])


def test_v1_catalog_switch_off_keeps_v1_file_even_when_v2_is_valid(saved, monkeypatch):
    import sector_catalog
    monkeypatch.setattr(sector, 'CATALOG_V2', sector_catalog.CATALOG_V2)
    monkeypatch.setattr(sector.sector_feature, 'enabled', lambda: False)
    rows = sector._catalog()
    assert len(rows) == 11
    xlk = next(item for item in rows if item['symbol'] == 'XLK')
    # v2의 XLK 등록 2개가 아니라 v1 파일의 7개를 그대로 쓴다.
    assert len(xlk['assets']) == 7


def test_v1_catalog_falls_back_when_v2_is_invalid(saved, monkeypatch, tmp_path):
    bad = tmp_path / 'bad-v2.json'
    bad.write_text('{', encoding='utf-8')
    monkeypatch.setattr(sector, 'CATALOG_V2', bad)
    monkeypatch.setattr(sector.sector_feature, 'enabled', lambda: True)
    rows = sector._catalog()
    assert len(rows) == 11
    xlk = next(item for item in rows if item['symbol'] == 'XLK')
    assert len(xlk['assets']) == 7


def test_member_history_limit_keeps_at_least_64_and_bounds_large_groups():
    assert sector.member_history_limit(1) == sector.MEMBER_HISTORY
    assert sector.member_history_limit(0) == sector.MEMBER_HISTORY
    assert 64 <= sector.member_history_limit(200) < sector.MEMBER_HISTORY
