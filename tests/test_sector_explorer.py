"""섹터·업종 탐색 v2 계약 시험. 합성 저장 일봉과 가짜/설치 엔진을 사용한다.

실제 공급처·공유 캐시·계좌·사용자 설정·서버 프로세스에 접근하지 않는다.
"""
from copy import deepcopy
from datetime import date, datetime, timedelta, timezone
import json
from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import screener_data
import sector_catalog
import sector_explorer as explorer
import sector_screener

NOW = datetime(2026, 12, 2, 23, tzinfo=timezone.utc)
AS_OF = '2026-12-02'
MEMBERS = ('AEHR', 'CLMB', 'HLIO', 'TNC', 'EVER', 'UPWK')


def observation(code):
    return dict(symbol=code, state='neutral', reason='중립', drawdown=0.0,
                returnShort=0.0, returnMid=0.0, returnLong=0.0,
                relShort=0.0, relMid=0.0, relLong=0.0, aboveMa=False)


def bundle_value(request, code, groups):
    members = [symbol for group in groups for symbol in group['symbols']]

    def above(symbol, offset=0):
        bars = request['bars'].get(symbol, [])
        end = len(bars) - offset
        if end < 20:
            return None
        closes = [bar['close'] for bar in bars[end - 20:end]]
        return closes[-1] > sum(closes) / 20

    def sufficient(evaluated, registered):
        return evaluated >= 3 and evaluated * 2 >= registered

    states = {symbol: above(symbol) for symbol in members}
    previous = {symbol: above(symbol, 5) for symbol in members}
    evaluated = sum(value is not None for value in states.values())
    count_above = sum(value is True for value in states.values())
    paired = [symbol for symbol in members
              if states[symbol] is not None and previous[symbol] is not None]
    output_groups = []
    for group in groups:
        symbols = group['symbols']
        count = sum(states[symbol] is not None for symbol in symbols)
        up = sum(states[symbol] is True for symbol in symbols)
        ready = sufficient(count, len(symbols))
        output_groups.append(dict(name=group['name'], members=len(symbols),
                                  evaluated=count, above=up, below=count - up,
                                  insufficient=len(symbols) - count,
                                  breadth=up / count if ready else None,
                                  state='sufficient' if ready else 'insufficient'))
    ready_groups = [group for group in output_groups if group['breadth'] is not None]
    return dict(
        sector=code, asOf=request['asOf'], groups=output_groups,
        members=[dict(symbol=symbol, state=('insufficient' if states[symbol] is None
                                          else 'above' if states[symbol] else 'below'),
                      aboveMa=states[symbol], reason='') for symbol in members],
        summary=dict(evaluated=evaluated, above=count_above,
                     breadth=count_above / evaluated if sufficient(evaluated, len(members)) else None,
                     breadthChange=(sum(int(states[symbol]) - int(previous[symbol])
                                        for symbol in paired) / len(paired)
                                    if sufficient(len(paired), len(members)) else None),
                     pairedEvaluated=len(paired),
                     spread=(sum(group['breadth'] >= .5 for group in ready_groups)
                             / len(ready_groups) if ready_groups else None),
                     groupsEvaluated=len(ready_groups)))


def engine_value(request):
    if request['op'] == 'bundle':
        return bundle_value(request, request['sector'], request['groups'])
    codes = request.get('sectorSymbols', [code for code in request['bars'] if code != 'IWM'])
    values = [observation(code) for code in codes]
    for item in values:
        if request['op'] == 'observe':
            groups = request.get('bundles', {}).get(item['symbol'])
            item['bundle'] = bundle_value(request, item['symbol'], groups) if groups else None
    result = dict(asOf=request['asOf'], benchmark='IWM', sectors=values)
    if request['op'] == 'observe':
        result['focus'] = list(codes)
    return result


def make_row(code, sessions, fetched_at=None):
    candles = [dict(time=day, open=100 + index, high=102 + index, low=99 + index,
                    close=101 + index, volume=1000)
               for index, day in enumerate(sessions)]
    return dict(symbol=code, status='ready', expectedDate=AS_OF,
                frame=dict(symbol=code, source='yfinance', tf='D', candles=candles,
                           fetchedAt=(fetched_at or NOW.isoformat()),
                           lastConfirmedTime=AS_OF, state=[], lines={}, marks={}))


def _sessions(count, end=AS_OF):
    calendar = sector_screener.exchange_sessions._calendar('US')
    start = (date.fromisoformat(end) - timedelta(days=count * 2 + 30)).isoformat()
    return [str(label)[:10] for label in calendar.sessions_in_range(start, end)][-count:]


@pytest.fixture(autouse=True)
def clean_caches():
    sector_catalog.clear_cache()
    explorer.reset_cache()
    yield
    sector_catalog.clear_cache()
    explorer.reset_cache()


@pytest.fixture
def saved(monkeypatch):
    sessions = sector_screener._sessions(AS_OF)
    codes = ['IWM'] + [symbol for symbol, _ in sector_catalog.SECTORS] + ['ITA', *MEMBERS]
    rows = {code: make_row(code, sessions) for code in codes}
    frame_calls, engine_calls = [], []

    def frames(codes, provider, now, *, shared=None):
        frame_calls.append((list(codes), provider, now))
        if provider != 'yfinance':
            return dict(rows=[dict(symbol=code, status='unsupported', expectedDate=None,
                                   frame=None, reason='unsupported-provider-mode')
                              for code in codes], checkedAt=now.isoformat())
        return dict(rows=[deepcopy(rows[code]) for code in codes],
                    checkedAt=now.isoformat())

    real_run = sector_screener._run

    def run(request):
        engine_calls.append(deepcopy(request))
        return engine_value(request)

    monkeypatch.setattr(screener_data, 'frames', frames)
    monkeypatch.setattr(screener_data, 'expected_date', lambda code, now: AS_OF)
    monkeypatch.setattr(sector_screener, '_run', run)
    return SimpleNamespace(rows=rows, sessions=sessions, frame_calls=frame_calls,
                           engine_calls=engine_calls, real_run=real_run)


def by_id(payload, node_id):
    return next(item for item in payload['nodes'] if item['id'] == node_id)


def entry(payload, key, symbol):
    return next(item for item in payload[key] if item['symbol'] == symbol)


class Handler:
    def __init__(self, path, command='GET'):
        self.path, self.command = path, command

    def _send_json(self, status, payload, headers):
        self.sent = status, payload, headers


def test_catalog_contract_and_member_counts(saved):
    payload = explorer.catalog_payload()
    assert payload['schema'] == 'sector-explorer-v2'
    assert payload['mode'] == 'catalog'
    assert payload['benchmarkSymbol'] == 'IWM'
    assert payload['catalogRevision'].startswith('catalog-2026-12-03.1.')
    assert len(payload['nodes']) == 16 and saved.frame_calls == []
    xlk = by_id(payload, 'sector-xlk')
    assert xlk['kind'] == 'sector' and xlk['parentId'] is None
    assert xlk['etfSymbol'] == 'XLK' and xlk['memberCount'] == 2
    assert by_id(payload, 'sector-xli')['memberCount'] == 2
    assert by_id(payload, 'sector-xlc')['memberCount'] == 2
    ita = by_id(payload, 'industry-us-aerospace-defense')
    assert ita == dict(id='industry-us-aerospace-defense', kind='industry',
                       parentId='sector-xli', name='항공우주·방산', etfSymbol='ITA',
                       aliases=['항공우주', '방산'], memberCount=0, order=15,
                       parentRelation='editorial-navigation',
                       identitySource=dict(
                           url='https://www.ishares.com/us/products/239502/ishares-us-aerospace-defense-etf',
                           checkedOn='2026-12-03'))
    assert all('value' not in item and 'dataStatus' not in item for item in payload['nodes'])


