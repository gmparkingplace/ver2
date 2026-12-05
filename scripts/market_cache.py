"""Opt-in market collection services shared by chart, CLI and watchlist requests."""
from copy import deepcopy
from functools import lru_cache
import json
from pathlib import Path
import sqlite3
from threading import Lock
from time import time
from market_store import MarketStore, epoch, revision
from opt_in import opted_in
from request_scheduler import RequestScheduler, QueueBusy
import perf_probe

ROOT = Path(__file__).resolve().parents[1]
_INSTANCE = None
_LOCK = Lock()


def enabled():
    return opted_in(ROOT, 'CHART_SHARED_CACHE', 'sharedMarketCache')


_SOURCES = ('signals.py', 'indicators.py', 'kr_p5.py', 'fetch_snapshot.py', 'time_contract.py',
            'exchange_sessions.py', 'yahoo_quality.py', 'h4_sessions.py', 'intraday_timeframes.py')


def file_stamp(path):
    s = path.stat()
    return s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns


@lru_cache(maxsize=4)
def _source_version(paths, stamps):
    return revision([p.read_text() for p in paths])[:16]


def current_version():
    """파일의 교체·수정 시에만 기존과 동일한 내용 해시를 다시 계산한다."""
    paths = tuple(ROOT/'scripts'/name for name in _SOURCES)
    return _source_version(paths, tuple(file_stamp(p) for p in paths))


_STAMP_LOCK = Lock()
_reader = None
_reader_file = None
_reader_id = None


def close_snapshot_reader():
    global _reader
    with _STAMP_LOCK:
        if _reader is not None:
            _reader.close()
            _reader = None


def snapshot_stamp():
    """읽기 전용. 같은 연결의 data_version만 비교해 WAL의 외부 커밋도 감지한다."""
    global _reader, _reader_file, _reader_id
    version = current_version()
    instance = _INSTANCE
    if instance is not None:
        return ('store', version, instance.store.publication_stamp())
    path = ROOT/'logs'/'market-cache.sqlite3'
    with _STAMP_LOCK:
        try:
            stat = path.stat()
        except FileNotFoundError:
            if _reader is not None:
                _reader.close()
                _reader = None
            return ('absent', version, str(path))
        identity = (path, stat.st_dev, stat.st_ino)
        if _reader is None or _reader_file != identity:
            if _reader is not None:
                _reader.close()
                _reader = None
            _reader = sqlite3.connect(path.resolve().as_uri() + '?mode=ro', uri=True,
                                      check_same_thread=False, timeout=1)
            _reader_file, _reader_id = identity, object()
        return 'disk', version, _reader_id, _reader.execute('PRAGMA data_version').fetchone()[0]


def read_snapshot(provider, symbol, tf, path=None):
    """정확한 현재 키만 읽는다. 서비스 생성·이관·큐·수집은 하지 않는다."""
    key = '|'.join((provider, symbol, tf, 'adjusted', current_version()))
    if _INSTANCE is not None and path is None:
        return _INSTANCE.store.get(key)
    target = Path(path) if path is not None else ROOT/'logs'/'market-cache.sqlite3'
    if not target.is_file():
        return None
    # MarketStore 생성자는 파일 생성/스키마 이관을 수행하므로 사용하지 않는다.
    db = sqlite3.connect(target.resolve().as_uri() + '?mode=ro', uri=True, timeout=1)
    try:
        if db.execute('PRAGMA user_version').fetchone()[0] != 2:
            raise ValueError('market-cache-schema-unsupported')
        row = db.execute('SELECT value FROM entries WHERE key=?', (key,)).fetchone()
        return json.loads(row[0]) if row else None
    finally:
        db.close()


