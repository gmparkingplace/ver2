"""분석 서비스 계약·로컬 HTTP 동작 검사. 외부 네트워크는 쓰지 않는다."""
from http.client import HTTPConnection
from pathlib import Path
import json
import sys
import threading

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402
from ai_research import service_contract  # noqa: E402
from ai_research import store as S  # noqa: E402
import research_service  # noqa: E402


def seed(tmp_path):
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    db.add_document(C.SourceDocument(
        doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
        title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
        content_hash='a' * 64))
    db.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                       basis='reported', source_doc_id='sec-a', locator='us-gaap:Revenues',
                       period_start='2025-10-01', period_end='2025-12-31'))
    db.add_event(C.Event(company='AAPL', kind='financial-check', headline='10-Q 공시',
                         occurred_at='2026-02-01', published_at='2026-02-01T00:00:00Z',
                         novelty='new', cluster_key='filing-1', source_doc_ids=('sec-a',)))
    db.close()
    return tmp_path / 'e.sqlite'


@pytest.fixture
def server(tmp_path):
    path = seed(tmp_path)
    httpd = research_service.make_server(0, path)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        yield {'port': httpd.server_address[1], 'path': path}
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)


def call(port, path, host=None, origin=None):
    conn = HTTPConnection('127.0.0.1', port, timeout=5)
    headers = {}
    if host is not None:
        headers['Host'] = host
    if origin is not None:
        headers['Origin'] = origin
    conn.request('GET', path, headers=headers)
    response = conn.getresponse()
    body = response.read()
    result = (response.status, dict(response.getheaders()), body)
    conn.close()
    return result


def test_health_contract(server):
    status, headers, body = call(server['port'], '/health')
    data = json.loads(body)
    assert status == 200 and headers['Content-Type'].startswith('application/json')
    assert data['contract'] == 'momentum-v1' and data['status'] == 'ok'
    assert data['store']['documents'] == 1 and data['storePresent'] is True
    assert service_contract.validate(data) == []


def test_summary_available(server):
    status, _, body = call(server['port'], '/summary?code=aapl')
    data = json.loads(body)
    assert status == 200 and data['available'] is True
    assert data['contract'] == 'momentum-v1' and data['ticker'] == 'AAPL'
    assert data['metrics'] and service_contract.validate(data) == []


def test_packet_returns_evidence(server):
    status, _, body = call(server['port'], '/packet?code=AAPL')
    data = json.loads(body)
    assert status == 200 and data['contract'] == 'momentum-v1'
    assert data['facts'] and data['company']['ticker'] == 'AAPL'


def test_bad_requests(server):
    assert call(server['port'], '/summary')[0] == 400
    assert call(server['port'], '/summary?code=BAD%20CODE')[0] == 400
    status, _, body = call(server['port'], '/nope')
    assert status == 404 and json.loads(body)['error'] == 'bad-request'


def test_missing_store(tmp_path):
    httpd = research_service.make_server(0, tmp_path / 'missing.sqlite')
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        status, _, body = call(httpd.server_address[1], '/summary?code=AAPL')
        assert status == 404 and json.loads(body)['error'] == 'no-store'
        health, _, raw = call(httpd.server_address[1], '/health')
        assert health == 200 and json.loads(raw)['storePresent'] is False
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)


def test_loopback_host_and_origin(server):
    assert call(server['port'], '/health', host='evil.example')[0] == 403
    status, headers, _ = call(server['port'], '/health', origin='http://127.0.0.1:8735')
    assert status == 200 and headers.get('Access-Control-Allow-Origin') == 'http://127.0.0.1:8735'
    _, headers, _ = call(server['port'], '/health', origin='http://evil.example')
    assert 'Access-Control-Allow-Origin' not in headers


def test_signal_contract_validation():
    payload = {'contract': 'momentum-v1', 'ticker': 'AAPL', 'timeframe': 'D',
               'as_of': '2026-11-14T00:00:00Z', 'price': {'value': 100.0, 'currency': 'USD'},
               'verdict': {'code': 'sell', 'ruleVersion': 'r1'}}
    assert service_contract.validate_signal(payload) == []
    assert 'verdict-code-invalid' in service_contract.validate_signal(
        {**payload, 'verdict': {'code': 'short', 'ruleVersion': 'r1'}})
    assert 'timeframe-invalid' in service_contract.validate_signal(
        {**payload, 'timeframe': 'H8'})
    assert 'price-missing' in service_contract.validate_signal(
        {**payload, 'price': None})


def test_contract_validation():
    assert service_contract.validate({'contract': 'momentum-v1', 'status': 'ok'}) == []
    assert 'contract-mismatch' in service_contract.validate({'status': 'ok'})
    problems = service_contract.validate({'contract': 'momentum-v1', 'available': True,
                                          'ticker': 'AAPL', 'metrics': []})
    assert 'coverage-missing' in problems
    assert service_contract.validate(service_contract.error('no-store', '없음')) == []
    assert 'error-code-unknown' in service_contract.validate(
        {'contract': 'momentum-v1', 'error': 'weird', 'message': 'x'})
