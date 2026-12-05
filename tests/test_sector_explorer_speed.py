"""섹터 응답 재사용: 실제 저장 경로·확정 시각·정정·응답 크기. 전부 합성이고 외부 접근 없음."""
from collections import OrderedDict
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import shutil
import sqlite3
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
from market_store import MarketStore
import screener_data
import sector_catalog
import sector_explorer as explorer
import sector_screener
from sector_reply import Replies
from test_sector_explorer import AS_OF, NOW, engine_value, make_row

NODE = '/api/sector-explorer/v2/node?id=sector-xlk'
OVERVIEW = '/api/sector-explorer/v2/overview'


class Handler:
    command = 'GET'

    def _send_json_bytes(self, status, raw, headers):
        self.status, self.raw = status, raw
        assert ('Cache-Control', 'no-store') in headers

    def _send_json(self, status, payload, headers):
        self._send_json_bytes(status, json.dumps(payload).encode(), headers)


@pytest.fixture
def saved(monkeypatch):
    explorer.reset_cache()
    monkeypatch.setattr(screener_data, '_MEMORY', OrderedDict())
    monkeypatch.setattr(market_cache, '_INSTANCE', None)
    monkeypatch.setattr(market_cache, 'enabled', lambda: False)
    monkeypatch.setattr(sector_screener, '_run', engine_value)
    clock = [NOW]
    real_aware = explorer._aware
    monkeypatch.setattr(explorer, '_aware', lambda now=None: real_aware(now if now is not None else clock[0]))
    reads = []
    real_read = explorer._read_rows
    def count(*args):
        reads.append(tuple(args[0]))
        return real_read(*args)
    monkeypatch.setattr(explorer, '_read_rows', count)
    def request(path=NODE, status=200, *, raw=False):
        h = Handler()
        h.path = path
        assert explorer.handle(h, lambda tf: 'yfinance') and h.status == status, h.raw[:500]
        return h.raw if raw else json.loads(h.raw)
    days = sector_screener._sessions(AS_OF)
    def frame(code, fetched=NOW):
        item = make_row(code, days, fetched.isoformat())['frame']
        item.update(dataRevision='동일-원천-식별자', correctionHistory=[{'checkedAt': NOW.isoformat()}])
        return item
    yield SimpleNamespace(clock=clock, reads=reads, get=request, frame=frame, days=days)
    market_cache.close_snapshot_reader()
    explorer.reset_cache()


@pytest.mark.parametrize('path', [OVERVIEW, NODE])
def test_reuse_retimes_server_fields_only_and_detects_republication(saved, path):
    for code in ['IWM', 'XLK', 'AEHR', 'CLMB']:
        screener_data.remember(saved.frame(code))
    first = saved.get(path)
    assert len(saved.reads) == 1 and first['engineStatus'] == 'ready'
    # 목록에 무관한 종목 발행으로 기존 응답이나 검색 근거를 폐기하지 않는다.
    screener_data.remember(saved.frame('OTHER'))
    saved.clock[0] += timedelta(microseconds=123456)
    second = saved.get(path)
    assert len(saved.reads) == 1 and second['checkedAt'] == saved.clock[0].isoformat()
    assert second['snapshotRevision'] == first['snapshotRevision']
    # 재사용하지 않은 응답과 전체 필드가 일치한다. 특히 출처 안의 checkedAt은 고치지 않는다.
    direct = (explorer.overview(now=saved.clock[0]) if path == OVERVIEW else
              explorer.node_payload('sector-xlk', now=saved.clock[0]))
    assert second == direct
    revised = saved.frame('XLK')
    revised['candles'][-1]['close'] -= .5
    screener_data.remember(revised)
    third = saved.get(path)
    assert len(saved.reads) == 3 and third['snapshotRevision'] != second['snapshotRevision']
    if path == NODE:
        assert third['etf']['reviewFrame']['candles'][-1] == revised['candles'][-1]
        assert third['etf']['reviewFrame']['correctionHistory'][0]['checkedAt'] == NOW.isoformat()
    before = len(saved.reads)
    saved.clock[0] -= timedelta(days=1)
    earlier = saved.get(path)
    assert len(saved.reads) == before + 1 and earlier['asOf'] != third['asOf']