def test_watch_symbols_is_verified_iwm_eleven_and_ita():
    symbols = sector_catalog.watch_symbols()
    assert symbols[0] == 'IWM' and symbols[-1] == 'ITA'
    assert len(symbols) == 13 and len(set(symbols)) == 13
    assert symbols[1:12] == tuple(symbol for symbol, _ in sector_catalog.SECTORS)


def test_v1_projection_keeps_eleven_and_existing_six_without_ita():
    sectors = sector_catalog.v1_sectors()
    assert len(sectors) == 11
    assert [item['symbol'] for item in sectors] == [symbol for symbol, _ in sector_catalog.SECTORS]
    xlk = next(item for item in sectors if item['symbol'] == 'XLK')
    assert [group['name'] for group in xlk['groups']] == ['반도체 장비·소재', '전자·컴퓨터 유통']
    assert [asset['symbol'] for asset in xlk['assets']] == ['AEHR', 'CLMB']
    xli = next(item for item in sectors if item['symbol'] == 'XLI')
    assert [asset['symbol'] for asset in xli['assets']] == ['HLIO', 'TNC']
    assert all(asset['symbol'] != 'ITA' for item in sectors for asset in item['assets'])


def _write_catalog(tmp_path, mutate):
    value = json.loads(sector_catalog.CATALOG_V2.read_text(encoding='utf-8'))
    mutate(value)
    path = tmp_path / 'sector-catalog-v2.json'
    path.write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')
    return path


@pytest.mark.parametrize('mutate', [
    lambda value: value['nodes'][12].update(id=value['nodes'][0]['id']),
    lambda value: value['nodes'][15].update(etfSymbol='XLK'),
    lambda value: value['nodes'][12].update(parentId='sector-unknown'),
    lambda value: value['memberships'][0].update(symbol='ITA'),
    lambda value: value['memberships'][1].update(
        nodeId='industry-us-semiconductor-equipment', symbol='AEHR'),
    lambda value: value['memberships'][0].update(sourceUrl='ftp://example.test/a'),
    lambda value: value['memberships'][0].pop('reviewNote'),
    lambda value: value['nodes'][0].update(name='다른 이름'),
])
def test_invalid_catalog_is_rejected_not_displayed_as_empty(tmp_path, mutate):
    path = _write_catalog(tmp_path, mutate)
    sector_catalog.clear_cache()
    with pytest.raises(sector_catalog.CatalogError):
        sector_catalog.load(path)
    with pytest.raises(sector_catalog.CatalogError):
        sector_catalog.watch_symbols(sector_catalog.load(path))


def test_catalog_revision_changes_when_content_changes(tmp_path):
    first_path = _write_catalog(tmp_path, lambda value: value.update(updatedAt='2026-12-03'))
    first = sector_catalog.load(first_path)
    second_path = _write_catalog(tmp_path, lambda value: value['nodes'][0].update(aliases=['테크']))
    second = sector_catalog.load(second_path)
    assert first.revision != second.revision
    assert first.revision.startswith('catalog-2026-12-03.1.')
    assert second.revision.startswith('catalog-2026-12-03.1.')


def test_overview_contract_separates_sectors_industry_etf_and_benchmark(saved):
    payload = explorer.overview(now=NOW)
    assert payload['schema'] == 'sector-explorer-v2' and payload['mode'] == 'overview'
    assert payload['asOf'] == AS_OF and payload['source'] == 'yfinance'
    assert payload['benchmark'] == dict(symbol='IWM', dataStatus='ready')
    assert len(payload['sectors']) == 11 and len(payload['industryEtfs']) == 1
    xlk = entry(payload, 'sectors', 'XLK')
    assert set(xlk) == {'id', 'symbol', 'name', 'dataStatus', 'reason', 'fetchedAt',
                        'metricStatus', 'value', 'memberCount'}
    assert xlk['id'] == 'sector-xlk' and xlk['memberCount'] == 2
    assert xlk['dataStatus'] == 'ready' and xlk['metricStatus'] == 'ready'
    ita = entry(payload, 'industryEtfs', 'ITA')
    assert ita['id'] == 'industry-us-aerospace-defense' and ita['memberCount'] == 0
    assert ita['value']['symbol'] == 'ITA'
    assert payload['engineStatus'] == 'ready'
    assert payload['snapshotRevision'].startswith('snapshot-')
    assert [call['op'] for call in saved.engine_calls] == ['sectors', 'sectors']
    assert set(saved.engine_calls[0]['bars']) == {'IWM', *(s for s, _ in sector_catalog.SECTORS)}
    assert 'ITA' not in saved.engine_calls[0]['bars']
    assert set(saved.engine_calls[1]['bars']) == {'IWM', 'ITA'}
    json.dumps(payload, ensure_ascii=False, allow_nan=False)


def test_overview_does_not_hide_missing_metric_or_sector(saved):
    saved.rows['IWM'].update(status='missing', reason='no-saved-frame', frame=None)
    payload = explorer.overview(now=NOW)
    assert payload['benchmark']['dataStatus'] == 'missing'
    assert len(payload['sectors']) == 11
    assert all(item['value'] is None for item in payload['sectors'])
    assert all(item['metricStatus'] == 'pending' for item in payload['sectors'])
    assert all(item['reason'] == 'benchmark-unavailable' for item in payload['sectors'])
    assert payload['engineStatus'] == 'not-needed' and saved.engine_calls == []


def test_overview_isolates_missing_sector_and_keeps_industry_etf(saved):
    saved.rows['XLF'].update(status='missing', reason='no-saved-frame', frame=None)
    payload = explorer.overview(now=NOW)
    assert len(payload['sectors']) == 11
    xlf = entry(payload, 'sectors', 'XLF')
    assert xlf['dataStatus'] == 'missing' and xlf['value'] is None
    assert xlf['metricStatus'] == 'pending'
    assert xlf['reason'] == 'no-saved-frame'
    assert 'XLF' not in saved.engine_calls[0]['bars']
    assert 'XLF' in {item['symbol'] for item in payload['sectors']}
    assert entry(payload, 'industryEtfs', 'ITA')['value'] is not None


def test_overview_toss_mode_does_not_fall_back_or_call_engine(saved):
    payload = explorer.overview(provider='toss', now=NOW)
    assert payload['source'] == 'yfinance'
    assert all(item['dataStatus'] == 'unsupported' for item in payload['sectors'])
    assert all(item['value'] is None for item in payload['sectors'])
    assert payload['engineStatus'] == 'not-needed' and saved.engine_calls == []
    assert all(call[1] == 'toss' for call in saved.frame_calls)


