"""차트가 계산한 기술적 판단 스냅샷 보관.

차트 화면이 현재 종목·주기의 판단을 게시하면 분석 서비스가 읽는다.
펀더멘털은 포함하지 않으며, 오래된 스냅샷은 화면에서 시점을 함께 표시한다.
"""
from datetime import datetime, timezone
from threading import RLock
import json

from ai_research import service_contract

MAX_BODY = 64 * 1024
MAX_SYMBOLS = 200


class SnapshotError(ValueError):
    """스냅샷 계약 위반."""


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


class Store:
    def __init__(self, limit=MAX_SYMBOLS):
        self.lock = RLock()
        self.limit = limit
        self.items = {}

    def put(self, payload):
        problems = service_contract.validate_signal(payload)
        if problems:
            raise SnapshotError(','.join(problems))
        data = dict(payload)
        data['savedAt'] = _now()
        key = data['ticker'].upper()
        with self.lock:
            self.items[key] = data
            if len(self.items) > self.limit:
                oldest = min(self.items, key=lambda name: self.items[name]['savedAt'])
                self.items.pop(oldest, None)
        return data

    def get(self, ticker, timeframe=None):
        with self.lock:
            data = self.items.get(str(ticker).upper())
        if not data:
            return None
        if timeframe and data.get('timeframe') != timeframe:
            return None
        return data

    def clear(self):
        with self.lock:
            self.items.clear()


STORE = Store()


def _send_json(handler, status, payload):
    body = json.dumps(payload, ensure_ascii=False).encode('utf-8')
    handler.send_response(status)
    handler.send_header('Content-Type', 'application/json; charset=utf-8')
    handler.send_header('Cache-Control', 'no-store')
    handler.send_header('Content-Length', str(len(body)))
    handler.end_headers()
    handler.wfile.write(body)


def handle_post(handler):
    """POST /api/signal-snapshot — 차트 화면이 판단을 게시한다."""
    if getattr(handler, 'path', '').split('?')[0] != '/api/signal-snapshot':
        return False
    try:
        length = int(handler.headers.get('Content-Length') or 0)
    except ValueError:
        length = 0
    if length <= 0 or length > MAX_BODY:
        _send_json(handler, 400, {'ok': False, 'error': 'body-size'})
        return True
    try:
        payload = json.loads(handler.rfile.read(length).decode('utf-8'))
        STORE.put(payload)
    except (ValueError, UnicodeDecodeError, SnapshotError) as exc:
        _send_json(handler, 400, {'ok': False, 'error': str(exc)[:200]})
        return True
    _send_json(handler, 200, {'ok': True, 'savedAt': _now()})
    return True


def handle_get(handler, query):
    """GET /api/signal-snapshot?code=AAPL[&tf=D]"""
    if getattr(handler, 'path', '').split('?')[0] != '/api/signal-snapshot':
        return False
    ticker = (query.get('code', [''])[0] or '').strip().upper()[:12]
    timeframe = (query.get('tf', [''])[0] or '').strip()[:4] or None
    if not ticker:
        _send_json(handler, 400, {'ok': False, 'error': 'code-required'})
        return True
    data = STORE.get(ticker, timeframe)
    if not data:
        _send_json(handler, 404, {'ok': False, 'error': 'no-snapshot', 'ticker': ticker})
        return True
    _send_json(handler, 200, data)
    return True
