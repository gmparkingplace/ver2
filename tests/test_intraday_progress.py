"""분봉 진행도 계약: 외부 요청·인증·소켓 없이 실제 처리 경로를 검사한다."""
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
from datetime import datetime, timezone
import io
import json
from pathlib import Path
import sys
from threading import Event, Thread
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import serve_dashboard as server
import toss_market
from market_store import MarketStore, revision
from minute_collection import MinuteCollection
from request_scheduler import CollectionDeferred
from toss_market import TossError

NOW = 1794667200
TZ = 'America/New_York'


def rows_at(stamp, count=3):
    return [dict(t=stamp+i*60, open=10, high=11, low=9, close=10, volume=1)
            for i in range(count)]


def seeded(collector, rows=None):
    rows = rows or rows_at(NOW-86400)+rows_at(NOW)
    value = dict(rows=rows, fetchedAt=datetime.fromtimestamp(NOW, timezone.utc).isoformat(),
                 dataRevision=revision(rows), history={'pages': 2}, fullRefreshAt=NOW)
    collector._put(collector._key('NVDA', TZ), value)
    return value


def fail_call(*args, **kwargs):
    pytest.fail('진행도 조회가 수집·인증·서비스 생성 경로를 호출함')


def test_unknown_does_not_guess_ready_from_saved_history():
    collector = MinuteCollection(None, clock=lambda: NOW)
    seeded(collector)
    out = collector.status('NVDA', TZ)
    assert out == dict(symbol='NVDA', timeframe='H4', status='unknown', pages=0,
                       rows=0, bars=0, targetBars=260, updatedAt=None, cacheAvailable=True)
    assert collector.progress == {}


def test_status_never_acquires_collection_lock_or_waits_for_provider(tmp_path, monkeypatch):
    store = MarketStore(tmp_path / 'minutes.db')
    collector = MinuteCollection(None, store, clock=lambda: NOW)
    entered, release = Event(), Event()
    first = rows_at(NOW-86400)+rows_at(NOW)
    cursor = datetime.fromtimestamp(NOW-172800, timezone.utc).isoformat()
    calls = []

    def page(symbol, tz, before=None):
        calls.append(before)
        if len(calls) == 1:
            return first, cursor
        entered.set()
        assert release.wait(3)
        raise TossError('network-or-timeout')

    monkeypatch.setattr(collector, '_page', page)
    try:
        with ThreadPoolExecutor(1) as pool:
            future = pool.submit(collector.minute, 'NVDA', TZ)
            assert entered.wait(1)
            # A daemon reader and bounded join make a lock regression fail
            # cleanly rather than deadlocking the test process.
            result = []
            reader = Thread(target=lambda: result.append(collector.status('NVDA', TZ)), daemon=True)
            reader.start()
            reader.join(.5)
            try:
                assert not reader.is_alive(), '진행도 조회가 장시간 수집 잠금을 기다림'
                out = result[0]
                assert out['status'] == 'collecting' and out['pages'] == 1
                assert out['rows'] == 6 and out['bars'] == 1
                assert out['targetBars'] == 260 and out['updatedAt']
                assert not out['cacheAvailable']
                assert store.get(collector._key('NVDA', TZ)) is None
                assert len(calls) == 2
                out['status'] = 'changed'
                assert collector.status('NVDA', TZ)['status'] == 'collecting'
            finally:
                release.set()
                reader.join(1)
            with pytest.raises(TossError):
                future.result(timeout=1)
        failed = collector.status('NVDA', TZ)
        assert failed['status'] == 'error' and failed['error'] == 'network-or-timeout'
        assert failed['pages'] == 1 and failed['rows'] == 6
        assert not failed['cacheAvailable']
        assert store.get(collector._key('NVDA', TZ)+'|backfill')['pages'] == 1
    finally:
        release.set()
        store.close()


