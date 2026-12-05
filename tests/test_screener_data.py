"""합성 일봉/임시 DB/루프백 요청만 사용하며 외부 공급처를 호출하지 않는다."""
from copy import deepcopy
from datetime import datetime, timezone
import http.client
import json
from pathlib import Path
import sqlite3
import sys
import threading
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import screener_data as screener
import serve_dashboard as server
import time_contract
import toss_market


def dt(value):
    return datetime.fromisoformat(value.replace('Z', '+00:00'))


def fixture_frame(symbol='CLMB', fetched='2026-11-27T18:31:00Z', dates=None):
    dates = dates or ['2026-11-25', '2026-11-27']
    return dict(symbol=symbol, source='yfinance', fetchedAt=fetched,
                candles=[dict(time=day, open=10, high=12, low=9, close=11, volume=100) for day in dates],
                state=[dict(rsi14=50) for _ in dates], lines={'sma20': []}, marks={'A': []},
                weekly={'private': True}, monthly={'private': True}, trades={'private': True},
                patterns={'private': True}, account={'private': True},
                dataRevision='original-revision', dailyBasisMeta={'factorKnown': True},
                dataWarnings=['합성 경고'], correctionHistory=[{'date': '2026-11-25'}])


@pytest.fixture(autouse=True)
def isolated(monkeypatch):
    screener._MEMORY.clear()
    screener._LAST_PREPARE.clear()
    monkeypatch.setattr(market_cache, '_INSTANCE', None)
    def forbidden(*args, **kwargs):
        pytest.fail('합성 시험에서 외부 요청·자동 수집 금지')
    monkeypatch.setattr(server.yf, 'Ticker', forbidden)
    monkeypatch.setattr(toss_market.CLIENT, 'get', forbidden)
    monkeypatch.setattr(toss_market, 'enabled', forbidden)
    monkeypatch.setattr(server, 'market_context', forbidden)


@pytest.mark.parametrize('value,normalized', [('clmb','CLMB'), ('005930','005930.KS'),
                                              ('btc','BTC-USD'), ('BRK-B','BRK-B'), ('^GSPC','^GSPC')])
def test_single_symbol_normalization(value, normalized):
    assert screener.symbol(value) == normalized


@pytest.mark.parametrize('value', ['', 'CLMB,IWM', 'A B', '../A', 'https://a', ['A'],
                                   None, 'a'*25, '삼성전자', 'A\nB', 'A/B', 'A&force=1'])
def test_strict_single_symbol(value):
    with pytest.raises(screener.RequestError):
        screener.symbol(value)


def test_query_limit_and_duplicates():
    assert screener.codes_from_query('codes=clmb,IWM,CLMB,005930') == ['CLMB','IWM','005930.KS']
    assert len(screener.codes_from_query('codes=' + ','.join('A'+str(i) for i in range(20)))) == 20
    for query in ['codes=' + ','.join('A'+str(i) for i in range(21)),
                  'codes=A&codes=B', 'codes=', '', 'codes=A&force=1', 'codes=A,,B', 'x'*1025]:
        with pytest.raises(screener.RequestError):
            screener.codes_from_query(query)


@pytest.mark.parametrize('now,expected', [
    ('2026-11-27T17:59:00Z', '2026-11-25'),  # 추수감사절 다음 단축장 장중
    ('2026-11-27T18:00:00Z', '2026-11-25'),
    ('2026-11-27T18:29:59Z', '2026-11-25'),
    ('2026-11-27T18:30:00Z', '2026-11-27'),
    ('2026-11-26T22:00:00Z', '2026-11-25'),  # 휴일
    ('2026-11-28T14:00:00Z', '2026-11-27'),  # 주말
    ('2026-11-30T14:31:00Z', '2026-11-27'),  # 다음 장중
    ('2026-11-30T21:29:59Z', '2026-11-27'),
    ('2026-11-30T21:30:00Z', '2026-11-30'),
])
def test_local_us_holiday_short_session_and_buffer(now, expected):
    assert screener.expected_date('CLMB', dt(now)) == expected


