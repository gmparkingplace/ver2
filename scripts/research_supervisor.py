"""차트 앱과 분석 서비스를 한 번에 실행하는 관리자.

차트 서버가 뜬 뒤 분석 서비스를 별도 프로세스로 시작하고, 화면에는 실제
서비스 주소를 알려 준다. 앱을 닫으면 함께 종료한다. 서비스가 실패해도
차트는 계속 실행되며 화면은 내장 경로로 대체한다.
"""
from pathlib import Path
import json
import os
import socket
import subprocess
import sys
import time
from urllib.error import URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_PORT = 0


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


class ResearchSupervisor:
    def __init__(self, chart_url=None, python=None, port=DEFAULT_PORT,
                 service_script=None, log_path=None, timeout=8.0):
        self.chart_url = chart_url
        self.python = python or sys.executable
        self.port = port
        self.service_script = Path(service_script or ROOT / 'scripts' / 'research_service.py')
        self.log_path = Path(log_path or ROOT / 'logs' / 'research-service.log')
        self.timeout = timeout
        self.process = None
        self.url = None

    def start(self):
        if self.process is not None:
            return self.url
        self.port = self.port or free_port()
        self.log_path.parent.mkdir(parents=True, exist_ok=True)
        env = os.environ.copy()
        if self.chart_url:
            env['CHART_APP_URL'] = self.chart_url.rstrip('/')
        log = open(self.log_path, 'ab')
        try:
            self.process = subprocess.Popen(
                [str(self.python), str(self.service_script), '--port', str(self.port)],
                cwd=str(ROOT), env=env, stdout=log, stderr=subprocess.STDOUT)
        finally:
            log.close()
        self.url = f'http://127.0.0.1:{self.port}'
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                self.process = None
                self.url = None
                return None
            if self._healthy():
                os.environ['CHART_RESEARCH_URL'] = self.url
                return self.url
            time.sleep(0.15)
        self.stop()
        return None

    def _healthy(self):
        try:
            request = Request(self.url + '/health', headers={'Accept': 'application/json'})
            with urlopen(request, timeout=1.0) as response:
                data = json.loads(response.read().decode('utf-8'))
            return data.get('status') == 'ok'
        except (URLError, OSError, ValueError, TimeoutError):
            return False

    def stop(self):
        process, self.process = self.process, None
        if process is None:
            return
        try:
            process.terminate()
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            process.kill()
        except Exception:
            pass
        finally:
            if self.url and os.environ.get('CHART_RESEARCH_URL') == self.url:
                os.environ.pop('CHART_RESEARCH_URL', None)
            self.url = None

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *exc):
        self.stop()
