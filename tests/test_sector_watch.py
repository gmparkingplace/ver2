"""합성 시계·저장 자료·로컬 요청으로 수집 동의, 예산과 서버 생명주기를 검사한다."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import http.client
import json
from pathlib import Path
import sys
from threading import Event, Thread
from time import monotonic, sleep
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import sector_watch as w
from request_scheduler import QueueBusy
import serve_dashboard as server

CODES = ('IWM', 'XLK', 'XLF', 'XLV', 'XLY', 'XLP', 'XLE', 'XLI', 'XLB', 'XLRE', 'XLU', 'XLC', 'ITA')
START = datetime(2026, 11, 27, 18, 30, tzinfo=timezone.utc).timestamp()


class Fixture:
    def __init__(self, tmp_path):
        self.path = tmp_path / 'state.json'
        self.now = START
        self.day = '2026-11-27'
        self.saved, self.attempts, self.responses = {}, [], {}
        self.reason = None

    def make(self):
        def evidence(code, frame, now, target):
            valid = bool(frame and frame['day'] == target[0] and frame['symbol'] == code)
            return valid, (frame or {}).get('fetchedAt'), 'ready' if valid else 'source-refresh-required'
        def collect(code, cache_ok, reserve, owner):
            reserve()
            self.attempts.append((code, self.now))
            response = self.responses.get(code)
            if isinstance(response, Exception):
                raise response
            payload = dict(day=self.day, symbol=code, fetchedAt=w._stamp(self.now))
            if response == 'invalid':
                payload['day'] = '2026-01-01'
            self.saved[code] = payload
            return payload
        return w.SectorWatch(self.path, clock=lambda: self.now, jitter=lambda: 0,
                             symbols=lambda: CODES, gate=lambda: self.reason,
                             calendar=lambda now: (self.day, ()), load=self.saved.get,
                             evidence=evidence, collect=collect, cancel=lambda owner: None)


def test_default_off_no_settings_no_work_even_from_status(tmp_path):
    f = Fixture(tmp_path)
    watch = f.make()
    watch.start()
    for _ in range(4):
        assert watch.status()['status'] == 'off'
        watch.step()
    assert watch.thread is None and not list(tmp_path.iterdir()) and not f.attempts
    watch.close()


def test_cached_slot_no_retry_then_collect_whitelist_at_min_spacing(tmp_path):
    f = Fixture(tmp_path)
    f.saved['IWM'] = dict(symbol='IWM', day=f.day, fetchedAt=w._stamp(f.now))
    a = f.make()
    try:
        a.configure(True, launch=False)
        for _ in range(90):
            a.step()
            f.now += 1
        assert [c for c, _ in f.attempts] == list(CODES[1:])
        assert all(t[1] - s[1] >= 6 for s, t in zip(f.attempts, f.attempts[1:]))
        assert a.status()['completed'] == 13 and a.status()['status'] == 'ready'
    finally:
        a.close()
    b = f.make()
    try:
        b.configure(True, launch=False)
        b.step()
        assert len(f.attempts) == 12 and b.status()['completed'] == 13
        assert b.status()['attempts'] == 12
        f.day = '2026-11-30'
        f.now += 3 * 86400
        b.step()
        assert f.attempts[-1][0] == 'IWM' and b.status()['attempts'] == 1
        assert b.status()['completed'] == 1
    finally:
        b.close()


def test_failure_budget_persisted_no_overrun_on_disable_or_restart(tmp_path):
    f = Fixture(tmp_path)
    f.responses.update(dict.fromkeys(CODES, 'invalid'))
    a = f.make()
    a.configure(True, launch=False)
    for _ in range(15):
        a.step()
        f.now += 6
    assert [c for c, _ in f.attempts[:13]] == list(CODES)
    a.configure(False, launch=False)
    a.step()
    a.close()
    b = f.make()
    try:
        b.configure(True, launch=False)
        for _ in range(60):
            b.step()
            f.now += 8
        assert b.status()['attempts'] == len(f.attempts) == 26
        assert b.status()['completed'] == 0 and b.status()['reason'] == 'attempt-budget'
        assert all(sum(c == x for x, _ in f.attempts) == 2 for c in CODES)
    finally:
        b.close()


def test_429_all_symbols_and_restart_respect_retry_after(tmp_path):
    f = Fixture(tmp_path)
    err = Exception('비공개 원천 응답')
    err.status, err.response = 429, SimpleNamespace(headers={'Retry-After': '180'})
    f.responses['IWM'] = err
    a = f.make()
    a.configure(True, launch=False)
    a.step()
    assert a.status()['status'] == 'waiting-rate-limit'
    assert '비공개' not in f.path.read_text()
    a.close()
    b = f.make()
    try:
        b.configure(True, launch=False)
        for dt in (1, 62, 179):
            f.now = START + dt
            b.step()
            assert len(f.attempts) == 1
            assert b.status()['nextCheckAt'] == w._stamp(START + 180)
        f.now += 1
        b.step()
        assert f.attempts[-1] == ('XLK', f.now)
    finally:
        b.close()


@pytest.mark.parametrize('reason', ['shared-cache-disabled', 'unsupported-provider-mode', 'explorer-disabled'])
def test_disabled_prerequisites_and_calendar_failure_send_nothing(tmp_path, reason):
    f = Fixture(tmp_path)
    a = f.make()
    try:
        f.reason = reason
        a.configure(True, launch=False)
        a.step()
        assert a.status()['reason'] == reason
        f.reason = None
        a.calendar = lambda _: (_ for _ in ()).throw(ValueError())
        a.step()
        assert a.status()['reason'] == 'calendar-unavailable' and not f.attempts
    finally:
        a.close()


def test_other_server_cannot_overwrite_consent_or_budgets(tmp_path):
    f = Fixture(tmp_path)
    a, b = f.make(), f.make()
    try:
        a.configure(True, launch=False)
        a.step()
        before = f.path.read_bytes()
        with pytest.raises(RuntimeError):
            b.configure(False, launch=False)
        assert f.path.read_bytes() == before
        a.close()
        b.configure(False, launch=False)
        assert _state(f)['enabled'] is False and _state(f)['slots']['IWM']['tries'] == 1
    finally:
        a.close()
        b.close()


def _state(f):
    return json.loads(f.path.read_text())


def test_inflight_off_or_reenabled_does_not_resume_old_generation(tmp_path):
    f = Fixture(tmp_path)
    a = f.make()
    entered, release = Event(), Event()
    def pending(code, cache_ok, reserve, token):
        entered.set()
        assert release.wait(3)
        reserve()
        pytest.fail('중지 이전의 대기 작업이 원천에 도달했다')
    a.collect = pending
    try:
        a.configure(True, launch=False)
        with ThreadPoolExecutor(1) as pool:
            old = pool.submit(a.step)
            assert entered.wait(2)
            a.configure(False, launch=False)
            a.configure(True, launch=False)
            release.set()
            old.result(timeout=2)
        assert a.status()['attempts'] == 0
    finally:
        release.set()
        a.close()


def test_real_calendar_half_day_holiday_and_actual_source_time():
    before = w._calendar(START - 1)
    after = w._calendar(START)
    assert before[0] == '2026-11-25' and after[0] == '2026-11-27'
    dates = after[1]
    bars = [dict(time=d, open=2, close=2, low=1, high=3, volume=100) for d in dates]
    frame = dict(symbol='ITA', source='yfinance', tf='D', candles=bars, state=[{} for _ in bars],
                 lines={}, marks={}, fetchedAt=w._stamp(START))
    assert w._evidence('ITA', frame, START, after)[0]
    for stamp in (START - 1, START + 1):
        assert not w._evidence('ITA', {**frame, 'fetchedAt': w._stamp(stamp)}, START, after)[0]
    assert not w._evidence('ITA', {**frame, 'candles': bars[1:]}, START, after)[0]
    assert not w._evidence('ITA', {**frame, 'candles': bars[:30]+bars[31:]}, START, after)[0]


def _await_pending(scheduler, count=1, merged=False):
    end = monotonic() + 2
    while monotonic() < end:
        s = scheduler.snapshot()
        if s['pendingCount'] == count and (not merged or s['merged'] >= 1):
            return
        sleep(.005)
    pytest.fail('대기열 진입 지연')


@pytest.mark.parametrize('join', [False, True])
def test_cancel_only_dedicated_pending_flight_keep_manual_priority(tmp_path, join):
    cache = market_cache.MarketCache(tmp_path / 'market.db', wait_seconds=2)
    scheduler, owner, entered, release = cache.scheduler, object(), Event(), Event()
    calls = []
    def hold():
        entered.set()
        assert release.wait(3)
    def source(label):
        def run(force):
            calls.append(label)
            return {'fetchedAt': w._stamp(START), 'candles': [], 'symbol': 'ITA'}
        return run
    try:
        with ThreadPoolExecutor(3) as pool:
            block = pool.submit(scheduler.execute, 'held', 'yfinance', hold)
            assert entered.wait(2)
            auto = pool.submit(cache.lookup, 'yfinance', 'ITA', 'D', source('auto'), True,
                               background=True, priority=3, cache_ok=lambda x: False, owner=owner)
            _await_pending(scheduler)
            with scheduler.cv:
                assert scheduler.pending['yfinance'][0][0] == 3
            if join:
                manual = pool.submit(cache.lookup, 'yfinance', 'ITA', 'D', source('manual'), True)
                _await_pending(scheduler, merged=True)
                with scheduler.cv:
                    assert scheduler.pending['yfinance'][0][0] == 0
            scheduler.cancel_pending(owner)
            release.set()
            block.result(timeout=2)
            if join:
                assert manual.result(timeout=2)['snapshotId'] == auto.result(timeout=2)['snapshotId']
            else:
                with pytest.raises(QueueBusy):
                    auto.result(timeout=2)
            assert calls == (['manual'] if join else [])
    finally:
        release.set()
        cache.close()


def test_young_preclose_cache_cannot_satisfy_refresh(tmp_path):
    cache = market_cache.MarketCache(tmp_path / 'market.db', clock=lambda: START, wait_seconds=2)
    calls = []
    try:
        for t in (START-1, START, START):
            value = cache.lookup('yfinance','ITA','D',lambda force: calls.append(force) or dict(candles=[], fetchedAt=w._stamp(t)),
                                 True, priority=3, cache_ok=lambda hit: hit['fetchedAt'] == w._stamp(START))
        assert calls == [True, True] and value['cacheHit'] and value['fetchedAt'] == w._stamp(START)
    finally:
        cache.close()


def test_worker_keeps_previous_snapshot_until_candidate_is_confirmed(tmp_path, monkeypatch):
    cache = market_cache.MarketCache(tmp_path / 'market.db', clock=lambda: START)
    code = 'ITA'
    key = cache.key('yfinance', code, 'D')
    previous = dict(symbol=code, candles=[], fetchedAt=w._stamp(START - 86400), dataRevision='previous')
    cache.store.put(key, previous)
    monkeypatch.setattr(market_cache, 'services', lambda: cache)
    monkeypatch.setattr(server, 'lookup', lambda symbol, force: ({**previous, 'fetchedAt': w._stamp(START)}, {}))
    monkeypatch.setattr(server, '_with_meta', lambda payload, _: payload)
    reservations = []
    try:
        with pytest.raises(w.UnconfirmedFrame):
            w._collect(code, lambda _: False, lambda: reservations.append(True), object())
        assert cache.store.get(key) == previous
        w._collect(code, lambda x: x['fetchedAt'] == w._stamp(START), lambda: reservations.append(True), object())
        assert cache.store.get(key)['fetchedAt'] == w._stamp(START) and len(reservations) == 2
    finally:
        cache.close()


def test_production_gates_and_whitelist(monkeypatch):
    monkeypatch.setenv('CHART_SECTOR_EXPLORER_V2', '1')
    assert w._symbols() == CODES and w._gate() == 'shared-cache-disabled'
    monkeypatch.setenv('CHART_SHARED_CACHE', '1')
    assert w._gate() is None
    monkeypatch.setenv('CHART_MARKET_PROVIDER', 'auto')
    assert w._gate() == 'unsupported-provider-mode'
    monkeypatch.setenv('CHART_SECTOR_EXPLORER_V2', '0')
    assert w._gate() == 'explorer-disabled'


def test_yahoo_429_identity_preserved_no_source(monkeypatch):
    from yfinance.exceptions import YFRateLimitError
    def fail(**kw):
        raise YFRateLimitError()
    monkeypatch.setattr(server.yf, 'Ticker', lambda _: SimpleNamespace(history=fail))
    with pytest.raises(YFRateLimitError) as error:
        server.lookup('ITA', force=True)
    assert error.value.status == 429 and w.is_rate_limited(error.value)


def test_corrupt_state_does_not_restart_or_reset_allowance(tmp_path):
    f = Fixture(tmp_path)
    f.path.write_text('{"enabled":true,"bad":1}')
    a = f.make()
    try:
        a.start()
        assert a.thread is None and a.status()['status'] == 'blocked'
        with pytest.raises(ValueError):
            a.configure(True)
        assert f.path.read_text() == '{"enabled":true,"bad":1}' and not f.attempts
    finally:
        a.close()


def test_manual_chart_joins_running_auto_even_after_disable(tmp_path, monkeypatch):
    f = Fixture(tmp_path)
    cache = market_cache.MarketCache(tmp_path / 'market.db', clock=lambda: f.now)
    monkeypatch.setattr(market_cache, 'services', lambda: cache)
    monkeypatch.setattr(market_cache, '_INSTANCE', cache)
    a = f.make()
    a.collect, a.cancel = w._collect, w._cancel
    entered, release, calls = Event(), Event(), []
    def source(code, force):
        calls.append(code)
        entered.set()
        assert release.wait(3)
        return dict(symbol=code, day=f.day, fetchedAt=w._stamp(f.now), candles=[]), {}
    monkeypatch.setattr(server, 'lookup', source)
    monkeypatch.setattr(server, '_with_meta', lambda payload, _: payload)
    a.configure(True, launch=False)
    try:
        with ThreadPoolExecutor(2) as pool:
            auto = pool.submit(a.step)
            assert entered.wait(2)
            manual = pool.submit(cache.lookup, 'yfinance', 'IWM', 'D', lambda _: pytest.fail('중복 수집'), True)
            _await_pending(cache.scheduler, count=0, merged=True)
            a.configure(False, launch=False)
            release.set()
            auto.result(timeout=2)
            assert manual.result(timeout=2)['symbol'] == 'IWM'
        a.step()
        assert a.status()['status'] == 'off' and calls == ['IWM']
        assert a.status()['attempts'] == 1 and cache.store.get(cache.key('yfinance','IWM','D'))
    finally:
        release.set()
        a.close()
        cache.close()


def test_local_entrypoints_and_roll_back_without_creating_settings(tmp_path, monkeypatch):
    import run
    monkeypatch.setattr(w, 'STATE', tmp_path / 'watch.json')
    monkeypatch.setenv('CHART_SECTOR_EXPLORER_V2', '1')
    def forbidden(*args, **kwargs):
        pytest.fail('조회 경로가 수집을 시도했다')
    monkeypatch.setattr(server.yf, 'Ticker', forbidden)
    monkeypatch.setattr(market_cache, 'services', forbidden)
    for live in (False, True):
        app = run.create_server(0, live)
        assert hasattr(app, 'sector_watch') == live
        t = Thread(target=app.serve_forever, daemon=True)
        t.start()
        def get(endpoint):
            conn = http.client.HTTPConnection('127.0.0.1', app.server_port, timeout=5)
            try:
                conn.request('GET', '/api/' + endpoint)
                response = conn.getresponse()
                return response.status, json.loads(response.read())
            finally:
                conn.close()
        try:
            if not live:
                assert get('sector-watch/status')[0] == 503
                continue
            assert get('sector-explorer/v2/catalog')[1]['benchmarkSymbol'] == 'IWM'
            assert get('sector-watch/status')[1]['enabled'] is False
            monkeypatch.setenv('CHART_SECTOR_EXPLORER_V2', '0')
            assert get('sector-explorer/v2/catalog')[0] == 404
            assert len(get('sector-screener')[1]['sectors']) == 11
        finally:
            app.shutdown()
            app.server_close()
            t.join(3)
    assert not list(tmp_path.iterdir())


def test_watch_http_and_owned_server_lifecycle(tmp_path, monkeypatch):
    f = Fixture(tmp_path)
    a = f.make()
    f.reason = 'shared-cache-disabled'
    monkeypatch.setattr(w, 'SectorWatch', lambda: a)
    app = server.DashboardServer(('127.0.0.1', 0), server.H)
    t = Thread(target=app.serve_forever, daemon=True)
    t.start()
    def send(method, url, raw=None, **headers):
        conn = http.client.HTTPConnection('127.0.0.1', app.server_port, timeout=4)
        try:
            conn.request(method, '/api/sector-watch/' + url, raw, headers)
            r = conn.getresponse()
            return r.status, dict(r.getheaders()), r.read()
        finally:
            conn.close()
    hdr = {'Content-Type': 'application/json', 'X-Chart-Sector-Watch': '1'}
    try:
        rc, h, body = send('GET', 'status')
        assert rc == 200 and h['Cache-Control'] == 'no-store' and json.loads(body)['enabled'] is False
        assert not f.path.exists() and not a.thread
        assert send('GET','settings')[0] == send('PUT','settings', '{}', **hdr)[0] == 405
        assert send('POST','settings','{}')[0] == 403
        assert send('POST','settings','{"enabled":true}',Origin='https://foreign.invalid',**hdr)[0] == 403
        assert send('POST','settings','{"enabled":true}',Origin=f'http://localhost:{app.server_port}',**hdr)[0] == 403
        assert send('POST','settings','{}',**{'X-Chart-Sector-Watch':'1'})[0] == 415
        for raw in ('{}','{"enabled":1}','{"enabled":true,"enabled":false}','{"enabled":true,"symbol":"AEHR"}'):
            assert send('POST', 'settings', raw, **hdr)[0] == 400
        assert not f.path.exists()
        assert send('POST','settings','{"enabled":true}',**hdr)[0] == 200
        assert a.thread and a.thread.is_alive()
        assert not f.attempts and _state(f)['enabled']
        assert send('POST','settings','{"enabled":false}',**hdr)[0] == 200
        assert not _state(f)['enabled']
    finally:
        app.shutdown()
        app.server_close()
        t.join(3)
    assert not a.thread.is_alive() and not f.attempts