def test_only_verified_past_fetches_reused_and_market_session_transitions(saved):
    for code in ('IWM', 'XLK', 'CLMB'):
        screener_data.remember(saved.frame(code))
    future = NOW + timedelta(seconds=20)
    screener_data.remember(saved.frame('AEHR', future))
    assert saved.get()['rows'][0]['status'] == 'unconfirmed'
    saved.clock[0] = future
    assert saved.get()['rows'][0]['status'] == 'ready'
    # 같은 세션·같은 기준일이더라도 원천 미래 여부를 거꾸로 건너면 재검증한다.
    saved.clock[0] -= timedelta(seconds=1)
    assert saved.get()['rows'][0]['status'] == 'unconfirmed'
    saved.clock[0] = datetime(2026, 12, 3, 14, 29, 59, tzinfo=timezone.utc)
    closed = saved.get()
    saved.clock[0] += timedelta(seconds=1)
    opened = saved.get()
    assert opened['asOf'] == closed['asOf'] == AS_OF
    assert [r['frame']['marketSession']['state'] for r in (closed['rows'][0], opened['rows'][0])] == ['closed', 'open']
    saved.clock[0] = datetime(2026, 12, 3, 21, 29, 59, tzinfo=timezone.utc)
    assert saved.get()['rows'][0]['status'] == 'ready'
    saved.clock[0] += timedelta(seconds=1)
    advanced = saved.get()
    assert advanced['asOf'] == '2026-12-03' and advanced['rows'][0]['status'] == 'stale'


@pytest.mark.parametrize('path', [OVERVIEW, NODE])
def test_hidden_benchmark_with_future_fetch_is_rechecked(saved, path):
    future = NOW + timedelta(seconds=5)
    for code in ('IWM', 'XLK', 'AEHR', 'CLMB'):
        screener_data.remember(saved.frame(code, future if code == 'IWM' else NOW))
    assert saved.get(path)['benchmark']['dataStatus'] == 'unconfirmed'
    saved.clock[0] = future
    assert saved.get(path)['benchmark']['dataStatus'] == 'ready' and len(saved.reads) == 2


def test_cached_reply_size_rechecked_for_longer_timestamp(saved, monkeypatch):
    payload = saved.get()
    assert len(saved.reads) == 1
    length = len(json.dumps(payload, ensure_ascii=False).encode())
    monkeypatch.setattr(explorer, 'MAX_RESPONSE', length)
    saved.get()
    saved.clock[0] += timedelta(microseconds=1)
    assert saved.get(status=503)['kind'] == 'response-too-large'
    assert len(saved.reads) == 1


