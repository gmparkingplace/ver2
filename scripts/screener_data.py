"""일봉 검색용 저장 자료 읽기와 명시적 단일 종목 준비. 자동 수집 없음."""
from collections import OrderedDict
from copy import deepcopy
from datetime import datetime, timedelta, timezone
import json
import re
from threading import Lock
from time import monotonic
from urllib.parse import parse_qs, urlsplit
from zoneinfo import ZoneInfo

import market_cache
from time_contract import (_aware, _market, calendar_days, confirmation_at,
                           judgment_metadata, market_session)
from universe import market_of, norm_code

MAX_CODES = 20
MAX_QUERY = 1024
MAX_BODY = 256
MAX_SYMBOL = 24
_MEMORY = OrderedDict()
_MEMORY_LOCK = Lock()
_PREPARE_LOCK = Lock()
_LAST_PREPARE = {}
# 공개 일봉/출처/정정 메타만 전달한다. 패턴·거래·계좌·다른 주기는 제외한다.
FRAME_FIELDS = frozenset((
    'symbol', 'name', 'source', 'tf', 'candles', 'state', 'lines', 'marks',
    'fetchedAt', 'lastConfirmedTime', 'marketSession', 'confirmed',
    'confirmedPolicy', 'nextConfirmationAt', 'snapshotEligible', 'sourceDate',
    'marketAsOf', 'barAsOf', 'delayStatus', 'dailyBasisMeta', 'dataWarnings',
    'dataRevision', 'snapshotId', 'calculationVersion', 'lastSuccessAt',
    'cacheHit', 'cacheAge', 'stale', 'staleReason',
    'correction', 'corrections', 'correctionHistory', 'reconciledAt',
))


class RequestError(Exception):
    def __init__(self, status, reason):
        super().__init__(reason)
        self.status = status
        self.reason = reason


def symbol(value):
    if not isinstance(value, str) or not 1 <= len(value) <= MAX_SYMBOL:
        raise RequestError(400, 'invalid-symbol')
    value = value.strip().upper()
    # 단일 코드만 허용하며 이름 검색·쉼표·URL·공백은 받지 않는다.
    if not re.fullmatch(r'(?:\^?[A-Z][A-Z0-9]*(?:[.-][A-Z0-9]+)*|[0-9]{6}(?:\.K[QS])?)', value):
        raise RequestError(400, 'invalid-symbol')
    return norm_code(value)


def codes_from_query(query):
    if len(query) > MAX_QUERY:
        raise RequestError(414, 'query-too-long')
    args = parse_qs(query, keep_blank_values=True)
    if set(args) != {'codes'} or len(args['codes']) != 1:
        raise RequestError(400, 'invalid-codes')
    values = args['codes'][0].split(',')
    if len(values) > MAX_CODES:
        raise RequestError(400, 'too-many-codes')
    return list(dict.fromkeys(symbol(value) for value in values))


class _SavedFrame(dict):
    """remember가 교체로만 발행하는 사본. 토큰은 원천의 dataRevision과 독립이다."""
    __slots__ = ('publication',)


def remember(payload):
    """비공유 선택 차트/명시 준비의 Yahoo 성공값만 작은 메모리에 재사용한다."""
    if not isinstance(payload, dict) or payload.get('source') != 'yfinance':
        return payload
    if not payload.get('symbol') or payload.get('tf', 'D') != 'D' or not payload.get('candles'):
        return payload
    value = _SavedFrame((key, deepcopy(payload[key])) for key in FRAME_FIELDS if key in payload)
    value.publication = object()
    with _MEMORY_LOCK:
        _MEMORY[payload['symbol']] = value
        _MEMORY.move_to_end(payload['symbol'])
        while len(_MEMORY) > 64:
            _MEMORY.popitem(last=False)
    return payload


def publication_stamp(codes, *, shared):
    """이번 요청에서 읽을 저장소의 버전. 수집·서비스 초기화·설정 변경 없음."""
    if shared:
        return market_cache.snapshot_stamp()
    with _MEMORY_LOCK:
        return ('memory', tuple(_MEMORY[code].publication if code in _MEMORY else None
                                for code in codes))


