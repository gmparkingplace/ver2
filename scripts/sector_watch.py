"""로컬 서버가 소유하는 동의형 ETF 일봉 작업자. 상태 조회는 수집을 시작하지 않는다."""
from datetime import date, datetime, timezone
from email.utils import parsedate_to_datetime
import json
import math
import os
from pathlib import Path
import random
import tempfile
from threading import Event, Lock, RLock, Thread
from time import time
from urllib.parse import urlsplit

import market_cache
from market_store import epoch
from request_scheduler import QueueBusy
import screener_data
import sector_feature
import sector_screener

ROOT = Path(__file__).resolve().parents[1]
STATE = ROOT / 'logs' / 'sector-etf-watch.json'
MAX_ETFS, MAX_TRIES, MIN_INTERVAL = 13, 2, 6
POLL = 60


def _utc(t):
    return datetime.fromtimestamp(t, timezone.utc)


def _stamp(t):
    return _utc(t).isoformat(timespec='seconds') if t else None


def _reset():
    return dict(version=1, enabled=False, day=None, slots={}, lastAttempt=0,
                providerUntil=0, lastSuccessAt=None)


def _number(value):
    return type(value) in (int, float) and math.isfinite(value) and 0 <= value < 253402300799


def _read(path):
    try:
        with path.open('rb') as stream:
            raw = stream.read(32769)
    except FileNotFoundError:
        return _reset()
    if len(raw) > 32768:
        raise ValueError('watch-state-invalid')
    obj = json.loads(raw, object_pairs_hook=screener_data._unique_object)
    if (not isinstance(obj, dict) or set(obj) != set(_reset()) or obj['version'] != 1 or
            type(obj['enabled']) is not bool or not isinstance(obj['slots'], dict) or len(obj['slots']) > 26 or
            not _number(obj['providerUntil']) or not _number(obj['lastAttempt'])):
        raise ValueError('watch-state-invalid')
    if obj['day'] is not None:
        date.fromisoformat(obj['day'])
    if obj['lastSuccessAt'] is not None and (not isinstance(obj['lastSuccessAt'], str) or
                                             not _number(epoch(obj['lastSuccessAt']))):
        raise ValueError('watch-state-invalid')
    if obj['day'] is None and obj['slots']:
        raise ValueError('watch-slot-invalid')
    for code, slot in obj['slots'].items():
        if (not sector_screener._symbol(code) or not isinstance(slot, dict) or
                set(slot) != {'tries', 'due', 'done', 'reason', 'fetchedAt'} or
                type(slot['tries']) is not int or not 0 <= slot['tries'] <= MAX_TRIES or
                not _number(slot['due']) or type(slot['done']) is not bool):
            raise ValueError('watch-slot-invalid')
    if sum(s['tries'] for s in obj['slots'].values()) > MAX_TRIES * MAX_ETFS:
        raise ValueError('watch-budget-invalid')
    return obj


def _write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=path.parent,
                                     prefix='.sector-watch-', suffix='.tmp', delete=False) as stream:
        tmp = Path(stream.name)
        try:
            json.dump(value, stream, ensure_ascii=False, allow_nan=False)
            stream.flush()
            os.fsync(stream.fileno())
        except BaseException:
            stream.close()
            tmp.unlink(missing_ok=True)
            raise
    try:
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)