def test_exact_utf8_limit_on_real_byte_transport(saved):
    frame = saved.frame('CLMB')
    frame['name'] = '시험'
    screener_data.remember(frame)
    # name은 저장 복기 자료에 그대로 실리는 필드이며 크기 한도는 실제 UTF-8 바이트다.
    extra = explorer.MAX_RESPONSE - len(saved.get(raw=True))
    frame['name'] += '한' * (extra // 3) + 'x' * (extra % 3)
    screener_data.remember(frame)
    assert len(saved.get(raw=True)) == explorer.MAX_RESPONSE
    n = len(saved.reads)
    assert len(saved.get(raw=True)) == explorer.MAX_RESPONSE
    assert len(saved.reads) == n
    frame['name'] += 'x'
    screener_data.remember(frame)
    assert saved.get(status=503)['kind'] == 'response-too-large'


def test_writes_during_build_do_not_poison_subsequent_cache(saved, monkeypatch):
    original = explorer._read_rows
    def race(*args):
        value = original(*args)
        screener_data.remember(saved.frame('CLMB'))
        return value
    with monkeypatch.context() as m:
        m.setattr(explorer, '_read_rows', race)
        assert saved.get()['rows'][1]['status'] == 'missing'
    assert saved.get()['rows'][1]['status'] == 'ready'
    assert saved.get()['rows'][1]['status'] == 'ready' and len(saved.reads) == 2


def test_corrupt_storage_and_engine_failures_are_retried(saved, monkeypatch):
    for code in ('IWM', 'XLK'):
        screener_data.remember(saved.frame(code))
    def fail(request):
        raise sector_screener.EngineError('error', 'engine-execution-failed')
    with monkeypatch.context() as m:
        m.setattr(sector_screener, '_run', fail)
        assert saved.get()['engineStatus'] == 'error'
    assert saved.get()['engineStatus'] == 'ready'
    corrupt = saved.frame('AEHR')
    corrupt['lines'] = {'bad': float('nan')}
    screener_data.remember(corrupt)
    assert saved.get()['rows'][0]['status'] == 'cache-error'
    assert saved.get()['rows'][0]['status'] == 'cache-error' and len(saved.reads) == 4


def test_sqlite_reader_tracks_wal_external_in_place_changes_and_replacement(saved, monkeypatch, tmp_path):
    monkeypatch.setattr(market_cache, 'ROOT', tmp_path)
    monkeypatch.setattr(market_cache, 'current_version', lambda: 'test')
    monkeypatch.setattr(market_cache, 'enabled', lambda: True)
    path = tmp_path/'logs'/'market-cache.sqlite3'
    assert saved.get()['rows'][0]['status'] == 'missing' and not path.exists()
    path.parent.mkdir()
    def populate(db, frame):
        db.execute('PRAGMA user_version=2')
        db.execute('CREATE TABLE entries (key TEXT PRIMARY KEY, value TEXT)')
        db.execute('INSERT INTO entries VALUES (?,?)', ('yfinance|AEHR|D|adjusted|test', json.dumps(frame)))
        db.commit()
    frame = saved.frame('AEHR')
    db = sqlite3.connect(path)
    db.execute('PRAGMA journal_mode=WAL')
    try:
        populate(db, frame)
        first = saved.get()
        assert first['rows'][0]['status'] == 'ready' and saved.get() == first
        frame['candles'][-1]['close'] -= 1
        db.execute('UPDATE entries SET value=?', (json.dumps(frame),))
        db.commit()
        assert saved.get()['snapshotRevision'] != first['snapshotRevision']
        db.execute('UPDATE entries SET value=?', ('손상',))
        db.commit()
        assert saved.get()['rows'][0]['status'] == 'cache-error'
    finally:
        db.close()
        market_cache.close_snapshot_reader()
    # 체크포인트를 닫은 뒤 읽기 전용 단독 파일로 교체한다.
    with sqlite3.connect(path) as switch:
        switch.execute('PRAGMA journal_mode=DELETE')
    switch.close()
    assert saved.get()['rows'][0]['status'] == 'cache-error'
    other = tmp_path/'replacement.sqlite3'
    new_db = sqlite3.connect(other)
    populate(new_db, saved.frame('AEHR'))
    new_db.close()
    other.replace(path)
    assert saved.get()['rows'][0]['status'] == 'ready'


def test_open_store_detects_own_and_external_writes(saved, monkeypatch, tmp_path):
    path = tmp_path/'store.sqlite3'
    store = MarketStore(path)
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(store=store))
    monkeypatch.setattr(market_cache, 'enabled', lambda: True)
    monkeypatch.setattr(market_cache, 'current_version', lambda: 'test')
    key = 'yfinance|AEHR|D|adjusted|test'
    try:
        first = saved.get()
        store.put(key, saved.frame('AEHR'))
        second = saved.get()
        assert second['snapshotRevision'] != first['snapshotRevision'] and saved.get() == second
        db = sqlite3.connect(path)
        with db:
            db.execute('DELETE FROM entries WHERE key=?', (key,))
        db.close()
        assert saved.get()['rows'][0]['status'] == 'missing' and len(saved.reads) == 3
    finally:
        store.close()


def test_catalog_content_and_label_replacement(saved, monkeypatch, tmp_path):
    target = tmp_path/'catalog.json'
    shutil.copyfile(sector_catalog.CATALOG_V2, target)
    monkeypatch.setattr(sector_catalog, 'CATALOG_V2', target)
    first = saved.get()
    data = json.loads(target.read_text())
    data['memberships'][0]['name'] += ' 수정'
    target.write_text(json.dumps(data, ensure_ascii=False))
    previous = saved.get()['catalogRevision']
    assert previous != first['catalogRevision']
    # 본문 digest가 같아도 공개 레이블만 바뀌면 예전 공개 개정을 돌려주면 안 된다.
    data['catalogRevision'] = '레이블만-교체'
    target.write_text(json.dumps(data, ensure_ascii=False))
    assert saved.get()['catalogRevision'] != previous