@pytest.mark.parametrize('now,expected', [('2026-11-28T00:29:59Z','2026-11-26'),
                                         ('2026-11-28T00:30:00Z','2026-11-27')])
def test_coin_utc_boundary(now, expected):
    assert screener.expected_date('BTC-USD', dt(now)) == expected


def test_kr_regular_close():
    assert screener.expected_date('005930.KS', dt('2026-11-27T06:59:59Z')) == '2026-11-26'
    assert screener.expected_date('005930.KS', dt('2026-11-27T07:00:00Z')) == '2026-11-27'


def test_ready_preserves_original_source_time_and_metadata():
    original = fixture_frame()
    frozen = deepcopy(original)
    result = screener.row('CLMB', original, dt('2026-11-30T15:00:00Z'))
    assert result['status'] == 'ready'
    assert result['expectedDate'] == result['frame']['lastConfirmedTime'] == '2026-11-27'
    assert result['frame']['fetchedAt'] == original['fetchedAt']
    assert result['frame']['source'] == 'yfinance'
    for key in ('dataRevision','dailyBasisMeta','dataWarnings','correctionHistory','candles','state','lines','marks'):
        assert result['frame'][key] == original[key]
    assert not {'weekly','monthly','trades','patterns','account'} & result['frame'].keys()
    assert original == frozen


@pytest.mark.parametrize('fetched,status', [('2026-11-27T18:29:59Z','unconfirmed'),
                                           ('2026-11-27T18:30:00Z','ready'),
                                           ('2026-12-01T00:00:00Z','unconfirmed'),
                                           (None,'unconfirmed'), ('bad','unconfirmed')])
def test_original_fetch_must_follow_close_plus_buffer(fetched, status):
    result = screener.row('CLMB', fixture_frame(fetched=fetched), dt('2026-11-30T15:00:00Z'))
    assert result['status'] == status
    assert result['frame']['fetchedAt'] == fetched


def test_intraday_and_buffer_use_previous_confirmed_bar():
    payload = fixture_frame(fetched='2026-11-30T21:15:00Z', dates=['2026-11-27','2026-11-30'])
    result = screener.row('CLMB', payload, dt('2026-11-30T21:20:00Z'))
    assert result['status'] == 'ready'
    assert result['frame']['lastConfirmedTime'] == result['expectedDate'] == '2026-11-27'
    assert screener.row('CLMB', payload, dt('2026-11-30T21:30:00Z'))['status'] == 'unconfirmed'


def test_coin_confirmation_uses_utc_and_original_fetch():
    payload = fixture_frame('BTC-USD', '2026-11-28T00:30:00Z')
    result = screener.row('BTC-USD', payload, dt('2026-11-28T05:00:00Z'))
    assert result['status'] == 'ready' and result['expectedDate'] == '2026-11-27'
    payload['fetchedAt'] = '2026-11-28T00:29:59Z'
    assert screener.row('BTC-USD', payload, dt('2026-11-28T05:00:00Z'))['status'] == 'unconfirmed'


def test_missing_stale_and_unknown_calendar(monkeypatch):
    now = dt('2026-11-30T15:00:00Z')
    assert screener.row('CLMB', None, now)['status'] == 'missing'
    stale = fixture_frame(dates=['2026-11-25'])
    result = screener.row('CLMB', stale, now)
    assert result['status'] == 'stale' and result['frame']['lastConfirmedTime'] == '2026-11-25'
    assert result['expectedDate'] == '2026-11-27'
    monkeypatch.setattr(screener, 'calendar_days', lambda *a, **kw: (_ for _ in ()).throw(ValueError('unavailable')))
    result = screener.row('CLMB', fixture_frame(), now)
    assert result['status'] == 'calendar' and result['expectedDate'] is None
    assert result['frame']['fetchedAt'] == fixture_frame()['fetchedAt']