class MarketCache:
    def __init__(self, path, clock=time, wait_seconds=15, stale_wait_seconds=None):
        self.store = MarketStore(path)
        self.clock = clock
        self.scheduler = RequestScheduler(wait_seconds=wait_seconds)
        # With a last-good snapshot we only wait briefly for the collector; the
        # snapshot is labeled stale and a quick retry picks up the fresh result.
        self.stale_wait_seconds = min(4.0, wait_seconds) if stale_wait_seconds is None else stale_wait_seconds
        self.version = current_version()
        self.stats = dict(cacheHits=0, sourceCollections=0, staleServed=0)
        self.lock = Lock()

    def key(self, provider, symbol, tf):
        return '|'.join((provider,symbol,tf,'adjusted',self.version))

    @staticmethod
    def _lane(provider, tf):
        # A long intraday backfill must not starve daily lookups on the same
        # provider. The Toss client serializes HTTP calls, so lanes are safe.
        from intraday_timeframes import is_intraday
        return provider + ':h4' if is_intraday(tf) else provider

    def _age(self, hit):
        try:
            return self.clock()-epoch(hit['fetchedAt'])
        except (KeyError, TypeError, ValueError):
            return None

    def _cached(self, hit, force):
        age = self._age(hit) if hit else None
        if hit and age is not None and 0 <= age < (10 if force else 30):
            with self.lock:
                self.stats['cacheHits'] += 1
            return {**hit,'cacheHit':True,'cacheAge':round(age,1),'stale':False}
        return None

    def stale(self, key, error, force=False):
        """Local contention must not hide the last successful snapshot.

        This is deliberately limited to scheduler waiting limits. Provider errors
        still surface because they may need credentials or a policy decision.
        """
        hit = self.store.get(key)
        if not hit:
            raise error
        # A concurrent collector may have refreshed this key while we waited.
        fresh = self._cached(hit, force)
        if fresh is not None:
            return fresh
        age = self._age(hit)
        with self.lock:
            self.stats['staleServed'] += 1
        return {**hit, 'cacheHit':True, 'cacheAge':None if age is None else round(max(0.0,age),1),
                'stale':True, 'staleReason':getattr(error,'reason','busy'),
                'retryAt':getattr(error,'retry_at',None),
                'lastSuccessAt':hit.get('lastSuccessAt') or hit.get('fetchedAt'),
                'note':'이전 저장값 표시 · 새 자료 수집 중'}

    def lookup(self, provider, symbol, tf, fn, force=False, background=False, prefer_stale=False,
               *, priority=None, cache_ok=None, owner=None):
        key = self.key(provider,symbol,tf)

        def reusable(hit):
            if cache_ok is None:
                return self._cached(hit, force)
            # 장 마감 직전과 직후는 몇 초 차이라도 다른 확정 슬롯이다.
            if not hit or not cache_ok(hit):
                return None
            age = self._age(hit)
            with self.lock:
                self.stats['cacheHits'] += 1
            return {**hit, 'cacheHit': True, 'cacheAge': age, 'stale': False}
        # A fresh cache must not wait behind another symbol's slow collection.
        with perf_probe.span('market','cache-read'):
            hit = self.store.get(key)
            ready = reusable(hit)
        if ready is not None:
            return ready
        def collect():
            hit = self.store.get(key)
            ready = reusable(hit)
            if ready is not None:
                return ready
            try:
                with perf_probe.span('market','source-collect'):
                    payload = deepcopy(fn(force))
                if not payload.get('fetchedAt'):
                    raise ValueError('source-fetched-at-required')
                epoch(payload['fetchedAt'])
                payload.setdefault('source',provider)
                data_revision = payload.get('dataRevision') or revision(payload['candles'])
                payload.update(dataRevision=data_revision, snapshotId=revision([key,data_revision,payload['fetchedAt']]),
                               cacheHit=False,cacheAge=0,stale=False,lastSuccessAt=payload['fetchedAt'],
                               calculationVersion=self.version)
                for name in ('weekly','monthly'):
                    if name in payload:
                        payload[name].update(dataRevision=data_revision,snapshotId=payload['snapshotId'],lastSuccessAt=payload['fetchedAt'],source=provider,calculationVersion=self.version)
                with perf_probe.span('market','store-publish'):
                    self.store.put(key,payload)
                with self.lock:
                    self.stats['sourceCollections'] += 1
                return payload
            except Exception as error:
                if hit:
                    error.last_success_at=hit['fetchedAt']
                raise
        # A labeled last-good snapshot is shown immediately; cache fill continues
        # in the provider worker so the browser never waits for a provider call.
        if prefer_stale and hit and not force:
            reason = 'collecting'
            try:
                # Priority 2: a detached fill must yield to a waiting request.
                self.scheduler.enqueue(key, self._lane(provider, tf), collect, priority=2)
            except QueueBusy as error:
                reason = error.reason
            return self.stale(key, QueueBusy(reason), force)
        try:
            # A stale snapshot only shortens the wait when another collector is
            # already working on this key. The first refresh keeps the full wait.
            wait = self.stale_wait_seconds if hit and self.scheduler.in_flight(key) else None
            with perf_probe.span('market','queue-wait'):
                return self.scheduler.execute(key, self._lane(provider, tf), collect,
                                              priority=(0 if force else 1) if priority is None else priority,
                                              background=background, wait_seconds=wait, owner=owner)
        except QueueBusy as error:
            if cache_ok is not None:
                raise
            # The collection (if any) keeps running in its provider worker. Return
            # the last good snapshot with an explicit stale label instead of a 503.
            return self.stale(key, error, force)
        except Exception as error:
            hit = self.store.get(key)
            if hit:
                error.last_success_at=hit['fetchedAt']
            raise

    def snapshot(self):
        with self.lock:
            return {'enabled':True,**self.stats,'queue':self.scheduler.snapshot()}

    def close(self):
        self.scheduler.close()
        if not any(worker.is_alive() for worker in self.scheduler.workers.values()):
            self.store.close()


def services():
    global _INSTANCE
    with _LOCK:
        if _INSTANCE is None:
            _INSTANCE = MarketCache(ROOT/'logs'/'market-cache.sqlite3')
        return _INSTANCE


def diagnostics():
    if not enabled():
        return {'enabled':False}
    return _INSTANCE.snapshot() if _INSTANCE else {'enabled':True,'queue':{'inFlight':0,'pendingCount':0}}