class Lease:
    """프로세스 종료 시 풀리는 배타 잠금. 실행 중 파일 자체를 지우거나 교체하지 않는다."""
    def __init__(self, state_path):
        path = state_path.with_suffix('.lock')
        path.parent.mkdir(parents=True, exist_ok=True)
        self.stream = path.open('a+b')
        try:
            if os.name == 'nt':
                import msvcrt
                self.stream.seek(0)
                if not self.stream.read(1):
                    self.stream.write(b'0')
                    self.stream.flush()
                self.stream.seek(0)
                msvcrt.locking(self.stream.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(self.stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            self.stream.close()
            raise RuntimeError('watch-owned-by-other-server') from None

    def close(self):
        self.stream.close()


def _symbols():
    from sector_catalog import watch_symbols
    result = tuple(watch_symbols())
    if not 1 <= len(result) <= MAX_ETFS or result[0] != 'IWM' or len(set(result)) != len(result):
        raise ValueError('watch-catalog-limit')
    return result


def _gate():
    from serve_dashboard import _provider_choice
    if not sector_feature.enabled():
        return 'explorer-disabled'
    if not market_cache.enabled():
        return 'shared-cache-disabled'
    if _provider_choice('D') != 'yfinance':
        return 'unsupported-provider-mode'
    return None


def _calendar(now):
    day = screener_data.expected_date('IWM', _utc(now))
    return day, sector_screener._sessions(day)


def _evidence(code, frame, now, target):
    day, sessions = target
    try:
        row = screener_data.row(code, frame, _utc(now))
        bars = sector_screener._bars(row, day, sessions, observation=True)
        return bool(bars), (frame or {}).get('fetchedAt'), row.get('reason') or row['status']
    except (KeyError, IndexError, TypeError, AttributeError, ValueError, OverflowError):
        # 한 심볼의 손상 자료 때문에 다른 ETF까지 멈추지 않는다.
        return False, None, 'invalid-saved-frame'


def _load(code):
    return market_cache.read_snapshot('yfinance', code, 'D')


class UnconfirmedFrame(ValueError):
    """원천은 응답했으나 이 슬롯을 확정할 수 없음. 기존 스냅숏은 보존한다."""


def _collect(code, cache_ok, reserve, owner):
    from serve_dashboard import lookup, _with_meta

    def source(force):
        reserve()  # 병합·캐시 적중·대기열 탈락은 원천 시도 예산에 넣지 않는다.
        candidate = _with_meta(*lookup(code, force=True))
        if not cache_ok(candidate):
            # 공유 저장소의 직전 정상 자료를 미확정·불연속 응답으로 교체하지 않는다.
            raise UnconfirmedFrame()
        return candidate

    return market_cache.services().lookup('yfinance', code, 'D', source, True, background=True,
                                          priority=3, cache_ok=cache_ok, owner=owner)


def _cancel(owner):
    service = market_cache._INSTANCE  # 중지 때문에 공유 저장소를 만들지 않는다.
    if service is not None:
        service.scheduler.cancel_pending(owner)


def is_rate_limited(error):
    return (type(error).__name__ == 'YFRateLimitError' or getattr(error, 'status', None) == 429 or
            getattr(getattr(error, 'response', None), 'status_code', None) == 429)


def retry_until(error, now):
    # 공급처가 초 또는 HTTP 날짜 중 어느 쪽을 돌려줘도 그 시점보다 먼저 재시도하지 않는다.
    hints = [getattr(error, 'retry_after', None), getattr(error, 'retry_at', None),
             (getattr(getattr(error, 'response', None), 'headers', None) or {}).get('Retry-After')]
    stamps = []
    for index, value in enumerate(hints):
        if value is None:
            continue
        try:
            # retry_at은 절대 시각이고 retry_after와 숫자 Retry-After는 초 단위 지연이다.
            moment = float(value) if index == 1 else now + float(value)
        except (TypeError, ValueError, OverflowError):
            try:
                moment = epoch(value)
            except (ValueError, TypeError, AttributeError):
                try:
                    moment = parsedate_to_datetime(value).timestamp()
                except (TypeError, ValueError, OverflowError):
                    continue
        if _number(moment):
            stamps.append(moment)
    return max([now + MIN_INTERVAL, *stamps]) if stamps else now + 60


class SectorWatch:
    def __init__(self, path=None, *, clock=time, jitter=random.random, symbols=_symbols, gate=_gate,
                 calendar=_calendar, load=_load, evidence=_evidence, collect=_collect, cancel=_cancel):
        self.path = Path(path) if path is not None else STATE
        self.clock, self.jitter, self.symbols, self.gate = clock, jitter, symbols, gate
        self.calendar, self.load, self.evidence, self.collect, self.cancel = calendar, load, evidence, collect, cancel
        self.lock, self.stepping, self.wake = RLock(), Lock(), Event()
        self.token, self.thread, self.lease = object(), None, None
        self.closed, self.read_error = False, False
        self.checked, self.due, self.current = 0, 0, None
        self.state, self.reason, self.verified, self.codes = 'off', None, set(), ()
        self.data = _reset()
        self._reload()
        if self.data['enabled'] and not self.read_error:
            self.state = 'waiting'

    def _reload(self):
        try:
            self.data = _read(self.path)
            self.read_error = False
        except (OSError, KeyError, TypeError, ValueError, OverflowError):
            self.read_error = True
            self.state, self.reason = 'blocked', 'watch-state-unreadable'

    def _own(self):
        if self.lease is None:
            self.lease = Lease(self.path)
            self._reload()  # 다른 서버가 저장한 예산을 옛 메모리로 덮어쓰지 않는다.
        if self.read_error:
            raise ValueError('watch-state-unreadable')

    def _save(self):
        _write(self.path, self.data)

    def start(self):
        """서버를 실제 소유하는 실행 경로에서만 호출. 기본값에서는 파일도 만들지 않는다."""
        with self.lock:
            if self.read_error or self.closed or not self.data['enabled']:
                return
            try:
                self._own()
                if self.data['enabled']:
                    self._launch()
            except (OSError, RuntimeError, ValueError) as exc:
                self.state, self.reason = 'blocked', ('watch-owned-by-other-server' if isinstance(exc, RuntimeError)
                                                      else 'watch-state-unreadable')

    def _launch(self):
        self.wake.set()
        if self.thread is None or not self.thread.is_alive():
            self.thread = Thread(target=self._run, name='chart-sector-etf', daemon=True)
            self.thread.start()

    def configure(self, enabled, *, launch=True):
        if type(enabled) is not bool:
            raise ValueError('enabled-boolean-required')
        with self.lock:
            if self.closed:
                raise RuntimeError('server-stopping')
            self._own()
            if self.data['enabled'] != enabled:
                self.data['enabled'] = enabled
                try:
                    self._save()
                except OSError:
                    self._reload()
                    raise
                old, self.token = self.token, object()
                self.cancel(old)
                self.verified.clear()
                self.state, self.reason, self.due = ('waiting' if enabled else 'off'), None, 0
            self.wake.set()
            if enabled and launch:
                self._launch()
            return self.status()

    def status(self):
        with self.lock:
            try:
                codes = self.symbols()
                gate = self.gate()
            except Exception:
                codes, gate = (), 'catalog-unavailable'
            enabled = self.data['enabled']
            reason = self.reason if self.state == 'blocked' and self.reason else gate or self.reason
            status = ('blocked' if self.read_error else 'off' if not enabled else
                      'blocked' if gate else self.state)
            return dict(enabled=enabled, status=status, reason=reason, total=len(codes),
                        completed=len(self.verified.intersection(codes)), asOf=self.data['day'],
                        currentSymbol=self.current if enabled else None, checkedAt=_stamp(self.checked),
                        lastSuccessAt=self.data['lastSuccessAt'], nextCheckAt=_stamp(self.due) if enabled else None,
                        lastAttemptAt=_stamp(self.data['lastAttempt']),
                        attempts=sum(s['tries'] for s in self.data['slots'].values()), available=not gate and not self.read_error)

    def _active(self, token):
        return self.data['enabled'] and not self.closed and self.token is token and not self.read_error

    def _wait(self, state, reason, until):
        self.state, self.reason, self.due = state, reason, until

    def _done(self, code, fetched):
        slot = self.data['slots'][code]
        slot.update(done=True, fetchedAt=fetched, reason=None, due=0)
        last = self.data['lastSuccessAt']
        if last is None or epoch(fetched) > epoch(last):
            self.data['lastSuccessAt'] = fetched
        self.verified.add(code)
        self._save()

    def _reserve(self, token, code, target):
        with self.lock:
            now, slot = self.clock(), self.data['slots'].get(code)
            if (not self._active(token) or self.gate() or self.calendar(now)[0] != target[0] or
                    code not in self.symbols() or not slot or slot['tries'] >= MAX_TRIES or
                    sum(s['tries'] for s in self.data['slots'].values()) >= MAX_ETFS * MAX_TRIES or
                    now < max(self.data['providerUntil'], self.data['lastAttempt'] + MIN_INTERVAL, slot['due'])):
                raise QueueBusy('watch-deferred')
            slot.update(tries=slot['tries'] + 1, done=False, due=now + 30, reason='attempt-started')
            self.data['lastAttempt'] = now
            self._save()  # 이 기록이 실패하면 공급처에 도달하지 않는다.

    def step(self):
        if not self.stepping.acquire(blocking=False):
            return
        try:
            self._step()
        finally:
            self.stepping.release()

    def _step(self):
        with self.lock:
            token, now = self.token, self.clock()
            if not self._active(token) or self.lease is None:
                return
            self.checked = now
            gate = self.gate()
            if gate:
                return self._wait('blocked', gate, now + POLL)
            try:
                codes = self.symbols()
            except Exception:
                return self._wait('blocked', 'catalog-unavailable', now + POLL)
            try:
                target = self.calendar(now)
            except Exception:
                return self._wait('blocked', 'calendar-unavailable', now + POLL)
            day = target[0]
            if self.data['day'] and self.data['day'] > day:
                return self._wait('blocked', 'clock-behind', now + POLL)
            if self.data['day'] != day:
                self.data.update(day=day, slots={})
                self.verified.clear()
                self._save()
            slots = self.data['slots']
            for code in codes:
                slots.setdefault(code, dict(tries=0, due=0, done=False, reason=None, fetchedAt=None))
            # 첫 시도를 모두 돌고 나서 실패한 대상을 재시도한다. 한 대상의 실패가 나머지를 막지 않는다.
            order = sorted((c for c in codes if c not in self.verified), key=lambda c: slots[c]['tries'])
            code, next_due = None, now + POLL
            # 재시작 때 저장된 완료 표지만 믿지 않고 현재 계산 버전의 실제 저장값을 확인한다.
            for candidate in order:
                slot = slots[candidate]
                ok, fetched, why = self.evidence(candidate, self.load(candidate), now, target)
                if ok:
                    self._done(candidate, fetched)
                    continue
                slot.update(done=False, fetchedAt=fetched)
                if slot['tries'] >= MAX_TRIES:
                    continue
                if now < slot['due']:
                    next_due = min(next_due, slot['due'])
                    continue
                code = candidate
                break
            if len(self.verified.intersection(codes)) == len(codes):
                return self._wait('ready', None, now + POLL)
            if self.data['providerUntil'] > now:
                return self._wait('waiting-rate-limit', 'rate-limited', self.data['providerUntil'])
            if code is None or sum(s['tries'] for s in slots.values()) >= MAX_ETFS * MAX_TRIES:
                exhausted = all(c in self.verified or slots[c]['tries'] >= MAX_TRIES for c in codes)
                return self._wait('error' if exhausted else 'waiting', 'attempt-budget' if exhausted else 'retry-wait', next_due)
            if now < self.data['lastAttempt'] + MIN_INTERVAL:
                return self._wait('waiting', 'spacing', self.data['lastAttempt'] + MIN_INTERVAL)
            self.current = code
            self._wait('collecting', None, 0)
        # 네트워크 중 설정 API와 끄기는 위 잠금을 기다리지 않는다.
        try:
            value = self.collect(code, lambda hit: self.evidence(code, hit, self.clock(), target)[0],
                                 lambda: self._reserve(token, code, target), token)
            ok, fetched, reason = self.evidence(code, value, self.clock(), target)
            limited = None
        except Exception as exc:
            ok, fetched = False, None
            limited = retry_until(exc, self.clock()) if is_rate_limited(exc) else None
            reason = ('rate-limited' if limited else 'queue-busy' if isinstance(exc, QueueBusy)
                      else 'source-refresh-required' if isinstance(exc, UnconfirmedFrame) else 'provider-unavailable')
        with self.lock:
            self.current = None
            now = self.clock()
            # 이미 원천에 도달한 작업의 제한은 끄고 바로 다시 켜도 보존한다.
            if limited:
                self.data['providerUntil'] = max(self.data['providerUntil'], limited)
                self._save()
            if not self._active(token):
                return
            if ok:
                self._done(code, fetched)
            else:
                slot = slots[code]
                delay = MIN_INTERVAL if reason == 'queue-busy' else 30 * 2**max(0, slot['tries']-1) + self.jitter() * 3
                slot.update(reason=reason, due=now + delay, done=False, fetchedAt=fetched)
                self._save()
            complete = len(self.verified.intersection(codes)) == len(codes)
            self._wait('ready' if complete else 'waiting-rate-limit' if limited else 'waiting',
                       None if ok else reason, max(now + (POLL if complete else MIN_INTERVAL), limited or 0))

    def _run(self):
        try:
            while True:
                with self.lock:
                    if self.closed:
                        return
                    self.wake.clear()
                try:
                    self.step()
                except Exception:
                    with self.lock:
                        self._wait('blocked', 'watch-state-or-cache-unavailable', self.clock() + POLL)
                with self.lock:
                    if self.closed:
                        return
                    delay = max(0.2, min(POLL, self.due - self.clock())) if self.data['enabled'] else None
                self.wake.wait(delay)
        finally:
            with self.lock:
                if self.closed and self.lease:
                    self.lease.close()
                    self.lease = None

    def close(self):
        with self.lock:
            self.closed = True
            self.cancel(self.token)
            self.wake.set()
            thread = self.thread
        if thread:
            thread.join(timeout=2)
        with self.lock:
            if self.lease and (thread is None or not thread.is_alive()):
                self.lease.close()
                self.lease = None


def handle(handler):
    target = urlsplit(handler.path)
    if target.path not in ('/api/sector-watch/status', '/api/sector-watch/settings'):
        return False
    headers = [('Cache-Control', 'no-store')]
    err = screener_data.RequestError
    try:
        if target.query:
            raise err(400, 'invalid-query')
        status = target.path.endswith('/status')
        if handler.command != ('GET' if status else 'POST'):
            raise err(405, 'method-not-allowed')
        worker = getattr(handler.server, 'sector_watch', None)
        if worker is None:
            raise err(503, 'watch-runtime-unavailable')
        if status:
            data = worker.status()
        else:
            # 로컬 도구는 Origin 없이도 명시 요청할 수 있다. 브라우저가 보낸
            # Origin은 같은 포트뿐 아니라 실제 Host와도 일치해야 한다.
            origins = handler.headers.get_all('Origin') or []
            if origins and origins != ['http://' + handler.headers['Host']]:
                raise err(403, 'same-origin-required')
            if handler.headers.get_all('X-Chart-Sector-Watch') != ['1']:
                raise err(403, 'explicit-setting-required')
            if handler.headers.get_content_type() != 'application/json':
                raise err(415, 'json-required')
            lengths = handler.headers.get_all('Content-Length') or []
            if handler.headers.get('Transfer-Encoding') or len(lengths) != 1 or not lengths[0].isdigit():
                raise err(400, 'invalid-body-length')
            if not 0 < int(lengths[0]) <= 64:
                raise err(413, 'body-too-large')
            value = json.loads(handler.rfile.read(int(lengths[0])), object_pairs_hook=screener_data._unique_object)
            if not isinstance(value, dict) or set(value) != {'enabled'} or type(value['enabled']) is not bool:
                raise err(400, 'enabled-boolean-required')
            data = worker.configure(value['enabled'])
        handler._send_json(200, data, headers)
    except (ValueError, UnicodeError, err, OSError, RuntimeError) as exc:
        handler.close_connection = True
        code, reason = (exc.status, exc.reason) if isinstance(exc, err) else (400, 'invalid-json')
        if isinstance(exc, RuntimeError):
            code, reason = 409, 'watch-owned-or-stopping'
        if isinstance(exc, OSError) or str(exc) == 'watch-state-unreadable':
            code, reason = 503, 'watch-state-unavailable'
        handler._send_json(code, {'error': reason, 'kind': reason}, headers)
    return True