def expected_date(code, now):
    """현재 시각에 마감+30분을 지난 최신 정규 거래일. 코인은 UTC 경계."""
    market, tz = _market(code)
    today = now.astimezone(ZoneInfo(tz)).date()
    if market == 'continuous':
        day = (now - timedelta(minutes=30)).date() - timedelta(days=1)
        return day.isoformat()
    days = calendar_days(market, today.isoformat(), source='yfinance')
    completed = [day for day, intervals in days.items() if intervals and
                 max(end for _, end in intervals) + timedelta(minutes=30) <= now]
    if not completed:
        raise ValueError('exchange-calendar-unavailable')
    return max(completed)


def row(code, payload, now):
    result = dict(symbol=code, status='missing', expectedDate=None, frame=None)
    # 캘린더 미확인은 누락/오래됨보다 우선하는 보류 사유다.
    try:
        expected = expected_date(code, now)
        result['expectedDate'] = expected
    except Exception:
        result.update(status='calendar', reason='calendar-unavailable')
        if isinstance(payload, dict):
            result['frame'] = {k: deepcopy(v) for k, v in payload.items() if k in FRAME_FIELDS}
        return result
    if payload is None:
        return {**result, 'reason': 'no-saved-frame'}
    if not isinstance(payload, dict) or payload.get('symbol') != code:
        return {**result, 'status': 'cache-error', 'reason': 'invalid-saved-frame'}
    if payload.get('source') != 'yfinance' or payload.get('tf', 'D') != 'D':
        return {**result, 'status': 'unsupported', 'reason': 'unsupported-source'}
    if not (isinstance(payload.get('state'), list) and
            isinstance(payload.get('lines'), dict) and isinstance(payload.get('marks'), dict)):
        return {**result, 'status': 'cache-error', 'reason': 'invalid-saved-frame'}
    # JSON으로 전달 불가능한 손상도 이 종목에만 격리한다.
    json.dumps(payload, allow_nan=False)
    out = {k: deepcopy(v) for k, v in payload.items() if k in FRAME_FIELDS}
    session = market_session(code, now=now, source='yfinance')
    out = judgment_metadata(out, code, market_of(code)[0], 'D', now=now, session=session)
    result['frame'] = out
    if session.get('state') == 'unknown':
        return {**result, 'status': 'calendar', 'reason': 'calendar-unavailable'}
    candles = out.get('candles')
    if not isinstance(candles, list) or not candles:
        return {**result, 'reason': 'no-saved-candles'}
    dates = [item['time'] for item in candles]
    if any(not isinstance(day, str) or not re.fullmatch(r'\d{4}-\d{2}-\d{2}', day) for day in dates):
        return {**result, 'status': 'cache-error', 'reason': 'invalid-daily-dates'}
    if dates != sorted(set(dates)):
        return {**result, 'status': 'cache-error', 'reason': 'invalid-daily-order'}
    if dates[-1] < expected or out.get('stale') or payload.get('lastError'):
        return {**result, 'status': 'stale', 'reason': 'saved-frame-behind'}
    if expected not in dates:
        return {**result, 'status': 'unconfirmed', 'reason': 'expected-candle-missing'}
    try:
        fetched = _aware(out.get('fetchedAt'))
        threshold = confirmation_at(code, market_of(code)[0], expected, 'D', source='yfinance')
    except (ValueError, TypeError):
        return {**result, 'status': 'unconfirmed', 'reason': 'source-time-unavailable'}
    if fetched > now or fetched < threshold or out.get('lastConfirmedTime') != expected:
        return {**result, 'status': 'unconfirmed', 'reason': 'source-refresh-required'}
    return {**result, 'status': 'ready'}