@pytest.mark.parametrize('provider', ['auto','toss'])
def test_nondefault_mode_is_unsupported_without_touching_cache(monkeypatch, provider):
    monkeypatch.setattr(market_cache, 'enabled', lambda: pytest.fail('공급처 미지원이면 캐시도 조회하지 않음'))
    response = screener.frames(['CLMB','IWM'], provider, dt('2026-11-30T15:00:00Z'))
    assert all(row['status'] == 'unsupported' for row in response['rows'])
    with pytest.raises(screener.RequestError) as error:
        screener.prepare('CLMB', provider, lambda code: pytest.fail('미지원 수집 금지'))
    assert error.value.status == 409


def test_memory_is_bounded_and_accepts_only_yahoo_daily():
    for index in range(70):
        screener.remember(fixture_frame('A'+str(index)))
    assert len(screener._MEMORY) == 64 and 'A0' not in screener._MEMORY
    for update in ({'source':'toss'}, {'tf':'H4'}):
        screener.remember({**fixture_frame(), **update})
    assert 'CLMB' not in screener._MEMORY


def test_get_is_read_only_and_rows_fail_independently(monkeypatch):
    monkeypatch.setattr(market_cache, 'enabled', lambda: True)
    monkeypatch.setattr(market_cache, 'services', lambda: pytest.fail('GET 서비스 생성 금지'))
    def read(provider, code, tf):
        assert (provider,tf) == ('yfinance','D')
        if code == 'BAD':
            raise ValueError('비밀 오류')
        return fixture_frame(code) if code != 'NONE' else None
    monkeypatch.setattr(market_cache, 'read_snapshot', read)
    result = screener.frames(['CLMB','BAD','NONE','IWM'], now=dt('2026-11-30T15:00:00Z'))
    assert [row['status'] for row in result['rows']] == ['ready','cache-error','missing','ready']
    assert '비밀' not in json.dumps(result)
    assert result['checkedAt'] == '2026-11-30T15:00:00+00:00'


def test_exact_current_key_read_only_disk_and_no_creation(monkeypatch, tmp_path):
    monkeypatch.setattr(market_cache, 'services', lambda: pytest.fail('GET 서비스 생성 금지'))
    path = tmp_path/'cache.sqlite3'
    assert market_cache.read_snapshot('yfinance','CLMB','D',path) is None
    assert not path.exists()
    key = '|'.join(('yfinance','CLMB','D','adjusted',market_cache.current_version()))
    db = sqlite3.connect(path)
    db.execute('CREATE TABLE entries (key TEXT PRIMARY KEY, value TEXT)')
    db.execute('PRAGMA user_version=2')
    for entry_key, value in [(key, fixture_frame()), (key.replace('yfinance','toss'), {'wrong':True}),
                             (key.rsplit('|',1)[0]+'|old-version', {'wrong':True})]:
        db.execute('INSERT INTO entries VALUES (?,?)', (entry_key,json.dumps(value)))
    db.commit()
    db.close()
    before = path.read_bytes()
    assert market_cache.read_snapshot('yfinance','CLMB','D',path)['symbol'] == 'CLMB'
    assert market_cache.read_snapshot('yfinance','IWM','D',path) is None
    assert path.read_bytes() == before
    assert sorted(item.name for item in tmp_path.iterdir()) == ['cache.sqlite3']
    db = sqlite3.connect(path)
    db.execute('PRAGMA user_version=1')
    db.close()
    with pytest.raises(ValueError):
        market_cache.read_snapshot('yfinance','CLMB','D',path)
    assert sorted(item.name for item in tmp_path.iterdir()) == ['cache.sqlite3']


