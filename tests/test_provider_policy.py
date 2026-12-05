"""봉 자료 Yahoo 기본 정책·명시적 Toss 호환·캐시 격리를 검증한다."""
import io
import json
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from types import SimpleNamespace
import pytest
import serve_dashboard as server
import toss_market
import market_cache
import pattern_service


@pytest.mark.parametrize('config', [None, '{}', '{잘못된 형식',
                                  '{"marketProvider":"invalid","h4Provider":"invalid"}'])
def test_clean_install_defaults_all_candles_to_yahoo(monkeypatch, tmp_path, config):
    monkeypatch.setattr(server, 'ROOT', tmp_path)
    monkeypatch.delenv('CHART_MARKET_PROVIDER', raising=False)
    monkeypatch.delenv('CHART_H4_PROVIDER', raising=False)
    if config is not None:
        (tmp_path/'.local.json').write_text(config)
    assert server._provider_choice('D') == 'yfinance'
    assert server._provider_choice('H4') == 'yfinance'


@pytest.mark.parametrize('tf,key,env', [('D','marketProvider','CHART_MARKET_PROVIDER'),
                                     ('H4','h4Provider','CHART_H4_PROVIDER')])
@pytest.mark.parametrize('provider', ['auto', 'toss', 'yfinance'])
def test_explicit_local_and_environment_overrides_remain_compatible(monkeypatch, tmp_path, tf, key, env, provider):
    monkeypatch.setattr(server, 'ROOT', tmp_path)
    monkeypatch.delenv(env, raising=False)
    (tmp_path/'.local.json').write_text(json.dumps({key:provider}))
    assert server._provider_choice(tf) == provider
    override = 'yfinance' if provider != 'yfinance' else 'toss'
    monkeypatch.setenv(env, override)
    assert server._provider_choice(tf) == override
    monkeypatch.setenv(env, 'invalid')
    assert server._provider_choice(tf) == 'yfinance'


def test_yahoo_daily_never_resolves_or_collects_toss(monkeypatch):
    import toss_catalog
    monkeypatch.setattr(server, '_provider_choice', lambda tf: 'yfinance')
    monkeypatch.setattr(toss_market, 'enabled', lambda: True)
    def forbidden(*a, **kw):
        pytest.fail('Yahoo 일봉에서 Toss 요청 금지')
    monkeypatch.setattr(toss_market.CLIENT, 'get', forbidden)
    monkeypatch.setattr(toss_catalog, 'resolve', forbidden)
    monkeypatch.setattr(server, 'lookup', lambda code, force=False: ({'source':'yfinance','symbol':code}, {}))
    monkeypatch.setattr(server, '_with_meta', lambda payload, cache: payload)
    monkeypatch.setattr(market_cache, 'enabled', lambda: False)
    monkeypatch.setattr(pattern_service, 'attach_evidence', lambda payload: payload)
    assert server.market_lookup('005930.KS')['source'] == 'yfinance'


def test_yahoo_cache_key_cannot_reuse_toss_snapshot(monkeypatch):
    calls=[]
    def lookup(provider, symbol, tf, fn, force, **kw):
        calls.append((provider,symbol,tf))
        return {'source':provider,'cacheHit':True,'cacheAge':0,'stale':False}
    monkeypatch.setattr(market_cache,'enabled',lambda:True)
    monkeypatch.setattr(market_cache,'services',lambda:SimpleNamespace(lookup=lookup))
    monkeypatch.setattr(server,'_provider_choice',lambda tf:'yfinance')
    monkeypatch.setattr(toss_market,'enabled',lambda:True)
    monkeypatch.setattr(server,'_with_meta',lambda payload, cache:payload)
    monkeypatch.setattr(pattern_service,'attach',lambda payload:payload)
    assert server.market_lookup('AAPL')['source']=='yfinance'
    assert calls==[('yfinance','AAPL','D')]


@pytest.mark.parametrize('tf', ['M5', 'M15', 'M30', 'H1', 'H2', 'H4'])
@pytest.mark.parametrize('shared', [False, True])
def test_default_intraday_uses_yahoo_without_toss_resolution(monkeypatch, tmp_path, tf, shared):
    import toss_catalog
    monkeypatch.setattr(server, 'ROOT', tmp_path)
    monkeypatch.delenv('CHART_H4_PROVIDER', raising=False)
    monkeypatch.setattr(toss_market, 'enabled', lambda: True)
    def forbidden(*a, **kw):
        pytest.fail('기본 Yahoo 분봉에서 Toss 봉·종목 요청 금지')
    monkeypatch.setattr(toss_catalog, 'resolve', forbidden)
    monkeypatch.setattr(toss_market.CLIENT, 'get', forbidden)
    monkeypatch.setattr(server, '_toss_intraday', forbidden)
    monkeypatch.setattr(server, 'intraday', lambda code, tf: {'source':'yfinance','tf':tf})
    monkeypatch.setattr(server, '_with_meta', lambda payload, cache: payload)
    monkeypatch.setattr(market_cache, 'enabled', lambda: shared)
    monkeypatch.setattr(pattern_service, 'attach', lambda payload: payload)
    monkeypatch.setattr(pattern_service, 'attach_evidence', lambda payload: payload)
    calls = []
    def lookup(provider, symbol, timeframe, collect, force, **kw):
        calls.append((provider, symbol, timeframe))
        return {**collect(force), 'cacheHit':False, 'cacheAge':0, 'stale':False}
    monkeypatch.setattr(market_cache, 'services', lambda: SimpleNamespace(lookup=lookup))
    assert server.market_intraday('AAPL', tf) == ({'source':'yfinance','tf':tf,
        'cacheHit':False,'cacheAge':0,'stale':False} if shared else {'source':'yfinance','tf':tf})
    assert calls == ([('yfinance','AAPL',tf)] if shared else [])


