"""데스크톱 실행기의 독립 기동과 창 선택·대기·종료 순서를 실제 창 없이 확인한다."""
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
from types import SimpleNamespace

import pytest

ROOT = Path(__file__).resolve().parents[1]


def launcher_path(name):
    path = ROOT / name
    if name == 'desktop.py' and not path.exists():
        pytest.skip('Qt만 포함한 공개 배포본')
    return path


@pytest.mark.parametrize('name', ['desktop.py', 'desktop_qt.py'])
def test_standalone_launcher_help(name, tmp_path):
    runner = tmp_path / name
    shutil.copyfile(launcher_path(name), runner)
    result = subprocess.run([sys.executable, '-I', str(runner), '--help'], cwd=tmp_path,
                            env={**os.environ, 'HOME': str(tmp_path)}, text=True,
                            capture_output=True, timeout=10, check=True)
    assert all(flag in result.stdout for flag in ('--offline', '--live', '--no-window', '--port'))
    assert ('--browser' in result.stdout) == (name == 'desktop.py')


@pytest.mark.parametrize('flags,opened,expected', [
    (['--no-window'], (), ['대기']),
    (['--no-window', '--browser'], (), ['대기']),
    (['--browser'], ('기본',), ['기본', '대기']),
    (['--browser'], (), ['기본', '브라우저를 열지 못했습니다.']),
    ([], ('전용',), ['전용']),
    ([], ('크롬',), ['전용', '크롬']),
    ([], ('기본',), ['전용', '크롬', '기본', '대기']),
    ([], (), ['전용', '크롬', '기본', '앱 창과 브라우저를 모두 열지 못했습니다.']),
])
def test_window_choice_and_cleanup(flags, opened, expected, tmp_path, monkeypatch, capsys):
    spec = importlib.util.spec_from_file_location('runner_under_test', launcher_path('desktop.py'))
    runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(runner)
    calls = []
    url = 'http://127.0.0.1:9876/chart-first.html'

    def launch(name):
        def show(target, *args):
            assert target == url
            calls.append(name)
            return name in opened
        return show

    def pause(delay):
        assert delay == 0.5
        calls.append('대기')
        raise KeyboardInterrupt

    def notify(message):
        text, target = message.split('\n')
        assert target == url
        calls.append(text)

    # 전체 진입점을 쓰되 포트를 열거나 신호를 등록하거나 프로세스를 띄우지 않는다.
    server = SimpleNamespace(server_port=9876, serve_forever=lambda: None,
                             shutdown=lambda: calls.append('중단'), server_close=lambda: calls.append('닫기'))
    monkeypatch.setitem(sys.modules, 'run', SimpleNamespace(create_server=lambda port, live: server))
    monkeypatch.setattr(runner, 'threading', SimpleNamespace(Event=lambda: SimpleNamespace(is_set=lambda: False),
                        Thread=lambda **kwargs: SimpleNamespace(start=lambda: calls.append('시작'))))
    monkeypatch.setattr(runner, 'time', SimpleNamespace(sleep=pause))
    monkeypatch.setattr(runner, 'install_signals', lambda stop: None)
    monkeypatch.setattr(runner, 'ROOT', tmp_path)
    monkeypatch.setattr(sys, 'path', list(sys.path))
    monkeypatch.setattr(sys, 'argv', ['desktop.py', '--offline', *flags])
    monkeypatch.setattr(runner, 'missing_runtime', lambda: [])
    monkeypatch.setattr(runner, 'log', lambda message: None)
    monkeypatch.setattr(runner, 'launch_pywebview', launch('전용'))
    monkeypatch.setattr(runner, 'launch_chromium', launch('크롬'))
    monkeypatch.setattr(runner, 'launch_browser', launch('기본'))
    monkeypatch.setattr(runner, 'notify_error', notify)
    assert runner.main() == 0
    assert calls == ['시작', *expected, '중단', '닫기']
    assert capsys.readouterr().out == url + '\n'