def test_overview_engine_failure_keeps_rows_and_reports_status(saved, monkeypatch):
    def fail(request):
        raise sector_screener.EngineError('unavailable', 'engine-not-installed')
    monkeypatch.setattr(sector_screener, '_run', fail)
    payload = explorer.overview(now=NOW)
    assert payload['engineStatus'] == 'unavailable'
    assert payload['engineReason'] == 'engine-not-installed'
    assert len(payload['sectors']) == 11
    assert all(item['value'] is None for item in payload['sectors'])
    assert all(item['metricStatus'] == 'unavailable' for item in payload['sectors'])


def test_overview_partial_engine_failure_is_per_group(saved, monkeypatch):
    def run(request):
        saved.engine_calls.append(deepcopy(request))
        if 'ITA' in request['bars']:
            raise sector_screener.EngineError('error', 'engine-execution-failed')
        return engine_value(request)
    monkeypatch.setattr(sector_screener, '_run', run)
    payload = explorer.overview(now=NOW)
    assert payload['engineStatus'] == 'partial'
    assert entry(payload, 'sectors', 'XLK')['metricStatus'] == 'ready'
    assert entry(payload, 'industryEtfs', 'ITA')['metricStatus'] == 'unavailable'
    assert entry(payload, 'industryEtfs', 'ITA')['value'] is None


def test_overview_snapshot_revision_is_stable_for_checked_at_and_changes_for_data(saved):
    first = explorer.overview(now=NOW)
    second = explorer.overview(now=NOW + timedelta(seconds=30))
    assert first['snapshotRevision'] == second['snapshotRevision']
    assert first['checkedAt'] != second['checkedAt']
    assert len(saved.engine_calls) == 2  # 같은 입력의 두 요청은 캐시에서 재사용
    saved.rows['XLK']['frame']['candles'][-1]['close'] += 1
    third = explorer.overview(now=NOW + timedelta(seconds=60))
    assert third['snapshotRevision'] != first['snapshotRevision']
    assert len(saved.engine_calls) == 3


def test_engine_cache_returns_isolated_values(saved):
    first = explorer.overview(now=NOW)
    first['sectors'][0]['value']['state'] = 'changed-by-caller'
    second = explorer.overview(now=NOW)
    assert second['sectors'][0]['value']['state'] == 'neutral'
    assert len(saved.engine_calls) == 2


def test_node_ita_empty_sample_contract(saved):
    payload = explorer.node_payload('industry-us-aerospace-defense', 0, now=NOW)
    assert payload['schema'] == 'sector-explorer-v2' and payload['mode'] == 'node'
    assert payload['asOf'] == AS_OF and payload['source'] == 'yfinance'
    assert payload['node'] == dict(id='industry-us-aerospace-defense',
                                   parentId='sector-xli', kind='industry',
                                   name='항공우주·방산', etfSymbol='ITA')
    assert payload['path'] == ['sector-xli', 'industry-us-aerospace-defense']
    assert payload['page'] == dict(index=0, size=20, total=0)
    assert payload['children'] == [] and payload['groups'] == []
    assert payload['assets'] == [] and payload['rows'] == []
    assert payload['members'] == dict(relation='editorial-sample', registered=0,
                                      evaluated=0, breadth=None, breadthChange=None,
                                      spread=None)
    assert payload['bundle'] is None and payload['focus'] is True
    assert payload['etf']['symbol'] == 'ITA' and payload['etf']['dataStatus'] == 'ready'
    assert payload['etf']['reviewFrame']['candles'][-1]['time'] == AS_OF
    assert payload['etf']['reviewFrame']['basis'] == AS_OF
    assert saved.engine_calls[-1]['op'] == 'observe'
    assert set(saved.engine_calls[-1]['bars']) == {'IWM', 'ITA'}
    assert saved.engine_calls[-1]['bundles'] == {}
    assert payload['engineStatus'] == 'ready'


def test_node_missing_etf_keeps_empty_sample_and_reason(saved):
    saved.rows['ITA'].update(status='missing', reason='no-saved-frame', frame=None)
    payload = explorer.node_payload('industry-us-aerospace-defense', 0, now=NOW)
    assert payload['etf']['dataStatus'] == 'missing'
    assert payload['etf']['reason'] == 'no-saved-frame'
    assert payload['etf']['reviewFrame'] is None and 'frame' not in payload['etf']
    assert payload['etf']['value'] is None and payload['etf']['metricStatus'] == 'pending'
    assert payload['members']['registered'] == 0 and payload['members']['breadth'] is None
    assert payload['assets'] == [] and payload['rows'] == []
    assert payload['bundle'] is None and payload['engineStatus'] == 'not-needed'


def test_node_empty_sector_does_not_send_empty_bundle(saved):
    for code in ('IWM', 'XLK', 'AEHR', 'CLMB'):
        saved.rows[code].update(status='missing', reason='no-saved-frame', frame=None)
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert payload['engineStatus'] == 'not-needed'
    assert payload['bundle'] is None and payload['focus'] is False
    assert saved.engine_calls == []
    assert payload['page'] == dict(index=0, size=20, total=2)
    assert [row['status'] for row in payload['rows']] == ['missing', 'missing']
    assert payload['members']['registered'] == 2
    assert payload['members']['evaluated'] == 0 and payload['members']['breadth'] is None


def test_node_industry_without_etf_uses_parent_bundle(saved):
    payload = explorer.node_payload('industry-us-semiconductor-equipment', 0, now=NOW)
    assert payload['node']['etfSymbol'] is None
    assert payload['etf'] == dict(symbol=None, dataStatus='not-applicable',
                                  reason='no-representative-etf', fetchedAt=None,
                                  metricStatus='not-applicable', value=None,
                                  reviewFrame=None)
    assert payload['page'] == dict(index=0, size=20, total=1)
    assert [asset['symbol'] for asset in payload['assets']] == ['AEHR']
    assert payload['groups'] == [dict(name='반도체 장비·소재', symbols=['AEHR'])]
    assert payload['members']['registered'] == 1
    assert payload['bundle']['summary']['evaluated'] == 1
    assert payload['focus'] is False and payload['engineStatus'] == 'ready'
    assert saved.engine_calls[-1]['op'] == 'bundle'
    assert saved.engine_calls[-1]['sector'] == 'XLK'


def test_node_missing_benchmark_falls_back_to_bundle(saved):
    saved.rows['IWM'].update(status='missing', reason='no-saved-frame', frame=None)
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert payload['etf']['value'] is None
    assert payload['etf']['metricStatus'] == 'pending'
    assert payload['etf']['reason'] == 'benchmark-unavailable'
    assert payload['engineStatus'] == 'ready'
    assert payload['bundle']['summary']['evaluated'] == 2
    assert saved.engine_calls[-1]['op'] == 'bundle'
    assert saved.engine_calls[-1]['sector'] == 'XLK'
    assert payload['focus'] is False


