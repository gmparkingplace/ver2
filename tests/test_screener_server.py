"""서버 검색 보완 시험: 합성 저장 DB와 명시 수집 경로의 격리."""
import json
from pathlib import Path
import sqlite3
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import screener_data as screener
import serve_dashboard as server
from test_screener_data import dt, fixture_frame


def test_disk_only_ignores_old_version_toss_and_other_timeframes(monkeypatch, tmp_path):
    path=tmp_path/'logs'/'market-cache.sqlite3'
    path.parent.mkdir()
    db=sqlite3.connect(path)
    db.execute('PRAGMA user_version=2')
    db.execute('CREATE TABLE entries (key TEXT PRIMARY KEY, value TEXT)')
    version=market_cache.current_version()
    for key in ['toss|CLMB|D|adjusted|'+version, 'yfinance|CLMB|W|adjusted|'+version,
                'yfinance|CLMB|D|adjusted|old']:
        db.execute('INSERT INTO entries VALUES (?,?)',(key,json.dumps(fixture_frame())))
    db.commit()
    db.close()
    monkeypatch.setattr(market_cache,'ROOT',tmp_path)
    monkeypatch.setattr(market_cache,'current_version',lambda:version)
    monkeypatch.setattr(market_cache,'_INSTANCE',None)
    monkeypatch.setattr(market_cache,'enabled',lambda:True)
    monkeypatch.setattr(market_cache,'services',lambda:pytest.fail('읽기 서비스 생성 금지'))
    before=path.read_bytes()
    result=screener.frames(['CLMB'],now=dt('2026-11-30T15:00:00Z'))
    assert result['rows'][0]['status']=='missing'
    assert path.read_bytes()==before


def test_fresh_get_works_from_disk_without_service_creation(monkeypatch, tmp_path):
    path=tmp_path/'cache.sqlite3'
    version=market_cache.current_version()
    db=sqlite3.connect(path)
    db.execute('PRAGMA user_version=2')
    db.execute('CREATE TABLE entries (key TEXT PRIMARY KEY, value TEXT)')
    db.execute('INSERT INTO entries VALUES (?,?)',
        ('yfinance|CLMB|D|adjusted|'+version,json.dumps(fixture_frame())))
    db.commit()
    db.close()
    monkeypatch.setattr(market_cache,'_INSTANCE',None)
    monkeypatch.setattr(market_cache,'enabled',lambda:True)
    monkeypatch.setattr(market_cache,'services',lambda:pytest.fail('서비스 생성 금지'))
    read=market_cache.read_snapshot
    monkeypatch.setattr(market_cache,'read_snapshot',lambda *args:read(*args,path=path))
    result=screener.frames(['CLMB','IWM'],now=dt('2026-11-30T15:00:00Z'))
    assert [row['status'] for row in result['rows']]==['ready','missing']
    assert market_cache._INSTANCE is None


def test_malformed_cache_isolated_from_valid_symbol(monkeypatch):
    bad=fixture_frame('BAD')
    bad['state']=None
    monkeypatch.setattr(market_cache,'enabled',lambda:True)
    monkeypatch.setattr(market_cache,'read_snapshot',lambda provider,code,tf:
        bad if code=='BAD' else fixture_frame(code))
    result=screener.frames(['BAD','CLMB'],now=dt('2026-11-30T15:00:00Z'))
    assert [row['status'] for row in result['rows']]==['cache-error','ready']


def test_successful_selected_yahoo_chart_reused_without_provider(monkeypatch):
    import toss_market
    monkeypatch.setattr(market_cache,'enabled',lambda:False)
    monkeypatch.setattr(server,'lookup',lambda code,force=False:(fixture_frame(code),{}))
    monkeypatch.setattr(server,'_with_meta',lambda payload,cache:payload)
    monkeypatch.setattr(toss_market,'enabled',lambda:pytest.fail('Yahoo에서 Toss 설정 확인 금지'))
    screener._MEMORY.clear()
    assert server._market_lookup('CLMB')['symbol']=='CLMB'
    monkeypatch.setattr(server,'lookup',lambda *a,**kw:pytest.fail('GET Yahoo 요청 금지'))
    assert screener.frames(['CLMB'],now=dt('2026-11-30T15:00:00Z'))['rows'][0]['status']=='ready'


def test_duplicate_window_expires_and_failure_releases_lock(monkeypatch):
    screener._LAST_PREPARE.clear()
    tick=[10.0]
    monkeypatch.setattr(screener,'monotonic',lambda:tick[0])
    checked=dt('2026-11-30T15:00:00Z')
    screener.prepare('CLMB','yfinance',fixture_frame,checked)
    tick[0]=12.999
    with pytest.raises(screener.RequestError) as error:
        screener.prepare('CLMB','yfinance',fixture_frame,checked)
    assert error.value.status==429
    tick[0]=13.0
    assert screener.prepare('CLMB','yfinance',fixture_frame,checked)['rows'][0]['status']=='ready'
    with pytest.raises(screener.RequestError):
        screener.prepare('BAD','yfinance',lambda code:(_ for _ in ()).throw(RuntimeError('secret')),checked)
    assert screener.prepare('IWM','yfinance',fixture_frame,checked)['rows'][0]['status']=='ready'