def test_opened_service_read_never_schedules_or_writes(monkeypatch):
    observed=[]
    class Store:
        def get(self, key):
            observed.append(key)
            return fixture_frame()
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(store=Store(),
        key=lambda *parts: '|'.join(parts)+'|adjusted|current'))
    assert market_cache.read_snapshot('yfinance','CLMB','D')['symbol'] == 'CLMB'
    assert observed == ['yfinance|CLMB|D|adjusted|' + market_cache.current_version()]


def test_prepare_one_at_a_time_duplicate_and_redacted_failure():
    started, release = threading.Event(), threading.Event()
    results=[]
    def collect(code):
        started.set()
        assert release.wait(3)
        return fixture_frame(code)
    worker = threading.Thread(target=lambda: results.append(screener.prepare('CLMB','yfinance',collect,
        dt('2026-11-30T15:00:00Z'))))
    worker.start()
    try:
        assert started.wait(2)
        with pytest.raises(screener.RequestError) as error:
            screener.prepare('IWM','yfinance',lambda code: pytest.fail('동시 준비 금지'))
        assert error.value.status == 409
    finally:
        release.set()
        worker.join(3)
    assert results[0]['rows'][0]['status'] == 'ready'
    screener.prepare('IWM','yfinance',fixture_frame,dt('2026-11-30T15:00:00Z'))
    with pytest.raises(screener.RequestError) as error:
        screener.prepare('CLMB','yfinance',lambda code: pytest.fail('3초 내 재준비 금지'))
    assert error.value.status == 429
    with pytest.raises(screener.RequestError) as error:
        screener.prepare('FAIL','yfinance',lambda code: (_ for _ in ()).throw(ValueError('secret token=hidden')))
    assert error.value.status == 503 and 'hidden' not in str(error.value)


@pytest.mark.parametrize('shared', [False,True])
def test_prepare_reuses_yahoo_and_shared_collection_only(monkeypatch, shared):
    calls=[]
    monkeypatch.setattr(market_cache,'enabled',lambda:shared)
    monkeypatch.setattr(server,'lookup',lambda code,force=False: calls.append(('yahoo',code,force)) or
        (fixture_frame(code),{}))
    monkeypatch.setattr(server,'_with_meta',lambda payload,cache:payload)
    def collect(provider, code, tf, fn, force, **kwargs):
        assert kwargs == {'background':True}
        calls.append(('shared',provider,code,tf,force))
        return fn(force)
    monkeypatch.setattr(market_cache,'services',lambda:SimpleNamespace(lookup=collect))
    result=server.prepare_screener('CLMB')
    assert result['source']=='yfinance'
    assert calls == ([('shared','yfinance','CLMB','D',True)] if shared else []) + [('yahoo','CLMB',True)]


@pytest.fixture
def http_server(monkeypatch):
    calls=[]
    monkeypatch.setattr(server,'prepare_screener',lambda code:calls.append(code) or fixture_frame(code))
    monkeypatch.setattr(screener,'datetime',SimpleNamespace(now=lambda zone:dt('2026-11-30T15:00:00Z')))
    app = server.LocalThreadingHTTPServer(('127.0.0.1',0), server.H)
    worker=threading.Thread(target=app.serve_forever,daemon=True)
    worker.start()
    try:
        yield app.server_port,calls
    finally:
        app.shutdown()
        app.server_close()
        worker.join(2)


def request(port, method, path, body=None, headers=None):
    client=http.client.HTTPConnection('127.0.0.1',port,timeout=3)
    try:
        client.request(method,path,body=body,headers=headers or {})
        response=client.getresponse()
        raw=response.read()
        try:
            payload=json.loads(raw)
        except ValueError:
            payload={}
        return response.status,dict(response.getheaders()),payload
    finally:
        client.close()