def test_overview_calendar_failure_keeps_catalog_rows_without_engine(saved, monkeypatch):
    monkeypatch.setattr(explorer, '_calendar', lambda now: (None, []))
    payload = explorer.overview(now=NOW)
    assert payload['asOf'] is None
    assert payload['benchmark'] == dict(symbol='IWM', dataStatus='calendar')
    assert len(payload['sectors']) == 11
    assert all(item['dataStatus'] == 'calendar' for item in payload['sectors'])
    assert all(item['value'] is None for item in payload['sectors'])
    assert payload['engineStatus'] == 'not-needed' and saved.engine_calls == []
    assert payload['snapshotRevision'].startswith('snapshot-')


def test_node_calendar_failure_keeps_registered_assets_and_page(saved, monkeypatch):
    monkeypatch.setattr(explorer, '_calendar', lambda now: (None, []))
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert payload['asOf'] is None
    assert payload['page'] == dict(index=0, size=20, total=2)
    assert len(payload['assets']) == 2 and len(payload['rows']) == 2
    assert payload['etf']['dataStatus'] == 'calendar'
    assert payload['etf']['reviewFrame'] is None
    assert payload['bundle'] is None and payload['engineStatus'] == 'not-needed'


def test_overview_allows_zero_volume_before_64_session_window(saved):
    older = str(sector_screener.exchange_sessions._calendar('US').previous_session(
        saved.sessions[0]))[:10]
    for code in ('IWM', 'XLK'):
        bars = saved.rows[code]['frame']['candles']
        bars.insert(0, dict(bars[0], time=older, volume=0))
    payload = explorer.overview(now=NOW)
    assert payload['engineStatus'] == 'ready'
    assert entry(payload, 'sectors', 'XLK')['metricStatus'] == 'ready'
    assert len(saved.engine_calls[0]['bars']['IWM']) == 64
    assert len(saved.engine_calls[0]['bars']['XLK']) == 64
    assert saved.engine_calls[0]['bars']['IWM'][0]['volume'] > 0


def test_node_etf_frame_keeps_history_beyond_64(saved):
    days = _sessions(100)
    saved.rows['XLK']['frame']['candles'] = [
        dict(time=day, open=100 + index, high=102 + index, low=99 + index,
             close=101 + index, volume=1000) for index, day in enumerate(days)]
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert 'frame' not in payload['etf']
    assert len(payload['etf']['reviewFrame']['candles']) == 100
    assert len(saved.engine_calls[-1]['bars']['XLK']) == 64


def test_node_sector_assets_groups_rows_and_raw_frame(saved):
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert payload['path'] == ['sector-xlk'] and payload['children']
    assert [child['id'] for child in payload['children']] == [
        'industry-us-semiconductor-equipment', 'industry-us-electronics-distribution']
    assert payload['page'] == dict(index=0, size=20, total=2)
    assert [asset['symbol'] for asset in payload['assets']] == ['AEHR', 'CLMB']
    assert [asset['group'] for asset in payload['assets']] == [
        '반도체 장비·소재', '전자·컴퓨터 유통']
    assert [group['name'] for group in payload['groups']] == [
        '반도체 장비·소재', '전자·컴퓨터 유통']
    assert [row['symbol'] for row in payload['rows']] == ['AEHR', 'CLMB']
    assert all(row['status'] == 'ready' and row['frame'] for row in payload['rows'])
    assert payload['members']['registered'] == 2 and payload['members']['evaluated'] == 2
    assert payload['members']['breadth'] is None
    assert payload['bundle']['summary']['evaluated'] == 2
    assert 'frame' not in payload['etf']
    assert payload['etf']['reviewFrame']['candles'][-1]['time'] == AS_OF
    assert saved.engine_calls[-1]['op'] == 'observe'
    assert set(saved.engine_calls[-1]['bundles']['XLK'][0]['symbols']) == {'AEHR'}
    assert len(saved.engine_calls[-1]['bars']['AEHR']) == 64


def test_node_sector_xli_children_include_ita_but_assets_do_not(saved):
    payload = explorer.node_payload('sector-xli', 0, now=NOW)
    children = {child['id']: child for child in payload['children']}
    assert children['industry-us-aerospace-defense']['memberCount'] == 0
    assert [asset['symbol'] for asset in payload['assets']] == ['HLIO', 'TNC']
    assert all(asset['symbol'] != 'ITA' for asset in payload['assets'])
    assert payload['members']['registered'] == 2


def test_node_future_candles_are_not_in_etf_frame(saved):
    future = dict(saved.rows['XLK']['frame']['candles'][-1], time='2026-12-03')
    saved.rows['XLK']['frame']['candles'].append(future)
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert payload['etf']['reviewFrame']['candles'][-1]['time'] == AS_OF
    assert all(bar['time'] <= AS_OF for bar in payload['etf']['reviewFrame']['candles'])
    assert payload['etf']['reviewFrame']['candles'][-1]['time'] == AS_OF


@pytest.mark.parametrize('value', ['not-a-time', '2026-12-04T00:00:00+00:00'])
def test_node_rejects_invalid_or_future_fetched_at(saved, value):
    saved.rows['XLK']['frame']['fetchedAt'] = value
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert payload['etf']['fetchedAt'] is None


def test_node_member_history_is_not_cut_to_64(saved):
    days = _sessions(100)
    saved.rows['AEHR']['frame']['candles'] = [
        dict(time=day, open=100 + index, high=102 + index, low=99 + index,
             close=101 + index, volume=1000) for index, day in enumerate(days)]
    saved.rows['AEHR']['frame']['candles'][0]['volume'] = 0
    payload = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert len(payload['rows'][0]['frame']['candles']) == 100
    assert len(saved.engine_calls[-1]['bars']['AEHR']) == 100
    assert saved.engine_calls[-1]['bars']['AEHR'][0]['volume'] == 0


def test_node_pagination_uses_total_and_isolates_pages(saved, tmp_path, monkeypatch):
    value = json.loads(sector_catalog.CATALOG_V2.read_text(encoding='utf-8'))
    for index in range(23):
        value['memberships'].append(dict(
            nodeId='industry-us-semiconductor-equipment', symbol=f'SYN{index}',
            name=f'Synthetic {index}', relation='editorial-sample',
            sourceUrl='https://example.test/syn', verifiedOn=None,
            reviewNote='시험 자료'))
    path = tmp_path / 'v2.json'
    path.write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')
    monkeypatch.setattr(sector_catalog, 'CATALOG_V2', path)
    sector_catalog.clear_cache()
    for index in range(23):
        symbol = f'SYN{index}'
        saved.rows[symbol] = make_row(symbol, saved.sessions)
    first = explorer.node_payload('sector-xlk', 0, now=NOW)
    second = explorer.node_payload('sector-xlk', 1, now=NOW)
    assert first['page'] == dict(index=0, size=20, total=25)
    assert second['page'] == dict(index=1, size=20, total=25)
    assert len(first['assets']) == 20 and len(first['rows']) == 20
    assert len(second['assets']) == 5 and len(second['rows']) == 5
    assert first['snapshotRevision'] == second['snapshotRevision']
    assert len(saved.engine_calls[-1]['bars']) == 27  # IWM + XLK + 25 종목
    with pytest.raises(explorer.RequestError) as error:
        explorer.node_payload('sector-xlk', 2, now=NOW)
    assert error.value.status == 400 and error.value.reason == 'page-out-of-range'


