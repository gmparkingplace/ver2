"""차트 판단 스냅샷 게시·조회와 분석 연결 검사."""
from io import BytesIO
from pathlib import Path
import json
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import chart_bridge  # noqa: E402
import signal_snapshot  # noqa: E402

SIGNAL = {'contract': 'momentum-v1', 'ticker': 'AAPL', 'timeframe': 'D',
          'as_of': '2026-11-14T00:00:00Z', 'price': {'value': 356.27, 'source': 'chart-app'},
          'verdict': {'code': 'wait', 'label': '조건 대기', 'ruleVersion': 'entry-model-v1'}}


def test_store_validates_and_dedupes():
    store = signal_snapshot.Store()
    saved = store.put(dict(SIGNAL))
    assert saved['savedAt'].endswith('Z')
    assert store.get('aapl')['verdict']['code'] == 'wait'
    assert store.get('AAPL', 'D') is not None
    assert store.get('AAPL', 'W') is None
    assert store.get('MSFT') is None
    with pytest.raises(signal_snapshot.SnapshotError):
        store.put({**SIGNAL, 'verdict': {'code': 'short', 'ruleVersion': 'x'}})
    with pytest.raises(signal_snapshot.SnapshotError):
        store.put({**SIGNAL, 'timeframe': 'H8'})


def test_store_evicts_oldest():
    store = signal_snapshot.Store(limit=2)
    store.put(dict(SIGNAL))
    store.put({**SIGNAL, 'ticker': 'MSFT'})
    store.put({**SIGNAL, 'ticker': 'NVDA'})
    assert set(store.items) == {'MSFT', 'NVDA'}


class Handler:
    def __init__(self, path, body=None, headers=None):
        self.path = path
        self.rfile = BytesIO(body or b'')
        self.headers = {'Content-Length': str(len(body or b'')), **(headers or {})}
        self.wfile = BytesIO()
        self.status = None
        self.sent = {}

    def send_response(self, status):
        self.status = status

    def send_header(self, key, value):
        self.sent[key] = value

    def end_headers(self):
        pass


def test_post_and_get_handlers():
    signal_snapshot.STORE.clear()
    handler = Handler('/api/signal-snapshot', json.dumps(SIGNAL).encode())
    assert signal_snapshot.handle_post(handler) is True
    assert handler.status == 200
    assert json.loads(handler.wfile.getvalue())['ok'] is True

    getter = Handler('/api/signal-snapshot?code=AAPL')
    assert signal_snapshot.handle_get(getter, {'code': ['AAPL']}) is True
    assert getter.status == 200 and json.loads(getter.wfile.getvalue())['ticker'] == 'AAPL'

    missing = Handler('/api/signal-snapshot?code=MSFT')
    signal_snapshot.handle_get(missing, {'code': ['MSFT']})
    assert missing.status == 404


def test_post_rejects_bad_body():
    bad = Handler('/api/signal-snapshot', b'{not json')
    signal_snapshot.handle_post(bad)
    assert bad.status == 400
    empty = Handler('/api/signal-snapshot', b'')
    signal_snapshot.handle_post(empty)
    assert empty.status == 400


class Response:
    def __init__(self, body, status=200):
        self.body, self.status = body, status

    def read(self, size=-1):
        return self.body

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def test_bridge_reads_snapshot():
    opener = lambda request, timeout=None: Response(json.dumps(SIGNAL).encode())
    view = chart_bridge.fetch('http://127.0.0.1:8735', 'AAPL', opener=opener)
    assert view['available'] is True and view['verdict']['code'] == 'wait'
    assert '펀더멘털 미반영' in view['note']
    assert '기술적' in chart_bridge.limitation(view)[0]


def test_bridge_unavailable_states():
    from urllib.error import HTTPError, URLError
    def not_found(request, timeout=None):
        raise HTTPError('http://x', 404, 'no', {}, None)
    assert chart_bridge.fetch('http://x', 'AAPL', opener=not_found)['reason'] == 'no-snapshot'
    def down(request, timeout=None):
        raise URLError('down')
    assert chart_bridge.fetch('http://x', 'AAPL', opener=down)['reason'] == 'chart-app-unreachable'
    def bad(request, timeout=None):
        return Response(b'{"contract":"other"}')
    assert chart_bridge.fetch('http://x', 'AAPL', opener=bad)['reason'].startswith('contract:')
