"""실제 GET 디스패치와 저장 frames 연동 시험. 합성 메모리·로컬 달력만 사용한다."""
from copy import deepcopy
from datetime import timedelta
import http.client
import json
from pathlib import Path
import sys
import threading

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import screener_data
import sector_screener as sector
import serve_dashboard as server
import toss_market
from test_sector_screener import AS_OF, NOW, saved, engine


@pytest.fixture
def forbidden_sources(monkeypatch):
    def forbidden(*args, **kwargs):
        pytest.fail('외부 공급처·계좌·기본 설정·서비스 생성 접근 금지')
    monkeypatch.setattr(server.yf, 'Ticker', forbidden)
    monkeypatch.setattr(toss_market, 'enabled', forbidden)
    monkeypatch.setattr(toss_market.CLIENT, 'get', forbidden)
    monkeypatch.setattr(market_cache, 'services', forbidden)
    monkeypatch.setattr(market_cache, 'read_snapshot', forbidden)


@pytest.fixture
def http_server(saved, engine, monkeypatch, forbidden_sources):
    monkeypatch.setattr(server, '_provider_choice', lambda tf: 'yfinance')
    class Handler(server.H):
        def log_message(self, *args): pass
    instance = server.LocalThreadingHTTPServer(('127.0.0.1', 0), Handler)
    thread = threading.Thread(target=instance.serve_forever, daemon=True)
    thread.start()
    try:
        yield instance.server_port
    finally:
        instance.shutdown()
        instance.server_close()
        thread.join(timeout=2)


def get(port, path='/api/sector-screener', headers=None):
    conn = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
    try:
        conn.request('GET', path, headers=headers or {})
        response = conn.getresponse()
        body = response.read()
        return response.status, dict(response.getheaders()), body
    finally:
        conn.close()


def test_get_dispatch_overview_detail_and_no_store(http_server, engine):
    status, headers, body = get(http_server)
    assert status == 200 and headers['Cache-Control'] == 'no-store'
    assert headers['X-Content-Type-Options'] == 'nosniff'
    assert len(json.loads(body)['sectors']) == 11
    status, headers, body = get(http_server, '/api/sector-screener?sector=XLK')
    payload = json.loads(body)
    assert status == 200 and payload['mode'] == 'detail'
    assert payload['sector']['symbol'] == 'XLK' and len(payload['rows']) == 7
    assert [item['op'] for item in engine] == ['sectors', 'observe']


@pytest.mark.parametrize('headers', [
    {'Host': 'attacker.example'}, {'Origin': 'https://attacker.example'},
    {'Referer': 'https://attacker.example/a'}, {'Sec-Fetch-Site': 'cross-site'},
])
def test_local_only_validation_precedes_sector_dispatch(http_server, engine, headers):
    status, _, _ = get(http_server, headers=headers)
    assert status == 403 and not engine


def test_invalid_query_400_no_store_and_no_engine(http_server, engine):
    status, headers, body = get(http_server, '/api/sector-screener?sector=XLK&asOf=2026-01-01')
    assert status == 400 and headers['Cache-Control'] == 'no-store'
    assert json.loads(body)['kind'] == 'invalid-query' and not engine


def test_busy_engine_http_429_and_no_store(http_server, monkeypatch):
    def busy(request): raise sector.RequestError(429, 'sector-engine-busy')
    monkeypatch.setattr(sector, '_run', busy)
    status, headers, body = get(http_server)
    assert status == 429 and headers['Retry-After'] == '3'
    assert headers['Cache-Control'] == 'no-store'
    assert json.loads(body)['kind'] == 'sector-engine-busy'


def test_real_frames_read_only_memory_and_confirmation(saved, engine, forbidden_sources, monkeypatch):
    # saved의 모의 frames 대신 원래 함수를 복원해 실제 확정일·출처 검증을 통과시킨다.
    monkeypatch.setattr(screener_data, 'frames', saved.real_frames)
    monkeypatch.setattr(screener_data, 'expected_date', saved.real_expected)
    def forbidden(*args, **kwargs): pytest.fail('외부 요청·실제 캐시 접근 금지')
    monkeypatch.setattr(server.yf, 'Ticker', forbidden)
    monkeypatch.setattr(toss_market, 'enabled', forbidden)
    monkeypatch.setattr(toss_market.CLIENT, 'get', forbidden)
    monkeypatch.setattr(market_cache, 'enabled', lambda: False)
    monkeypatch.setattr(market_cache, 'read_snapshot', forbidden)
    monkeypatch.setattr(sector, 'CATALOG', saved.path)
    requests = []
    from test_sector_screener import engine_value
    def run(request):
        requests.append(deepcopy(request))
        return engine_value(request)
    monkeypatch.setattr(sector, '_run', run)
    before = deepcopy(screener_data._MEMORY)
    try:
        screener_data._MEMORY.clear()
        for code, row in saved.rows.items():
            screener_data.remember(row['frame'])
        # 23:00 UTC에는 당일 마감+30분을 지났다. 기준일은 로컬 달력의 당일이다.
        payload = sector.snapshot('XLK', now=NOW)
        assert payload['asOf'] == AS_OF and payload['benchmarkStatus'] == 'ready'
        assert payload['sector']['dataStatus'] == 'ready' and payload['engineStatus'] == 'ready'
        assert all(row['status'] == 'ready' for row in payload['rows'])
        # 새 봉이 있어도 원천 조회가 확정 임계 이전이면 준비 완료로 보지 않는다.
        screener_data._MEMORY['AEHR']['fetchedAt'] = (NOW - timedelta(hours=3)).isoformat()
        partial = sector.snapshot('XLK', now=NOW)
        assert partial['rows'][0]['status'] == 'unconfirmed'
        assert requests[-1]['bars']['AEHR'] == []
        assert len(requests[-1]['bundles']['XLK'][0]['symbols']) == 7
    finally:
        screener_data._MEMORY.clear()
        screener_data._MEMORY.update(before)