def test_node_unknown_and_invalid_page_errors(saved):
    with pytest.raises(explorer.RequestError) as error:
        explorer.node_payload('industry-us-not-found', 0, now=NOW)
    assert error.value.status == 404 and error.value.reason == 'unknown-node'
    with pytest.raises(explorer.RequestError) as error:
        explorer.node_payload('sector-xlk', 2, now=NOW)
    assert error.value.status == 400 and error.value.reason == 'page-out-of-range'


def test_handle_routes_and_provider_boundary(saved):
    calls = []

    def provider(tf):
        calls.append(tf)
        return 'yfinance'

    handler = Handler('/api/sector-explorer/v2/catalog')
    assert explorer.handle(handler, provider) is True
    assert handler.sent[0] == 200 and calls == []
    assert ('Cache-Control', 'no-store') in handler.sent[2]
    assert handler.sent[1]['mode'] == 'catalog'

    handler = Handler('/api/sector-explorer/v2/overview')
    assert explorer.handle(handler, provider) is True
    assert handler.sent[0] == 200 and calls == ['D']
    assert handler.sent[1]['mode'] == 'overview'

    handler = Handler('/api/sector-explorer/v2/node?id=sector-xlk&page=0')
    assert explorer.handle(handler, provider) is True
    assert handler.sent[0] == 200 and calls == ['D', 'D']
    assert handler.sent[1]['mode'] == 'node'
    assert explorer.handle(Handler('/api/lookup'), provider) is False


@pytest.mark.parametrize('path,status', [
    ('/api/sector-explorer/v2/catalog?x=1', 400),
    ('/api/sector-explorer/v2/overview?x=1', 400),
    ('/api/sector-explorer/v2/node', 400),
    ('/api/sector-explorer/v2/node?id=sector-xlk&id=sector-xlf', 400),
    ('/api/sector-explorer/v2/node?id=SECTOR-XLK', 400),
    ('/api/sector-explorer/v2/node?id=sector-xlk&page=-1', 400),
    ('/api/sector-explorer/v2/node?id=sector-xlk&page=1&page=0', 400),
    ('/api/sector-explorer/v2/node?id=sector-xlk&page=x', 400),
    ('/api/sector-explorer/v2/node?id=sector-xlk&asOf=2026-12-01', 400),
    ('/api/sector-explorer/v2/node?id=industry-us-not-found', 404),
    ('/api/sector-explorer/v2/node?id=sector-xlk&page=2', 400),
])
def test_handle_rejects_invalid_queries(saved, path, status):
    handler = Handler(path)
    assert explorer.handle(handler, lambda tf: 'yfinance') is True
    assert handler.sent[0] == status
    assert handler.sent[1]['kind'] in (
        'invalid-query', 'invalid-node-id', 'invalid-page',
        'page-out-of-range', 'unknown-node')


def test_handle_method_and_query_length(saved):
    handler = Handler('/api/sector-explorer/v2/catalog', command='POST')
    assert explorer.handle(handler, lambda tf: pytest.fail('POST 설정 접근 금지')) is True
    assert handler.sent[0] == 405
    handler = Handler('/api/sector-explorer/v2/node?id=' + 'a' * 2048)
    assert explorer.handle(handler, lambda tf: pytest.fail('긴 질의 설정 접근 금지')) is True
    assert handler.sent[0] == 414


def test_handle_invalid_catalog_returns_503(tmp_path, monkeypatch):
    path = _write_catalog(tmp_path, lambda value: value['nodes'][0].update(id='sector-bad'))
    monkeypatch.setattr(sector_catalog, 'CATALOG_V2', path)
    sector_catalog.clear_cache()
    handler = Handler('/api/sector-explorer/v2/catalog')
    assert explorer.handle(handler, lambda tf: pytest.fail('설정 오류 계산 금지')) is True
    assert handler.sent[0] == 503
    assert handler.sent[1]['kind'] == 'catalog-invalid'
    json.dumps(handler.sent[1], ensure_ascii=False, allow_nan=False)


def test_handle_engine_busy_429_with_retry_after(saved, monkeypatch):
    def busy(request):
        raise sector_screener.RequestError(429, 'sector-engine-busy')
    monkeypatch.setattr(sector_screener, '_run', busy)
    handler = Handler('/api/sector-explorer/v2/node?id=sector-xlk')
    assert explorer.handle(handler, lambda tf: 'yfinance') is True
    assert handler.sent[0] == 429
    assert handler.sent[1]['kind'] == 'sector-engine-busy'
    assert ('Retry-After', '3') in handler.sent[2]


def test_ita_has_no_representative_etf_branch():
    # 대표 ETF가 없는 업종도 ETF 객체와 사유를 유지하고 숨기지 않는다.
    catalog = sector_catalog.load()
    node = catalog.node('industry-us-semiconductor-equipment')
    payload = explorer._etf_payload(None, None, None, NOW, AS_OF, 'not-needed', 'ready')
    assert node.etf_symbol is None
    assert payload == dict(symbol=None, dataStatus='not-applicable',
                           reason='no-representative-etf', fetchedAt=None,
                           metricStatus='not-applicable', value=None,
                           reviewFrame=None)


def test_installed_engine_synthetic_v2(saved, monkeypatch):
    if not sector_screener.ENGINE.is_file():
        pytest.skip('설치 실행기가 아직 준비되지 않음')
    sector_screener._CALLS.clear()
    monkeypatch.setattr(sector_screener, '_run', saved.real_run)
    overview = explorer.overview(now=NOW)
    assert overview['engineStatus'] == 'ready'
    assert len(overview['sectors']) == 11 and len(overview['industryEtfs']) == 1
    assert entry(overview, 'industryEtfs', 'ITA')['metricStatus'] == 'ready'
    xlk = explorer.node_payload('sector-xlk', 0, now=NOW)
    assert xlk['engineStatus'] == 'ready'
    assert xlk['bundle']['summary']['evaluated'] == 2
    assert xlk['etf']['metricStatus'] == 'ready'
    ita = explorer.node_payload('industry-us-aerospace-defense', 0, now=NOW)
    assert ita['engineStatus'] == 'ready'
    assert ita['bundle'] is None and ita['members']['registered'] == 0
    assert ita['etf']['metricStatus'] == 'ready'


@pytest.mark.parametrize('delta', [timedelta(microseconds=1), timedelta(minutes=4, seconds=59)])
def test_fetched_at_never_allows_future(delta):
    assert explorer._fetched_at({'fetchedAt': (NOW + delta).isoformat()}, NOW) is None
    assert explorer._fetched_at({'fetchedAt': NOW.isoformat()}, NOW) == NOW.isoformat()


