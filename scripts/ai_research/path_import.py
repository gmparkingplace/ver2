"""기업 폴더(예: Companies/Merlin-MRLN)에서 정제 문서만 골라 가져온다.

전체 저장소를 읽지 않는다. `distilled`·`analysis`와 루트 문서만 기본 포함하고
`sources`·`filings`·`scripts`·`node_modules` 같은 원본·코드 폴더는 제외한다.
허용된 루트 밖의 경로와 심볼릭 링크는 거부한다.
"""
from datetime import datetime, timezone
from pathlib import Path
import json
import os

from . import imports

MAX_FILES = 300
MAX_TOTAL = 64 * 1024 * 1024
INCLUDE_DIRS = ('distilled', 'analysis')
ROOT_FILES = ('README.md', 'HANDOFF.md', 'research-os.json')
SKIP_DIRS = {'.git', 'node_modules', '.venv', '__pycache__', 'scripts', 'sources',
             'filings', 'semantic', 'inbox', 'work'}
ROOTS_CONFIG = Path('work') / 'ai-research' / 'import-roots.json'


class PathImportError(ValueError):
    """기업 폴더 가져오기 실패."""


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def load_roots(root=None):
    root = Path(root) if root else Path(__file__).resolve().parents[2]
    values = []
    env = os.environ.get('CHART_COMPANIES_ROOT', '')
    values += [part for part in env.split(os.pathsep) if part.strip()]
    config = root / ROOTS_CONFIG
    if config.is_file():
        try:
            data = json.loads(config.read_text(encoding='utf-8'))
            values += [str(item) for item in data.get('roots', []) if str(item).strip()]
        except (OSError, ValueError):
            pass
    roots = []
    for value in values:
        path = Path(value).expanduser()
        try:
            resolved = path.resolve(strict=True)
        except OSError:
            continue
        if resolved.is_dir() and resolved not in roots:
            roots.append(resolved)
    return roots


def _within(path, roots):
    try:
        resolved = path.resolve(strict=True)
    except OSError as exc:
        raise PathImportError('path-not-found') from exc
    for root in roots:
        if resolved == root or root in resolved.parents:
            return resolved
    raise PathImportError('path-outside-roots')


def match_company(ticker, roots=None):
    """`*-TICKER` 또는 `TICKER` 이름의 기업 폴더를 찾는다."""
    ticker = ticker.upper()
    roots = roots if roots is not None else load_roots()
    found = []
    for root in roots:
        try:
            entries = sorted(root.iterdir())
        except OSError:
            continue
        for entry in entries:
            if not entry.is_dir() or entry.is_symlink():
                continue
            name = entry.name.upper()
            if name == ticker or name.endswith('-' + ticker):
                found.append(entry)
    return found


def _allowed(relative, include_raw=False):
    parts = relative.parts
    if not parts:
        return False
    if include_raw:
        return True
    if len(parts) == 1:
        return relative.name in ROOT_FILES
    return parts[0] in INCLUDE_DIRS


def collect_files(company_dir, include_raw=False, max_files=MAX_FILES, max_total=MAX_TOTAL):
    company_dir = Path(company_dir)
    chosen, skipped, total = [], {'excluded': 0, 'too-large': 0, 'unsupported': 0}, 0
    for path in sorted(company_dir.rglob('*')):
        if len(chosen) >= max_files or total >= max_total:
            skipped['excluded'] += 1
            continue
        if path.is_symlink():
            skipped['excluded'] += 1
            continue
        if path.is_dir():
            if path.name in SKIP_DIRS:
                continue
            continue
        try:
            relative = path.relative_to(company_dir)
        except ValueError:
            continue
        if any(part in SKIP_DIRS for part in relative.parts):
            continue
        if not _allowed(relative, include_raw):
            skipped['excluded'] += 1
            continue
        if not path.name.lower().endswith(imports.TEXT_SUFFIXES):
            skipped['unsupported'] += 1
            continue
        try:
            size = path.stat().st_size
        except OSError:
            continue
        if size > imports.MAX_FILE_BYTES:
            skipped['too-large'] += 1
            continue
        if total + size > max_total:
            skipped['too-large'] += 1
            continue
        total += size
        chosen.append({'path': str(relative), 'name': path.name, 'size': size})
    return chosen, skipped


def scan(ticker, roots=None, include_raw=False):
    matches = match_company(ticker, roots)
    payload = {'ticker': ticker.upper(), 'roots': [str(item) for item in (roots or load_roots())],
               'matches': []}
    for folder in matches:
        files, skipped = collect_files(folder, include_raw=include_raw)
        payload['matches'].append({'path': str(folder), 'files': len(files),
                                   'bytes': sum(item['size'] for item in files),
                                   'skipped': skipped})
    return payload


def import_company(store, ticker, roots=None, include_raw=False, now=None):
    ticker = ticker.upper()
    matches = match_company(ticker, roots)
    if not matches:
        raise PathImportError('company-folder-not-found')
    if len(matches) > 1:
        raise PathImportError('multiple-folder-matches:' + ','.join(str(item.name) for item in matches))
    folder = matches[0]
    roots = roots if roots is not None else load_roots()
    folder = _within(folder, roots)
    files, skipped = collect_files(folder, include_raw=include_raw)
    if not files:
        raise PathImportError('no-documents-found')
    entries = []
    for item in files:
        path = folder / item['path']
        try:
            text = path.read_text(encoding='utf-8', errors='replace')
        except OSError:
            continue
        entries.append({'name': item['name'], 'path': f'{folder.name}/{item["path"]}',
                        'text': text,
                        'modified': path.stat().st_mtime * 1000 if path.exists() else None})
    report = imports.import_files(store, ticker, entries, now=now,
                                  publisher='사용자 자료(기업 폴더)',
                                  max_files=MAX_FILES, max_total=MAX_TOTAL)
    report['folder'] = str(folder)
    report['scanned'] = len(files)
    report['skippedScan'] = skipped
    return report
