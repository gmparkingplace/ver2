"""공급처 목록·접근 점검 CLI.

실행:
  .venv/bin/python scripts/research_sources.py --list
  .venv/bin/python scripts/research_sources.py --check
  .venv/bin/python scripts/research_sources.py --check --no-store

점검은 응답 여부만 기록하며 원문 내용·인증정보를 저장하지 않는다.
"""
from pathlib import Path
from contextlib import nullcontext
import argparse
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import cli, sources, store  # noqa: E402


def render(items, checks):
    latest = {item['source_id']: item for item in checks}
    rows = [('공급처', '분류', '필수', '접근', '마지막 점검')]
    for source in items:
        check = latest.get(source['id'])
        state = f"{check['status']} · {check['detail']}" if check else '-'
        rows.append((source['id'], source['category'], '필수' if source['required'] else '보조',
                     source['access'], state))
    widths = [max(len(str(row[i])) for row in rows) for i in range(len(rows[0]))]
    for index, row in enumerate(rows):
        print('  '.join(str(cell).ljust(widths[i]) for i, cell in enumerate(row)))
        if index == 0:
            print('  '.join('-' * width for width in widths))


def main(argv=None):
    parser = argparse.ArgumentParser(description='중장기 모멘텀 분석 공급처 점검')
    parser.add_argument('--list', action='store_true', help='등록된 공급처와 마지막 점검 표시')
    parser.add_argument('--check', action='store_true', help='네트워크 접근 여부를 점검')
    parser.add_argument('--no-store', action='store_true', help='점검 결과를 저장하지 않음')
    parser.add_argument('--store', help='근거 저장소 경로 (기본 work/ai-research/evidence.sqlite)')
    parser.add_argument('--json', action='store_true', help='기계 판독용 JSON 출력')
    args = parser.parse_args(argv)

    if not (args.list or args.check):
        parser.print_help()
        return 2

    with (nullcontext() if args.no_store else store.open_default(ROOT, path=args.store)) as db:
        if args.check:
            results = sources.check_all(store=db)
            summary = sources.coverage(results)
            if args.json:
                cli.print_json({'checks': results, 'coverage': summary})
            else:
                for item in results:
                    print(f"{item['status']:<11} {item['source_id']:<22} "
                          f"{item['http_status'] or '-':<5} {item['elapsed_ms']:>5}ms  {item['detail']}")
                if summary['unverified_required']:
                    print('필수 자료 미확인: ' + ', '.join(summary['unverified_required']))
                else:
                    print('필수 자료 접근 확인 완료')
                if summary['manual_required']:
                    print('수동·기존 앱 경유 필수 자료: ' + ', '.join(summary['manual_required']))
            return 0 if summary['ok'] else 1
        checks = db.latest_checks() if db else []
        render(sources.SOURCES, checks)
        if db:
            print(f"\n점검 기록: {db.path}")
        return 0


if __name__ == '__main__':
    raise SystemExit(main())