@pytest.mark.parametrize('confirmed', [None, '2026-12-01', '2026-12-03', 'bad'])
def test_verified_review_never_substitutes_confirmed_date(saved, confirmed):
    row = deepcopy(saved.rows['XLK'])
    row['frame']['lastConfirmedTime'] = confirmed
    assert explorer._verified_frame(row, AS_OF) is None
    assert explorer._review_frame(row['frame'], AS_OF) is None
    saved.rows['XLK'] = row
    payload = explorer.node_payload('sector-xlk', now=NOW)
    assert payload['etf']['reviewFrame'] is None
    assert payload['etf']['value'] is None
    assert all('XLK' not in call['bars'] for call in saved.engine_calls)


def test_review_requires_actual_basis_candle_and_expected_date(saved):
    row = deepcopy(saved.rows['XLK'])
    row['expectedDate'] = '2026-12-01'
    assert explorer._verified_frame(row, AS_OF) is None
    row['frame']['candles'].pop()
    assert explorer._review_frame(row['frame'], AS_OF) is None
    assert explorer._review_frame(row['frame'], None) is None


def test_verified_review_trims_positional_and_nested_dated_data(saved):
    row = deepcopy(saved.rows['XLK'])
    frame = row['frame']
    frame['candles'].append(dict(frame['candles'][-1], time='2026-12-03'))
    days = [bar['time'] for bar in frame['candles']]
    frame['state'] = [dict(sigA='entry', rsi14=index) for index in range(len(days))]
    frame['states'] = [dict(date=days[0], value=1), dict(date='2026-12-03', value=2)]
    # 희소한 날짜 자료는 배열 위치로 자르면 안 된다. 중첩 목록도 같은 기준을 쓴다.
    points = [dict(time=days[0], value=1), dict(time=AS_OF, value=2),
              dict(time='2026-12-03', value=3), dict(time='2026-11-29', value=4)]
    frame['lines'] = dict(sma20=deepcopy(points), nested=dict(points=deepcopy(points)))
    frame['marks'] = dict(A=[dict(time=AS_OF, side='entry'),
                            dict(time='2026-12-03', side='exit')])
    original = deepcopy(frame)
    for result in (explorer._verified_frame(row, AS_OF), explorer._review_frame(frame, AS_OF)):
        assert len(result['candles']) == len(saved.sessions)
        assert len(result['state']) == len(saved.sessions)
        assert result['state'][-1]['rsi14'] == len(saved.sessions) - 1
        assert result['states'] == [dict(date=days[0], value=1)]
        assert [point['time'] for point in result['lines']['sma20']] == [days[0], AS_OF]
        assert result['lines']['nested']['points'] == result['lines']['sma20']
        assert result['marks']['A'] == [dict(time=AS_OF, side='entry')]
    assert frame == original
    frame['state'] = [dict(time='2026-12-03', sigA='entry'), dict(time=AS_OF, sigA='exit')]
    assert explorer._review_frame(frame, AS_OF)['state'] == [dict(time=AS_OF, sigA='exit')]


def test_snapshot_uses_real_judgment_metadata_not_observation_clock(saved):
    catalog = sector_catalog.load()
    raw = deepcopy(saved.rows['XLK']['frame'])
    raw['snapshotId'] = 'source-snapshot-at-first-fetch'
    raw['dataRevision'] = 'whole-source-history-v1'
    first = screener_data.row('XLK', raw, NOW)
    later = screener_data.row('XLK', raw, NOW + timedelta(minutes=1))
    assert first['status'] == later['status'] == 'ready'
    assert first['frame']['marketSession']['checkedAt'] != later['frame']['marketSession']['checkedAt']
    revision = lambda row: explorer._snapshot_revision(catalog, AS_OF, {'XLK': row}, ['XLK'])
    assert revision(first) == revision(later)
    raw['fetchedAt'] = (NOW + timedelta(seconds=30)).isoformat()
    raw['snapshotId'] = 'new-source-snapshot-same-content'
    raw['dataRevision'] = 'whole-source-history-v2'
    refreshed = screener_data.row('XLK', raw, NOW + timedelta(minutes=1))
    assert revision(first) == revision(refreshed)
    future = dict(raw['candles'][-1], time='2026-12-03')
    raw['candles'].append(future)
    raw['state'] = [dict(sigA='none') for _ in raw['candles']]
    raw['lines'] = dict(sma20=[dict(time=AS_OF, value=150), dict(time='2026-12-03', value=151)])
    raw['marks'] = dict(A=[dict(time='2026-12-03', side='entry')])
    before = screener_data.row('XLK', raw, NOW + timedelta(minutes=1))
    future['close'] += 1
    raw['state'][-1]['sigA'] = 'entry'
    raw['lines']['sma20'][-1]['value'] += 3
    raw['marks']['A'][-1]['side'] = 'exit'
    raw['dataRevision'] = 'future-correction-only'
    after = screener_data.row('XLK', raw, NOW + timedelta(minutes=1))
    assert before['frame']['lastConfirmedTime'] == after['frame']['lastConfirmedTime'] == AS_OF
    assert revision(before) == revision(after)


@pytest.mark.parametrize('field', ['candle', 'state', 'line', 'mark', 'basis', 'source',
                                   'correction', 'status', 'version'])
def test_snapshot_changes_for_used_material_and_judgment_basis(saved, field):
    row = deepcopy(saved.rows['AEHR'])
    frame = row['frame']
    frame.update(state=[dict(sigA='none') for _ in frame['candles']],
                 lines=dict(sma20=[dict(time=AS_OF, value=150)]),
                 marks=dict(A=[dict(time=AS_OF, side='entry')]),
                 dailyBasisMeta=dict(basisTime=AS_OF, priceScaleVerified=True,
                                     adjustment=dict(basisFactor=1)),
                 corrections=[dict(date=AS_OF, old=100, new=101)], calculationVersion='v1')
    before = explorer._row_digest(row, AS_OF)
    if field == 'candle': frame['candles'][-1]['close'] += 1
    elif field == 'state': frame['state'][-1]['sigA'] = 'entry'
    elif field == 'line': frame['lines']['sma20'][-1]['value'] += 1
    elif field == 'mark': frame['marks']['A'][-1]['side'] = 'exit'
    elif field == 'basis': frame['dailyBasisMeta']['adjustment']['basisFactor'] = .5
    elif field == 'source': frame['source'] = 'toss'
    elif field == 'correction': frame['corrections'][0]['new'] = 102
    elif field == 'status': row.update(status='stale', reason='saved-frame-behind')
    else: frame['calculationVersion'] = 'v2'
    assert explorer._row_digest(row, AS_OF) != before


def test_real_positional_signals_frame_and_single_history_response(saved):
    import pandas as pd
    import signals
    days = _sessions(400)
    candles = make_row('AEHR', days)['frame']['candles']
    data = pd.DataFrame([dict(bar, t=bar['time']) for bar in candles])
    actual = signals.frame(data, live=False)
    for code in ('XLK', 'AEHR', 'CLMB'):
        saved.rows[code]['frame'].update({key: deepcopy(actual[key])
                                         for key in ('candles', 'state', 'lines', 'marks')})
    payload = explorer.node_payload('sector-xlk', now=NOW)
    assert len(payload['etf']['reviewFrame']['state']) == 400
    assert 'frame' not in payload['etf']
    assert len(payload['rows'][0]['frame']['candles']) == 400
    assert all('reviewFrame' not in row for row in payload['rows'])
    assert len(json.dumps(payload, ensure_ascii=False).encode()) < explorer.MAX_RESPONSE