@pytest.mark.parametrize('tf', ['D', 'M5', 'M15', 'M30', 'H1', 'H2', 'H4'])
def test_provider_switch_keeps_persistent_snapshots_separate(monkeypatch, tmp_path, tf):
    import toss_catalog
    svc = market_cache.MarketCache(tmp_path/'cache.sqlite3')
    monkeypatch.setattr(market_cache, 'enabled', lambda: True)
    monkeypatch.setattr(market_cache, 'services', lambda: svc)
    monkeypatch.setattr(toss_market, 'enabled', lambda: True)
    monkeypatch.setattr(toss_catalog, 'resolve', lambda code: code)
    monkeypatch.setattr(server, '_with_meta', lambda payload, cache: payload)
    monkeypatch.setattr(pattern_service, 'attach', lambda payload: payload)
    monkeypatch.setattr(server, '_toss_intraday', lambda *a, **kw: pytest.fail('Toss 재수집 금지'))
    yahoo_calls = []
    def yahoo(code, tf='D'):
        yahoo_calls.append((code,tf))
        return dict(source='yfinance', symbol=code, tf=tf, candles=[{'time':1,'close':2}],
                    fetchedAt=server._utcnow_iso())
    monkeypatch.setattr(server, 'intraday', yahoo)
    monkeypatch.setattr(server, '_market_lookup', lambda code, force=False: yahoo(code))
    try:
        svc.store.put(svc.key('toss','AAPL',tf),
                      dict(source='toss',symbol='AAPL',tf=tf,candles=[{'time':1,'close':99}],
                           dataRevision='toss-original', fetchedAt=server._utcnow_iso()))
        env = 'CHART_MARKET_PROVIDER' if tf == 'D' else 'CHART_H4_PROVIDER'
        request = (lambda: server.market_lookup('AAPL')) if tf == 'D' else (lambda: server.market_intraday('AAPL',tf))
        monkeypatch.setenv(env, 'auto')
        assert request()['source'] == 'toss'
        assert not yahoo_calls
        monkeypatch.setenv(env, 'yfinance')
        fresh = request()
        assert fresh['source'] == 'yfinance' and not fresh['cacheHit']
        assert fresh['candles'][0]['close'] == 2
        assert request()['cacheHit'] and len(yahoo_calls) == 1
        assert svc.store.get(svc.key('toss','AAPL',tf))['candles'][0]['close'] == 99
    finally:
        svc.close()


@pytest.mark.parametrize('configured', [False, True])
def test_provider_capabilities_report_yahoo_defaults_and_independent_realtime(monkeypatch, tmp_path, configured):
    monkeypatch.setattr(server, 'ROOT', tmp_path)
    monkeypatch.delenv('CHART_MARKET_PROVIDER', raising=False)
    monkeypatch.delenv('CHART_H4_PROVIDER', raising=False)
    monkeypatch.setattr(toss_market, 'enabled', lambda: configured)
    handler = object.__new__(server.H)
    handler.path = '/api/market-provider'
    handler.wfile = io.BytesIO()
    handler.send_response = lambda status: setattr(handler, 'status', status)
    handler.send_header = lambda *a: None
    handler.end_headers = lambda: None
    handler.do_GET()
    payload = json.loads(handler.wfile.getvalue())
    assert handler.status == 200
    assert payload['dailyProvider'] == payload['intradayProvider'] == 'yfinance'
    assert payload['realtime'] is configured
    assert payload['provider'] == ('toss' if configured else 'yfinance')
    assert payload['realtimeScope'] == 'all'
    # 2026-12-02: 실시간 범위를 넓혀도 봉 공급처 선택은 그대로 Yahoo다.
    assert payload['dailyProvider'] == payload['intradayProvider'] == 'yfinance'


def test_metadata_uses_explicit_source_session(monkeypatch):
    calls=[]
    monkeypatch.setattr(server,'market_session',lambda symbol, **kw:calls.append((symbol,kw)) or {'state':'closed'})
    monkeypatch.setattr(server,'judgment_metadata',lambda payload,*a,**kw:payload)
    server._with_meta({'symbol':'AAPL','source':'yfinance'}, {})
    assert calls==[('AAPL',{'source':'yfinance'})]