def test_real_get_never_collects_and_post_only_selected_symbol(http_server):
    port,calls=http_server
    status,headers,payload=request(port,'GET','/api/screener/frames?codes=clmb,IWM')
    assert status==200 and calls==[] and headers['Cache-Control']=='no-store'
    assert [row['status'] for row in payload['rows']]==['missing','missing']
    status,_,payload=request(port,'POST','/api/screener/prepare',json.dumps({'symbol':'clmb'}),
        {'Content-Type':'application/json','X-Chart-Screener':'1'})
    assert status==200 and calls==['CLMB']
    assert payload['rows'][0]['status']=='ready' and len(payload['rows'])==1
    assert payload['checkedAt']=='2026-11-30T15:00:00+00:00'
    status,_,payload=request(port,'GET','/api/screener/frames?codes=CLMB,IWM')
    assert status==200 and calls==['CLMB']
    assert [row['status'] for row in payload['rows']]==['ready','missing']
    assert request(port,'POST','/api/screener/prepare',json.dumps({'symbol':'CLMB'}),
        {'Content-Type':'application/json','X-Chart-Screener':'1'})[0]==429
    assert calls==['CLMB']


@pytest.mark.parametrize('body,headers,status', [
    ('{"symbol":"CLMB"}',{'Content-Type':'application/json'},403),
    ('{"symbol":"CLMB"}',{'X-Chart-Screener':'1'},415),
    ('{"symbol":"CLMB,IWM"}',{'Content-Type':'application/json','X-Chart-Screener':'1'},400),
    ('{"symbol":["CLMB"]}',{'Content-Type':'application/json','X-Chart-Screener':'1'},400),
    ('{"symbol":"CLMB","force":true}',{'Content-Type':'application/json','X-Chart-Screener':'1'},400),
    ('{bad',{'Content-Type':'application/json','X-Chart-Screener':'1'},400),
    ('{"symbol":"CLMB","symbol":"IWM"}',{'Content-Type':'application/json','X-Chart-Screener':'1'},400),
    ('x'*257,{'Content-Type':'application/json','X-Chart-Screener':'1'},413),
])
def test_real_post_validation(http_server,body,headers,status):
    port,calls=http_server
    assert request(port,'POST','/api/screener/prepare',body,headers)[0]==status
    assert calls==[]


def test_real_methods_and_loopback_boundary(http_server):
    port,calls=http_server
    assert request(port,'GET','/api/screener/prepare')[0]==405
    assert request(port,'PUT','/api/screener/prepare')[0]==405
    assert request(port,'POST','/api/screener/frames?codes=CLMB')[0]==405
    assert request(port,'GET','/api/screener/frames?codes=CLMB',headers={'Origin':'https://external.example'})[0]==403
    assert request(port,'POST','/api/screener/prepare','{"symbol":"CLMB"}',
        {'Content-Type':'application/json','X-Chart-Screener':'1','Host':'external.example'})[0]==403
    assert request(port,'GET','/api/screener/frames?codes='+','.join(['A']*21))[0]==400
    assert calls==[]


@pytest.mark.parametrize('provider', ['auto','toss'])
def test_real_unsupported_mode_never_collects(http_server,monkeypatch,provider):
    port,calls=http_server
    monkeypatch.setattr(server,'_provider_choice',lambda tf:provider)
    status,_,payload=request(port,'GET','/api/screener/frames?codes=CLMB,IWM')
    assert status==200 and all(row['status']=='unsupported' for row in payload['rows'])
    assert request(port,'POST','/api/screener/prepare','{"symbol":"CLMB"}',
        {'Content-Type':'application/json','X-Chart-Screener':'1'})[0]==409
    assert calls==[]


def test_real_prepare_failure_redacts_supplier_error(http_server,monkeypatch):
    port,calls=http_server
    monkeypatch.setattr(server,'prepare_screener',lambda code:(_ for _ in ()).throw(ValueError('token=secret /home/private')))
    status,_,payload=request(port,'POST','/api/screener/prepare','{"symbol":"CLMB"}',
        {'Content-Type':'application/json','X-Chart-Screener':'1'})
    assert status==503
    assert payload=={'error':'prepare-unavailable','kind':'prepare-unavailable'}