@pytest.mark.parametrize('evaluated,registered,expected', [(1, 2, None), (2, 2, None), (3, 3, 0.0)])
def test_mock_bundle_preserves_real_sample_threshold(saved, evaluated, registered, expected):
    symbols = [f'SYN{index}' for index in range(registered)]
    bars = {}
    for index, symbol in enumerate(symbols):
        row = make_row(symbol, saved.sessions)
        if index < evaluated:
            for bar in row['frame']['candles']:
                bar['close'] = 100
            bars[symbol] = row['frame']['candles']
        else:
            bars[symbol] = []
    request = dict(op='bundle', sector='XLK', asOf=AS_OF, bars=bars,
                   groups=[dict(name='합성', symbols=symbols)])
    value = bundle_value(request, 'XLK', request['groups'])
    assert value['summary']['evaluated'] == evaluated
    assert value['summary']['breadth'] == expected
    assert value['groups'][0]['breadth'] == expected


@pytest.mark.parametrize('registered,evaluated,paired,expected', [
    (2, 2, 2, None), (3, 3, 3, 0.0), (7, 3, 3, None),
    (3, 3, 2, 0.0), (7, 7, 3, 0.0), (8, 8, 4, 0.0),
])
def test_installed_engine_current_and_paired_thresholds(saved, registered, evaluated, paired, expected):
    if not sector_screener.ENGINE.is_file():
        pytest.skip('설치 실행기가 아직 준비되지 않음')
    sector_screener._CALLS.clear()
    symbols = [f'SYN{index}' for index in range(registered)]
    bars = {}
    for index, symbol in enumerate(symbols):
        length = 25 if index < paired else 20 if index < evaluated else 0
        candles = make_row(symbol, saved.sessions[-length:])['frame']['candles'] if length else []
        for bar in candles:
            bar.update(open=100, high=101, low=99, close=100)
        bars[symbol] = candles
    request = dict(op='bundle', sector='XLK', asOf=AS_OF, benchmark='IWM', bars=bars,
                   groups=[dict(name='합성', symbols=symbols)])
    value = saved.real_run(request)
    summary = value['summary']
    assert summary['evaluated'] == evaluated
    assert summary['breadth'] == expected
    assert summary['pairedEvaluated'] == paired
    assert summary['breadthChange'] == (0.0 if paired >= 3 and paired * 2 >= registered else None)


def test_empty_saved_store_and_missing_engine_keep_navigation_without_execution(monkeypatch, tmp_path):
    # 실제 frames 읽기 경로를 빈 메모리로 격리한다. 설정·실제 DB는 열지 않는다.
    monkeypatch.setattr(screener_data.market_cache, 'enabled', lambda: False)
    monkeypatch.setattr(screener_data, '_MEMORY', {})
    monkeypatch.setattr(sector_screener, 'ENGINE', tmp_path / 'not-installed')
    monkeypatch.setattr(sector_screener, '_run', lambda request: pytest.fail('빈 저장소 엔진 실행 금지'))
    monkeypatch.setattr(screener_data, 'expected_date', lambda code, now: AS_OF)
    catalog = explorer.catalog_payload()
    overview = explorer.overview(now=NOW)
    sector = explorer.node_payload('sector-xlk', now=NOW)
    ita = explorer.node_payload('industry-us-aerospace-defense', now=NOW)
    assert len(catalog['nodes']) == 16 and len(overview['sectors']) == 11
    assert overview['engineStatus'] == sector['engineStatus'] == ita['engineStatus'] == 'not-needed'
    assert [row['symbol'] for row in sector['rows']] == ['AEHR', 'CLMB']
    assert all(row['status'] == 'missing' for row in sector['rows'])
    assert ita['assets'] == [] and ita['etf']['reason'] == 'no-saved-frame'


@pytest.mark.parametrize('status,reason', [('unavailable', 'engine-not-installed'),
                                          ('error', 'engine-execution-failed')])
def test_engine_reason_is_separate_from_valid_saved_data(saved, monkeypatch, status, reason):
    def fail(request):
        raise sector_screener.EngineError(status, reason)
    monkeypatch.setattr(sector_screener, '_run', fail)
    overview = explorer.overview(now=NOW)
    assert entry(overview, 'sectors', 'XLK')['reason'] == reason
    assert entry(overview, 'sectors', 'XLK')['dataStatus'] == 'ready'
    detail = explorer.node_payload('sector-xlk', now=NOW)
    assert detail['engineReason'] == reason and detail['engineStatus'] == status
    assert detail['members']['evaluated'] is None  # 실행 실패는 실제 평가 0개가 아니다.
    assert detail['etf']['reason'] == reason and detail['etf']['dataStatus'] == 'ready'
    assert detail['etf']['reviewFrame'] is not None
    assert len(detail['assets']) == len(detail['rows']) == 2
    assert all(row['status'] == 'ready' for row in detail['rows'])


def test_partial_errors_keep_exact_per_group_reason(saved, monkeypatch):
    def fail(request):
        if 'ITA' in request['bars']:
            raise sector_screener.EngineError('error', 'engine-execution-failed')
        raise sector_screener.EngineError('unavailable', 'engine-not-installed')
    monkeypatch.setattr(sector_screener, '_run', fail)
    payload = explorer.overview(now=NOW)
    assert entry(payload, 'sectors', 'XLK')['reason'] == 'engine-not-installed'
    assert entry(payload, 'industryEtfs', 'ITA')['reason'] == 'engine-execution-failed'


def test_oversized_bundle_preserves_page_and_independent_etf_metric(saved, tmp_path, monkeypatch):
    value = json.loads(sector_catalog.CATALOG_V2.read_text(encoding='utf-8'))
    for index in range(198):
        value['memberships'].append(dict(
            nodeId='industry-us-semiconductor-equipment', symbol=f'SYN{index}',
            name=f'합성 {index}', relation='editorial-sample',
            sourceUrl='https://example.test/syn', verifiedOn=None, reviewNote='시험 자료'))
    path = tmp_path / 'v2-large.json'
    path.write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')
    monkeypatch.setattr(sector_catalog, 'CATALOG_V2', path)
    sector_catalog.clear_cache()
    days = _sessions(100)
    for symbol in ('AEHR', 'CLMB', *(f'SYN{index}' for index in range(198))):
        saved.rows[symbol] = make_row(symbol, days)
        for index, bar in enumerate(saved.rows[symbol]['frame']['candles']):
            price = 1234567890.1234567 + index
            bar.update(open=price, high=price + 2, low=price - 1,
                       close=price + .4, volume=987654321)
    payload = explorer.node_payload('sector-xlk', now=NOW)
    assert payload['page']['total'] == 200
    assert payload['bundle'] is None and payload['members']['breadth'] is None
    assert payload['bundleStatus'] == 'unavailable'
    assert payload['members']['evaluated'] is None
    assert payload['bundleReason'] == 'bundle-input-too-large'
    assert len(payload['assets']) == len(payload['rows']) == 20
    assert payload['etf']['metricStatus'] == 'ready'
    assert saved.engine_calls[-1]['bundles'] == {}
    assert set(saved.engine_calls[-1]['bars']) == {'IWM', 'XLK'}
    assert len(json.dumps(payload, ensure_ascii=False).encode()) < explorer.MAX_RESPONSE
    # 대표 ETF/비교 자료가 없어 bundle만 가능한 경우에도 표를 버리지 않는다.
    saved.rows['IWM'].update(status='missing', frame=None, reason='no-saved-frame')
    saved.engine_calls.clear()
    payload = explorer.node_payload('sector-xlk', now=NOW)
    assert payload['bundleReason'] == 'bundle-input-too-large'
    assert payload['engineStatus'] == 'not-needed' and saved.engine_calls == []
    assert len(payload['rows']) == 20 and all(row['status'] == 'ready' for row in payload['rows'])


