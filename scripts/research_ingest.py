"""미국 기업 공시·XBRL·사건 수집 CLI.

실행:
  .venv/bin/python scripts/research_ingest.py --ticker AAPL --limit 12
  .venv/bin/python scripts/research_ingest.py --ticker AAPL --limit 6 --metadata-only

원문은 work/ai-research/http-cache 에만 캐시하며 공개 저장소로 내보내지 않는다.
"""
from pathlib import Path
import argparse
import sys
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import cli, contracts, edgar, ingest, store  # noqa: E402


def main(argv=None):
    parser = argparse.ArgumentParser(description='미국 기업 공시·재무·사건 수집')
    parser.add_argument('--ticker', required=True, help='미국 종목 코드 (예: AAPL)')
    parser.add_argument('--limit', type=int, default=12, help='최근 공시 수 (기본 12)')
    parser.add_argument('--forms', default=','.join(sorted(edgar.DOCUMENT_FORMS)),
                        help='수집할 공시 유형 (쉼표 구분)')
    parser.add_argument('--metadata-only', action='store_true', help='원문 대신 공시 색인만 사용')
    parser.add_argument('--as-of', help='이 시각(UTC) 이전 공개 자료만 수집')
    parser.add_argument('--store', help='근거 저장소 경로')
    parser.add_argument('--cache', help='SEC 응답 캐시 경로')
    parser.add_argument('--json', action='store_true', help='기계 판독용 JSON 출력')
    args = parser.parse_args(argv)

    as_of = args.as_of
    if as_of is None:
        as_of = datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')
    else:
        as_of = contracts.utc(as_of, 'as_of')

    forms = frozenset(item.strip() for item in args.forms.split(',') if item.strip())
    with store.open_default(ROOT, path=args.store) as database:
        cache = cli.cache_path(ROOT, args.cache)
        client = edgar.EdgarClient(cache)
        report = ingest.collect(database, client, args.ticker, limit=args.limit,
                                forms=forms, as_of=as_of, download=not args.metadata_only)
        if args.json:
            cli.print_json(report)
        else:
            print(f"{report['ticker']} ({report['name']}) · CIK {report['cik']}")
            print(f"기준 시각 {as_of}")
            print(f"문서 {report['documents']} · 사건 {report['events']} · 수치 {report['facts']}")
            print('확보 지표: ' + (', '.join(report['coverage']['present']) or '없음'))
            if report['coverage']['missing']:
                print('누락 지표: ' + ', '.join(report['coverage']['missing']))
            if report['skipped']:
                print('제외: ' + ', '.join(f'{k}={v}' for k, v in report['skipped'].items()))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
