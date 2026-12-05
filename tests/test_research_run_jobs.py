"""화면 실행 분석 작업과 서비스 엔드포인트 검사. 실제 수집·AI는 호출하지 않는다."""
from http.client import HTTPConnection
from pathlib import Path
import json
import sys
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import run_jobs  # noqa: E402
import research_service  # noqa: E402


def make_work(result=None, error=None):
    calls = []

    def work(ticker, progress, force=False):
        calls.append(ticker)
        for key in ('filings', 'market', 'analysis'):
            progress(key)
            time.sleep(0.01)
        if error:
            raise error
        return result or {'run_id': 'run-test'}
    work.calls = calls
    return work


def test_runner_success_and_steps():
    runner = run_jobs.Runner(make_work())
    job = runner.start('aapl')
    assert job['ticker'] == 'AAPL' and job['status'] == 'running'
    deadline = time.time() + 5
    while runner.status(job['id'])['status'] == 'running' and time.time() < deadline:
        time.sleep(0.02)
    done = runner.status(job['id'])
    assert done['status'] == 'done' and done['runId'] == 'run-test'
    assert all(step['status'] == 'done' for step in done['steps'])
    assert done['finishedAt']


def test_runner_failure_marks_failed():
    runner = run_jobs.Runner(make_work(error=ValueError('boom')))
    job = runner.start('AAPL')
    deadline = time.time() + 5
    while runner.status(job['id'])['status'] == 'running' and time.time() < deadline:
        time.sleep(0.02)
    failed = runner.status(job['id'])
    assert failed['status'] == 'failed' and 'boom' in failed['error']
    assert any(step['status'] == 'failed' for step in failed['steps'])
    done = [step['status'] for step in failed['steps'][:2]]
    assert done == ['done', 'done'], '실패 전 단계는 완료로 남아야 한다'


def test_runner_rejects_concurrent():
    runner = run_jobs.Runner(make_work())
    runner.start('AAPL')
    try:
        runner.start('MSFT')
    except run_jobs.Busy:
        pass
    else:
        raise AssertionError('동시 실행은 거부해야 한다')
    deadline = time.time() + 5
    while runner.active and time.time() < deadline:
        time.sleep(0.02)


class FakeRunner:
    def __init__(self):
        self.jobs = {}

    def start(self, ticker, force=False):
        job = {'id': 'job-1', 'ticker': ticker, 'status': 'running',
               'steps': [{'id': 'filings', 'label': '공시', 'status': 'running'}],
               'step': 'filings', 'startedAt': '2026-11-15T00:00:00Z',
               'finishedAt': None, 'error': None, 'runId': None}
        self.jobs[job['id']] = job
        return dict(job)

    def status(self, job_id):
        return self.jobs.get(job_id)

    def latest(self, ticker):
        return next(iter(self.jobs.values()), None)


def call(port, method, path, body=None):
    conn = HTTPConnection('127.0.0.1', port, timeout=5)
    headers = {'Content-Type': 'application/json'} if body else {}
    conn.request(method, path, body=json.dumps(body).encode() if body else None, headers=headers)
    response = conn.getresponse()
    payload = response.read()
    conn.close()
    return response.status, json.loads(payload)


def test_service_analyze_endpoints(tmp_path):
    runner = FakeRunner()
    httpd = research_service.make_server(0, tmp_path / 'e.sqlite', runner=runner)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    port = httpd.server_address[1]
    try:
        status, data = call(port, 'POST', '/analyze', {'code': 'AAPL'})
        assert status == 202 and data['jobId'] == 'job-1' and data['contract'] == 'momentum-v1'
        status, data = call(port, 'GET', '/analysis-job?id=job-1')
        assert status == 200 and data['status'] == 'running'
        status, data = call(port, 'GET', '/analysis-job?id=missing')
        assert status == 404
        status, data = call(port, 'POST', '/analyze', {'code': 'bad code'})
        assert status == 400
        status, data = call(port, 'GET', '/analysis-jobs?code=AAPL')
        assert status == 200 and data['job']['id'] == 'job-1'
        status, data = call(port, 'GET', '/health')
        assert data['analysisEnabled'] is True
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)


def test_service_disables_analysis(tmp_path):
    httpd = research_service.make_server(0, tmp_path / 'e.sqlite', runner=None)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    port = httpd.server_address[1]
    try:
        status, data = call(port, 'POST', '/analyze', {'code': 'AAPL'})
        assert status == 503 and data['error'] == 'internal'
        status, data = call(port, 'GET', '/health')
        assert data['analysisEnabled'] is False
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)


def test_busy_returns_conflict(tmp_path):
    class BusyRunner(FakeRunner):
        def start(self, ticker, force=False):
            raise run_jobs.Busy('busy')
    httpd = research_service.make_server(0, tmp_path / 'e.sqlite', runner=BusyRunner())
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        status, data = call(httpd.server_address[1], 'POST', '/analyze', {'code': 'AAPL'})
        assert status == 409 and data['error'] == 'busy'
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)