def test_response_limit_uses_utf8_bytes_and_returns_no_partial_json(saved, monkeypatch):
    # 정확한 4MiB 경계와 유니코드 바이트 수를 검사한다.
    handler = Handler('/api/sector-explorer/v2/node?id=sector-xlk')
    payload = dict(note='가' * ((explorer.MAX_RESPONSE // 3) + 1))
    monkeypatch.setattr(explorer, 'node_payload', lambda *args, **kwargs: payload)
    assert explorer.handle(handler, lambda tf: 'yfinance')
    assert handler.sent[0] == 503
    assert handler.sent[1]['error'] == 'response-too-large'
    assert ('Cache-Control', 'no-store') in handler.sent[2]


def test_member_row_frame_is_confirmed_only_without_review_duplicate(saved):
    for symbol in ('AEHR', 'CLMB'):
        frame = saved.rows[symbol]['frame']
        frame['candles'].append(dict(frame['candles'][-1], time='2026-12-03'))
        frame['state'] = [dict(sigA='none') for _ in frame['candles']]
        frame['marks'] = dict(A=[dict(time='2026-12-03', side='entry')])
    payload = explorer.node_payload('sector-xlk', now=NOW)
    for row in payload['rows']:
        assert 'reviewFrame' not in row
        assert row['frame']['candles'][-1]['time'] == AS_OF
        assert len(row['frame']['state']) == len(saved.sessions)
        assert row['frame']['marks']['A'] == []


def test_twenty_member_page_with_full_indicator_history_stays_below_four_mib(saved, tmp_path, monkeypatch):
    import pandas as pd
    import signals
    value = json.loads(sector_catalog.CATALOG_V2.read_text(encoding='utf-8'))
    for index in range(18):
        value['memberships'].append(dict(
            nodeId='industry-us-semiconductor-equipment', symbol=f'SYN{index}',
            name=f'합성 {index}', relation='editorial-sample',
            sourceUrl='https://example.test/syn', verifiedOn=None, reviewNote='시험 자료'))
    path = tmp_path / 'v2-size.json'
    path.write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')
    monkeypatch.setattr(sector_catalog, 'CATALOG_V2', path)
    sector_catalog.clear_cache()
    days = _sessions(400)
    data = pd.DataFrame([dict(bar, t=bar['time']) for bar in make_row('SYN0', days)['frame']['candles']])
    actual = signals.frame(data, live=False)
    for code in ('IWM', 'XLK', 'AEHR', 'CLMB', *(f'SYN{index}' for index in range(18))):
        saved.rows[code] = make_row(code, days)
        saved.rows[code]['frame'].update({key: deepcopy(actual[key])
                                         for key in ('candles', 'state', 'lines', 'marks')})
    payload = explorer.node_payload('sector-xlk', now=NOW)
    assert len(payload['rows']) == len(payload['assets']) == 20
    assert all(len(row['frame']['candles']) == 400 and 'reviewFrame' not in row
               for row in payload['rows'])
    assert 'frame' not in payload['etf'] and len(payload['etf']['reviewFrame']['candles']) == 400
    size = len(json.dumps(payload, ensure_ascii=False, allow_nan=False).encode())
    print(f'최대 페이지 합성 응답: {size} 바이트 / {explorer.MAX_RESPONSE} 바이트')
    assert size < explorer.MAX_RESPONSE


def test_response_exact_four_mib_boundary(saved, monkeypatch):
    payload = dict(note='')
    overhead = len(json.dumps(payload, ensure_ascii=False).encode())
    payload['note'] = 'x' * (explorer.MAX_RESPONSE - overhead)
    monkeypatch.setattr(explorer, 'node_payload', lambda *args, **kwargs: payload)
    handler = Handler('/api/sector-explorer/v2/node?id=sector-xlk')
    assert explorer.handle(handler, lambda tf: 'yfinance') and handler.sent[0] == 200
    payload['note'] += 'x'
    handler = Handler('/api/sector-explorer/v2/node?id=sector-xlk')
    assert explorer.handle(handler, lambda tf: 'yfinance') and handler.sent[0] == 503


def test_positional_state_keeps_missing_slots(saved):
    frame = deepcopy(saved.rows['XLK']['frame'])
    frame['state'] = [None, dict(sigA='entry')] + [dict(sigA='none') for _ in range(62)]
    frame['candles'].append(dict(frame['candles'][-1], time='2026-12-03'))
    frame['state'].append(dict(sigA='exit'))
    result = explorer._review_frame(frame, AS_OF)
    assert len(result['state']) == 64 and result['state'][0] is None
    assert result['state'][1] == dict(sigA='entry')


def test_snapshot_ignores_future_basis_meta_and_dated_correction(saved):
    row = deepcopy(saved.rows['XLK'])
    frame = row['frame']
    frame['dailyBasisMeta'] = dict(basisTime='2026-12-03', adjustment=dict(basisFactor=1))
    frame['corrections'] = [dict(date='2026-12-03', old=100, new=101)]
    first = explorer._row_digest(row, AS_OF)
    frame['dailyBasisMeta']['adjustment']['basisFactor'] = .5
    frame['corrections'][0]['new'] = 200
    assert explorer._row_digest(row, AS_OF) == first
    frame['dailyBasisMeta'] = dict(
        basisTime=AS_OF, priceScaleVerified=True, adjustment=dict(basisFactor=1),
        session=dict(calendar='regular', tz='America/New_York', state='closed',
                     sessionDate=AS_OF, checkedAt=NOW.isoformat()))
    first = explorer._row_digest(row, AS_OF)
    frame['dailyBasisMeta']['session'].update(state='pre', sessionDate='2026-12-03',
                                            checkedAt=(NOW + timedelta(hours=10)).isoformat())
    assert explorer._row_digest(row, AS_OF) == first


def test_partly_missing_sample_keeps_real_evaluation_denominator(saved):
    saved.rows['CLMB'].update(status='missing', frame=None, reason='no-saved-frame')
    payload = explorer.node_payload('sector-xlk', now=NOW)
    assert payload['members']['registered'] == 2 and payload['members']['evaluated'] == 1
    assert payload['members']['breadth'] is None
    assert payload['bundle']['summary']['pairedEvaluated'] == 1
    assert payload['bundle']['summary']['breadthChange'] is None
