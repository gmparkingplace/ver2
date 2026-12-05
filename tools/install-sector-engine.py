#!/usr/bin/env python3
"""검증한 러스트 섹터 결정 실행기를 이 앱의 로컬 작업 폴더에 설치한다."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
ENGINE_VERSION = '0.1.0'


def install(engine_root):
    crate = engine_root.expanduser().resolve(strict=True)
    manifest = crate / 'Cargo.toml'
    package = tomllib.loads(manifest.read_text(encoding='utf-8')).get('package', {})
    if (package.get('name'), package.get('version')) != ('chart-sector-core', ENGINE_VERSION):
        raise ValueError('지원하는 chart-sector-core 소스와 버전이 아닙니다.')
    dest_dir = ROOT / 'work' / 'sector-engine'
    dest_name = 'chart-sector.exe' if os.name == 'nt' else 'chart-sector'
    destination = dest_dir / dest_name
    if dest_dir.resolve() != dest_dir or destination.resolve() != destination:
        raise ValueError('앱의 로컬 설치 위치가 다른 경로를 가리킵니다.')
    target = crate / 'target'
    subprocess.run(['cargo', 'build', '--release', '--locked', '--offline',
                    '--manifest-path', str(manifest), '--target-dir', str(target)],
                   cwd=crate, check=True, timeout=180)
    program = target / 'release' / dest_name
    examples = crate / 'examples'
    result = subprocess.run([str(program)], cwd=crate,
                            input=(examples / 'sectors.jsonl').read_bytes(),
                            capture_output=True, check=True, timeout=5)
    if result.stdout != (examples / 'expected.jsonl').read_bytes():
        raise ValueError('합성 예제 출력이 기준과 다릅니다. 설치하지 않습니다.')
    binary = program.read_bytes()
    dest_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.sector-engine-', dir=dest_dir) as scratch:
        staged = Path(scratch) / dest_name
        staged.write_bytes(binary)
        staged.chmod(0o755)
        if destination.resolve() != destination or staged.resolve() != staged:
            raise ValueError('앱의 로컬 설치 위치가 변경됐습니다.')
        staged.replace(destination)
    return destination.relative_to(ROOT), hashlib.sha256(binary).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--engine-root', required=True, type=Path,
                   help='검증한 러스트 섹터 크레이트의 디렉터리')
    try:
        path, digest = install(p.parse_args().engine_root)
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        print(f'섹터 계산기 설치 실패: {exc}', file=sys.stderr)
        return 1
    print(f'섹터 계산기 {ENGINE_VERSION} 설치: {path}\nSHA-256: {digest}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
