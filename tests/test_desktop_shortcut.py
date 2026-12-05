"""바탕화면 바로가기 생성 검사. 실제 바탕화면은 건드리지 않는다."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'tools'))
import importlib.util

spec = importlib.util.spec_from_file_location(
    'shortcut', Path(__file__).resolve().parents[1] / 'tools' / 'install-desktop-shortcut.py')
shortcut = importlib.util.module_from_spec(spec)
spec.loader.exec_module(shortcut)


def test_render_contains_exec_path_and_icon(tmp_path):
    project = tmp_path / 'my project'
    project.mkdir()
    (project / 'desktop-qt.sh').write_text('#!/bin/bash\n')
    text = shortcut.render(project, icon=project / 'desktop-icon.svg')
    assert '[Desktop Entry]' in text
    assert f'Exec="{project}/desktop-qt.sh"' in text
    assert f'Path={project}' in text
    assert f'Icon={project}/desktop-icon.svg' in text
    assert 'Terminal=false' in text
    assert 'Name=초보자 차트 보조기' in text


def test_render_prefers_built_rust_launcher(tmp_path):
    project = tmp_path / 'my project'
    project.mkdir()
    for rel in ('desktop-qt.sh', 'chart-assistant.sh', 'rust/target/release/chart-assistant',
                'rust/desktop/target/release/chart-assistant-desktop'):
        path = project / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch(mode=0o755)
    assert f'Exec="{project}/chart-assistant.sh"' in shortcut.render(project)


def test_install_writes_executable_files(tmp_path):
    project = tmp_path / 'app'
    project.mkdir()
    (project / 'desktop-qt.sh').write_text('#!/bin/bash\n')
    (project / 'desktop-icon.svg').write_text('<svg/>')
    target = tmp_path / '바탕화면'
    written = shortcut.install(target, project=project, apps_dir=False)
    assert written and written[0].is_file()
    assert written[0].stat().st_mode & 0o111
    assert str(project) in written[0].read_text()


def test_install_requires_launcher(tmp_path):
    project = tmp_path / 'empty'
    project.mkdir()
    try:
        shortcut.install(tmp_path / 'desk', project=project, apps_dir=False)
    except SystemExit as exc:
        assert '실행 스크립트' in str(exc)
    else:
        raise AssertionError('실행 스크립트가 없으면 실패해야 한다')


def test_install_is_idempotent(tmp_path):
    project = tmp_path / 'app'
    project.mkdir()
    (project / 'desktop-qt.sh').write_text('#!/bin/bash\n')
    target = tmp_path / 'desk'
    first = shortcut.install(target, project=project, apps_dir=False)[0]
    second = shortcut.install(target, project=project, apps_dir=False)[0]
    assert first == second and second.is_file()
