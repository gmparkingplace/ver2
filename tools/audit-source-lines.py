"""직접 작성한 앱 파일만 집계한다. 검산·생성 도구, 동결 자료, 외부 의존성은 제외한다."""
import hashlib
import json
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[1]
LAUNCH = {'chart-assistant.sh', 'desktop-qt.bat', 'desktop-qt.sh', 'desktop.py', 'desktop.sh',
          'desktop_qt.py', 'index.html', 'run.py', 'setup.py', 'start.bat', 'start.sh'}
PROTOTYPE = {'app.js', 'cases.js', 'index.html', 'paths.js', 'real-run.html', 'styles.css'}


def scope(p):
    if p.as_posix() in LAUNCH:
        return '실행·설치'
    first = p.parts[0]
    if first == 'lab' and p.suffix == '.py':
        return '계산 라이브러리'
    if first == 'scripts' and p.suffix == '.py' and not p.name.startswith(('test_', 'verify_')):
        return '서버·전략·연구 명령'
    if first == 'skills' and p.suffix == '.py':
        return '명령 도구'
    if first == 'tools' and p.suffix in {'.py', '.js', '.sh'} and not p.name.startswith(('audit-', 'bench-', 'check-', 'verify-')):
        return '설치·구성·내보내기 도구'
    if p.parent == Path('results/dashboard') and p.suffix in {'.js', '.css', '.html'} and p.name != 'data.js':
        return '차트·스크리너·이전 호환 화면'
    if (p.parent == Path('prototype') and p.name in PROTOTYPE
            or p.parent == Path('prototype/exporter') and p.suffix == '.js'):
        return '초기 화면·내보내기 구현'


def inventory(root):
    names = subprocess.check_output(['git', 'ls-files', '--cached', '--others', '--exclude-standard', '-z'], cwd=root)
    result = {}
    for name in sorted(filter(None, names.split(b'\0'))):
        relative = Path(name.decode('utf-8'))
        group = scope(relative)
        if group and (root / relative).is_file():
            data = (root / relative).read_bytes()
            result[relative.as_posix()] = dict(scope=group, lines=len(data.splitlines()), sha256=hashlib.sha256(data).hexdigest())
    return result


def summary(records):
    groups = {}
    for row in records.values():
        counts = groups.setdefault(row['scope'], {'files': 0, 'lines': 0})
        counts['files'] += 1
        counts['lines'] += row['lines']
    encoded = json.dumps(records, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()
    return dict(files=len(records), lines=sum(row['lines'] for row in records.values()),
                sha256=hashlib.sha256(encoded).hexdigest(), groups=groups)


if __name__ == '__main__':
    print(json.dumps(summary(inventory(ROOT)), ensure_ascii=False, indent=2))