def test_reply_lru_bounds_body_and_entry_count():
    small = Replies(budget=8, count=2)
    for key in range(5):
        small.put(key, NOW, (b'aa', b'bb'))
    assert list(small.items) == [3, 4] and small.size == 8
    small.put(4, NOW, (b'x',))
    assert small.size == 5
    small.put('large', NOW, (b'x' * 9,))
    assert small.size == 5 and small.get('large', NOW) is None


def test_engine_replacement_and_disappearance(saved, monkeypatch, tmp_path):
    path = tmp_path/'engine-stamp'
    path.write_bytes(b'v1')
    monkeypatch.setattr(sector_screener, 'ENGINE', path)
    calls = []
    def run(request):
        calls.append(1)
        if not path.is_file():
            raise sector_screener.EngineError('unavailable', 'engine-not-installed')
        return engine_value(request)
    monkeypatch.setattr(sector_screener, '_run', run)
    for code in ('IWM', 'XLK'):
        screener_data.remember(saved.frame(code))
    assert saved.get()['engineStatus'] == 'ready'
    assert saved.get()['engineStatus'] == 'ready' and len(calls) == 1
    path.write_bytes(b'v2-different')
    assert saved.get()['engineStatus'] == 'ready' and len(calls) == 2
    path.unlink()
    assert saved.get()['engineStatus'] == 'unavailable' and len(calls) == 3
    assert saved.get()['engineStatus'] == 'unavailable' and len(calls) == 4
    path.write_bytes(b'v3')
    assert saved.get()['engineStatus'] == 'ready' and len(calls) == 5


def test_storage_choice_pinned_for_key_and_read(saved, monkeypatch, tmp_path):
    screener_data.remember(saved.frame('CLMB'))
    store = MarketStore(tmp_path/'choice.db')
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(store=store))
    monkeypatch.setattr(market_cache, 'current_version', lambda: 'test')
    choices = iter([False, True, False, True])
    monkeypatch.setattr(market_cache, 'enabled', lambda: next(choices))
    try:
        for expected in ('ready', 'missing', 'ready', 'missing'):
            assert saved.get()['rows'][1]['status'] == expected
        assert len(saved.reads) == 2
    finally:
        store.close()


def test_empty_candle_record_does_not_hide_newly_visible_source_time(saved, monkeypatch, tmp_path):
    store = MarketStore(tmp_path/'empty-frame.db')
    monkeypatch.setattr(market_cache, '_INSTANCE', SimpleNamespace(store=store))
    monkeypatch.setattr(market_cache, 'enabled', lambda: True)
    monkeypatch.setattr(market_cache, 'current_version', lambda: 'test')
    future = NOW + timedelta(seconds=7)
    frame = saved.frame('XLK', future)
    frame['candles'] = []
    try:
        store.put('yfinance|XLK|D|adjusted|test', frame)
        first = saved.get()['etf']
        assert first['dataStatus'] == 'missing' and first['fetchedAt'] is None
        saved.clock[0] = future
        assert saved.get()['etf']['fetchedAt'] == future.isoformat() and len(saved.reads) == 2
    finally:
        store.close()


def test_stamp_tracks_content_version_not_just_time(monkeypatch, tmp_path):
    from market_store import revision
    import os
    monkeypatch.setattr(market_cache, 'ROOT', tmp_path)
    root = tmp_path/'scripts'
    root.mkdir()
    for i, name in enumerate(market_cache._SOURCES):
        (root/name).write_text(str(i))
    def expected():
        return revision([(root/name).read_text() for name in market_cache._SOURCES])[:16]
    previous = market_cache.current_version()
    assert previous == expected()
    target = root/market_cache._SOURCES[0]
    stat = target.stat()
    replacement = root/'replacement.py'
    replacement.write_text('9')
    os.utime(replacement, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    replacement.replace(target)
    assert market_cache.current_version() == expected() != previous