def test_deferred_checkpoint_keeps_collecting_and_resumes(monkeypatch):
    collector = MinuteCollection(None, clock=lambda: NOW)
    first = rows_at(NOW-86400)+rows_at(NOW)
    cursor = datetime.fromtimestamp(NOW-172800, timezone.utc).isoformat()
    seen = []

    def page(symbol, tz, before=None):
        seen.append(before)
        if before is None:
            return first, cursor
        return rows_at(NOW-172800), None

    monkeypatch.setattr(collector, '_page', page)
    with pytest.raises(CollectionDeferred):
        collector.minute('NVDA', TZ, yield_check=lambda: True)
    out = collector.status('NVDA', TZ)
    assert out['status'] == 'collecting' and out['pages'] == 1 and out['rows'] == 6
    assert 'error' not in out and not out['cacheAvailable']
    collector.minute('NVDA', TZ)
    assert seen[1] == cursor
    out = collector.status('NVDA', TZ)
    assert out['status'] == 'ready' and out['pages'] == 2
    assert out['cacheAvailable'] and out['rows'] == 9 and out['bars'] == 3
    assert collector._get(collector._key('NVDA', TZ)+'|backfill')['rows'] == []


def test_recent_updates_progress_and_ready_only_after_atomic_publish(monkeypatch):
    now = [NOW]
    collector = MinuteCollection(None, clock=lambda: now[0])
    old = seeded(collector)
    now[0] += 31
    snapshots = []

    def page(symbol, tz, before=None):
        snapshots.append(collector.status(symbol, tz))
        return old['rows'], None

    monkeypatch.setattr(collector, '_page', page)
    collector.minute('NVDA', TZ)
    assert snapshots[0]['status'] == 'collecting' and snapshots[0]['rows'] == 6
    assert snapshots[0]['pages'] == 0 and snapshots[0]['cacheAvailable']
    out = collector.status('NVDA', TZ)
    assert out['status'] == 'ready' and out['pages'] == 1 and 'error' not in out
    assert out['updatedAt'] != old['fetchedAt']


def test_cache_hit_marks_ready_without_provider(monkeypatch):
    collector = MinuteCollection(None, clock=lambda: NOW)
    seeded(collector)
    monkeypatch.setattr(collector, '_page', fail_call)
    assert collector.minute('NVDA', TZ)[1]
    assert collector.status('NVDA', TZ)['status'] == 'ready'


@pytest.mark.parametrize('error,expected', [
    (TossError('authentication-failed', 401), 'authentication-failed'),
    (TossError('private-token=never-expose'), 'collection-failed'),
    (RuntimeError('client-secret=never-expose'), 'collection-failed'),
])
def test_errors_publish_only_allowlisted_code_and_preserve_saved_frame(monkeypatch, error, expected):
    now = [NOW]
    collector = MinuteCollection(None, clock=lambda: now[0])
    old = seeded(collector)
    now[0] += 31

    def page(*args, **kwargs):
        raise error

    monkeypatch.setattr(collector, '_page', page)
    with pytest.raises(type(error)):
        collector.minute('NVDA', TZ)
    out = collector.status('NVDA', TZ)
    assert out['status'] == 'error' and out['error'] == expected
    assert out['cacheAvailable']
    assert collector._get(collector._key('NVDA', TZ)) == old
    assert 'never-expose' not in json.dumps(out)
    # A successful retry clears the error state.
    monkeypatch.setattr(collector, '_page', lambda *a, **kw: (old['rows'], None))
    collector.minute('NVDA', TZ)
    assert collector.status('NVDA', TZ)['status'] == 'ready'
    assert 'error' not in collector.status('NVDA', TZ)


def no_side_effects(monkeypatch):
    monkeypatch.setattr(market_cache, 'services', fail_call)
    monkeypatch.setattr(toss_market, 'enabled', fail_call)
    monkeypatch.setattr(toss_market, 'read_credentials', fail_call)
    monkeypatch.setattr(toss_market.CLIENT, 'token', fail_call)
    monkeypatch.setattr(toss_market.CLIENT, 'get', fail_call)
    monkeypatch.setattr(server, 'market_intraday', fail_call)
    monkeypatch.setattr(server, '_provider_choice', lambda tf: 'auto')
    import toss_catalog
    monkeypatch.setattr(toss_catalog, 'resolve', fail_call)


