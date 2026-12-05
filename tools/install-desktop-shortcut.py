#!/usr/bin/env python3
"""바탕화면 바로가기(.desktop)를 설치한다.

Rust 릴리스 파일이 준비된 통합본은 Rust 앱을, 기존 배포본은 Qt 앱을 연다.
프로젝트를 옮기거나 Rust 앱을 빌드한 뒤 다시 실행하면 바로가기가 갱신된다.
"""
from pathlib import Path
import argparse
import os
import subprocess

ROOT = Path(__file__).resolve().parents[1]
NAME = '초보자 차트 보조기'


def _quote(value):
    text = str(value).replace('\\', '\\\\').replace('"', '\\"')
    return f'"{text}"'


def desktop_dirs():
    candidates = []
    try:
        found = subprocess.run(['xdg-user-dir', 'DESKTOP'], capture_output=True, text=True,
                               timeout=3).stdout.strip()
        if found:
            candidates.append(Path(found))
    except (OSError, subprocess.SubprocessError):
        pass
    candidates += [Path.home() / '바탕화면', Path.home() / 'Desktop']
    result = []
    for path in candidates:
        if path not in result and path.is_dir():
            result.append(path)
    return result


def launcher(project):
    rust = ('chart-assistant.sh', 'rust/target/release/chart-assistant',
            'rust/desktop/target/release/chart-assistant-desktop')
    if all((project / rel).is_file() and os.access(project / rel, os.X_OK) for rel in rust):
        return project / rust[0]
    return project / 'desktop-qt.sh'


def render(project=ROOT, icon=None, name=NAME):
    project = Path(project).resolve()
    icon = Path(icon) if icon else project / 'desktop-icon.svg'
    exec_path = launcher(project)
    lines = [
        '[Desktop Entry]',
        'Type=Application',
        'Version=1.0',
        f'Name={name}',
        'Comment=원본 차트와 종목 스크리너를 엽니다' if exec_path.name == 'chart-assistant.sh'
        else 'Comment=차트와 중장기 AI 분석을 함께 실행합니다',
        f'Exec={_quote(exec_path)}',
        f'Path={project}',
        f'Icon={icon}',
        'Terminal=false',
        'Categories=Office;Finance;',
        'StartupNotify=true',
        'StartupWMClass=초보자 차트 보조기',
        '',
    ]
    return '\n'.join(lines)


def install(target_dir=None, project=ROOT, apps_dir=True):
    project = Path(project).resolve()
    script = launcher(project)
    if not script.is_file():
        raise SystemExit(f'실행 스크립트가 없습니다: {script}')
    # 실제 바탕화면 한 곳에만 만든다. 보조 후보(~/Desktop)는 경로 탐색용이다.
    targets = [Path(target_dir)] if target_dir else desktop_dirs()[:1]
    if not targets:
        raise SystemExit('바탕화면 경로를 찾지 못했습니다. --target-dir 로 지정하세요.')
    written = []
    for folder in targets:
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / f'{NAME}.desktop'
        path.write_text(render(project), encoding='utf-8')
        path.chmod(0o755)
        try:
            subprocess.run(['gio', 'set', str(path), 'metadata::trusted', 'true'],
                           capture_output=True, timeout=3)
        except (OSError, subprocess.SubprocessError):
            pass
        written.append(path)
    if apps_dir:
        menu = Path.home() / '.local' / 'share' / 'applications'
        menu.mkdir(parents=True, exist_ok=True)
        target = menu / 'chart-assistant.desktop'
        target.write_text(render(project), encoding='utf-8')
        target.chmod(0o644)
        written.append(target)
    return written


def main(argv=None):
    parser = argparse.ArgumentParser(description='차트 앱 바탕화면 바로가기 설치')
    parser.add_argument('--target-dir', help='바로가기를 만들 폴더 (기본: 바탕화면)')
    parser.add_argument('--no-menu', action='store_true', help='앱 목록에는 추가하지 않음')
    args = parser.parse_args(argv)
    for path in install(args.target_dir, apps_dir=not args.no_menu):
        print(path)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
