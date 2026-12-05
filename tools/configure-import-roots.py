#!/usr/bin/env python3
"""기업 폴더 가져오기에 사용할 허용 경로를 설정한다.

예:
  .venv/bin/python tools/configure-import-roots.py "/path/to/Stock-Newbby"

경로는 work/ai-research/import-roots.json 에만 저장되며 공개 저장소로 나가지 않는다.
"""
from pathlib import Path
import argparse
import json

ROOT = Path(__file__).resolve().parents[1]
CONFIG = ROOT / 'work' / 'ai-research' / 'import-roots.json'


def main(argv=None):
    parser = argparse.ArgumentParser(description='기업 폴더 허용 경로 설정')
    parser.add_argument('paths', nargs='+', help='기업 폴더들이 들어 있는 상위 폴더')
    parser.add_argument('--clear', action='store_true', help='설정을 비운다')
    args = parser.parse_args(argv)
    roots = []
    if not args.clear:
        for value in args.paths:
            path = Path(value).expanduser().resolve()
            if not path.is_dir():
                raise SystemExit(f'폴더가 아닙니다: {path}')
            if path not in roots:
                roots.append(path)
    CONFIG.parent.mkdir(parents=True, exist_ok=True)
    CONFIG.write_text(json.dumps({'roots': [str(item) for item in roots]},
                                 ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print(CONFIG)
    for root in roots:
        print(f'  허용: {root}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