@pytest.mark.parametrize('shared', [True, False])
def test_reads_the_actual_existing_singleton_without_any_provider_call(monkeypatch, shared):
    collector = MinuteCollection(None, clock=lambda: NOW)
    collector._progress('NVDA', TZ, pages=214, rows=42000, bars=180)
    no_side_effects(monkeypatch)
    monkeypatch.setattr(market_cache, 'enabled', lambda: shared)
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(minutes=collector))
    monkeypatch.setattr(toss_market.CANDLES, 'minute_collection', collector)
    before = deepcopy(collector.progress)
    for _ in range(3):
        out = server.intraday_status('nvda', 'H4')
        assert out['symbol'] == 'NVDA' and out['pages'] == 214
        assert out['status'] == 'collecting' and out['bars'] == 180
    assert collector.progress == before


@pytest.mark.parametrize('shared', [True, False])
def test_absent_singleton_is_unknown_and_not_created(monkeypatch, shared):
    no_side_effects(monkeypatch)
    monkeypatch.setattr(market_cache, 'enabled', lambda: shared)
    monkeypatch.setattr(market_cache, '_INSTANCE', None)
    monkeypatch.setattr(toss_market.CANDLES, 'minute_collection', None)
    assert server.intraday_status('NVDA')['status'] == 'unknown'
    assert market_cache._INSTANCE is None
    assert toss_market.CANDLES.minute_collection is None


@pytest.mark.parametrize('symbol,provider', [('BTC-USD', 'auto'), ('^GSPC', 'auto'), ('NVDA', 'yfinance')])
def test_provider_route_exclusions_remain_unknown(monkeypatch, symbol, provider):
    no_side_effects(monkeypatch)
    monkeypatch.setattr(server, '_provider_choice', lambda tf: provider)
    assert server.intraday_status(symbol)['status'] == 'unknown'


def test_get_endpoint_contract_is_read_only_even_with_force_query(monkeypatch):
    collector = MinuteCollection(None, clock=lambda: NOW)
    collector._progress('NVDA', TZ, pages=214, rows=42000, bars=180)
    no_side_effects(monkeypatch)
    monkeypatch.setattr(market_cache, 'enabled', lambda: True)
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(minutes=collector))
    handler = object.__new__(server.H)
    handler.path = '/api/intraday-status?code=NVDA&tf=H4&force=1'
    handler.wfile = io.BytesIO()
    handler.send_response = lambda status: setattr(handler, 'status', status)
    handler.send_header = lambda *a: None
    handler.end_headers = lambda: None
    handler.do_GET()
    assert handler.status == 200
    out = json.loads(handler.wfile.getvalue())
    assert out['symbol'] == 'NVDA' and out['timeframe'] == 'H4'
    assert out['status'] == 'collecting' and out['pages'] == 214
    assert out['rows'] == 42000 and out['bars'] == 180 and out['targetBars'] == 260
    assert out['updatedAt'] and out['servedAt'] and not out['cacheAvailable']
    assert set(out) == {'symbol', 'timeframe', 'status', 'pages', 'rows', 'bars',
                        'targetBars', 'updatedAt', 'cacheAvailable', 'servedAt'}


@pytest.mark.parametrize('tf', ['M5', 'M15', 'M30', 'H1', 'H2', 'H4'])
def test_default_yahoo_progress_ignores_existing_toss_collection(monkeypatch, tmp_path, tf):
    collector = MinuteCollection(None, clock=lambda: NOW)
    collector._progress('NVDA', TZ, pages=214, rows=42000, bars=180)
    monkeypatch.setattr(server, 'ROOT', tmp_path)
    monkeypatch.delenv('CHART_H4_PROVIDER', raising=False)
    for name in ('enabled', 'services'):
        monkeypatch.setattr(market_cache, name, fail_call)
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(minutes=collector))
    monkeypatch.setattr(toss_market.CANDLES, 'minute_collection', collector)
    monkeypatch.setattr(toss_market.CLIENT, 'get', fail_call)
    assert server.intraday_status('NVDA', tf) == dict(
        symbol='NVDA', timeframe=tf, status='unknown', pages=0, rows=0,
        bars=0, targetBars=260, updatedAt=None, cacheAvailable=False)
    assert collector.status('NVDA', TZ)['pages'] == 214


def test_invalid_timeframe_rejected_without_provider(monkeypatch):
    no_side_effects(monkeypatch)
    with pytest.raises(ValueError, match='unsupported-intraday-timeframe'):
        server.intraday_status('NVDA', 'H7')