def frames(codes, provider='yfinance', now=None, *, shared=None):
    now = _aware(now or datetime.now(timezone.utc))
    rows = []
    if shared is None:
        shared = provider == 'yfinance' and market_cache.enabled()
    for code in codes:
        if provider != 'yfinance':
            rows.append(dict(symbol=code, status='unsupported', expectedDate=None,
                             frame=None, reason='unsupported-provider-mode'))
            continue
        try:
            if shared:
                payload = market_cache.read_snapshot('yfinance', code, 'D')
            else:
                with _MEMORY_LOCK:
                    # remember는 새 사본으로 교체하고 row가 반환 자료를 분리한다.
                    payload = _MEMORY.get(code)
            rows.append(row(code, payload, now))
        except Exception:
            rows.append(dict(symbol=code, status='cache-error', expectedDate=None,
                             frame=None, reason='saved-frame-unreadable'))
    return dict(rows=rows, checkedAt=now.isoformat())


def prepare(code, provider, collect, now=None):
    if provider != 'yfinance':
        raise RequestError(409, 'unsupported-provider-mode')
    if not _PREPARE_LOCK.acquire(blocking=False):
        raise RequestError(409, 'prepare-busy')
    try:
        tick = monotonic()
        if tick - _LAST_PREPARE.get(code, float('-inf')) < 3:
            raise RequestError(429, 'prepare-duplicate')
        for previous, stamp in list(_LAST_PREPARE.items()):
            if tick - stamp >= 3:
                del _LAST_PREPARE[previous]
        _LAST_PREPARE[code] = tick
        try:
            payload = collect(code)
            remember(payload)
            checked = _aware(now or datetime.now(timezone.utc))
            result = row(code, payload, checked)
        except Exception:
            # 공급처 예외 문자열·설정·인증 자료는 응답에 넣지 않는다.
            raise RequestError(503, 'prepare-unavailable') from None
        return dict(rows=[result], checkedAt=checked.isoformat())
    finally:
        _PREPARE_LOCK.release()


def _unique_object(pairs):
    value = {}
    for key, item in pairs:
        if key in value:
            raise ValueError('duplicate-json-key')
        value[key] = item
    return value


def handle(handler, provider_choice, collect):
    """기존 루프백 핸들러 경계 내부에서만 실행한다."""
    target = urlsplit(handler.path)
    if target.path not in ('/api/screener/frames', '/api/screener/prepare'):
        return False
    headers = [('Cache-Control', 'no-store')]
    try:
        if target.path.endswith('/frames'):
            if handler.command != 'GET':
                raise RequestError(405, 'method-not-allowed')
            payload = frames(codes_from_query(target.query), provider=provider_choice('D'))
        else:
            if handler.command != 'POST':
                raise RequestError(405, 'method-not-allowed')
            if target.query:
                raise RequestError(400, 'invalid-query')
            if handler.headers.get('X-Chart-Screener') != '1':
                raise RequestError(403, 'explicit-prepare-required')
            if handler.headers.get('Transfer-Encoding'):
                raise RequestError(400, 'invalid-body-length')
            if handler.headers.get_content_type() != 'application/json':
                raise RequestError(415, 'json-required')
            lengths = handler.headers.get_all('Content-Length', [])
            if len(lengths) != 1 or not lengths[0].isdigit():
                raise RequestError(400, 'invalid-body-length')
            length = int(lengths[0])
            if not 0 < length <= MAX_BODY:
                raise RequestError(413, 'body-too-large')
            try:
                body = handler.rfile.read(length)
                value = json.loads(body, object_pairs_hook=_unique_object)
            except (ValueError, UnicodeError):
                raise RequestError(400, 'invalid-json') from None
            if not isinstance(value, dict) or set(value) != {'symbol'}:
                raise RequestError(400, 'single-symbol-required')
            code = symbol(value['symbol'])
            payload = prepare(code, provider_choice('D'), collect)
        handler._send_json(200, payload, headers)
    except RequestError as error:
        handler.close_connection = True
        if error.status == 429:
            headers.append(('Retry-After', '3'))
        handler._send_json(error.status, {'error': error.reason, 'kind': error.reason}, headers)
    except Exception:
        handler.close_connection = True
        handler._send_json(503, {'error': 'screener-unavailable', 'kind': 'screener-unavailable'}, headers)
    return True
