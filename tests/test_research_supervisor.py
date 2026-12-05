"""실행 관리자: 분석 서비스를 실제로 띄우고 함께 종료되는지 확인."""
from pathlib import Path
import json
import sys
import time
from urllib.request import urlopen

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from research_supervisor import ResearchSupervisor  # noqa: E402


def test_supervisor_starts_and_stops(tmp_path, monkeypatch):
    monkeypatch.setenv('CHART_RESEARCH_STORE', str(tmp_path / 'e.sqlite'))
    supervisor = ResearchSupervisor(chart_url='http://127.0.0.1:8877',
                                    log_path=tmp_path / 'service.log', timeout=15)
    url = supervisor.start()
    assert url and url.startswith('http://127.0.0.1:')
    process = supervisor.process
    try:
        with urlopen(url + '/health', timeout=3) as response:
            data = json.loads(response.read().decode())
        assert data['status'] == 'ok' and data['contract'] == 'momentum-v1'
        assert supervisor._healthy() is True
    finally:
        supervisor.stop()
    assert supervisor.process is None
    deadline = time.monotonic() + 5
    while process.poll() is None and time.monotonic() < deadline:
        time.sleep(0.1)
    assert process.poll() is not None, '관리자 종료 시 서비스도 종료되어야 한다'


def test_supervisor_reports_missing_script(tmp_path):
    supervisor = ResearchSupervisor(service_script=tmp_path / 'missing.py',
                                     log_path=tmp_path / 'log.txt', timeout=2)
    assert supervisor.start() is None
    assert supervisor.process is None
