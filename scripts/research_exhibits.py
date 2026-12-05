"""8-K 발표 자료에서 문단 근거를 수집하는 CLI.

실행:
  .venv/bin/python scripts/research_exhibits.py --ticker AAPL --limit 3

원문 문단을 그대로 저장하며 요약·수치 추정은 하지 않는다.
"""
from pathlib import Path
import argparse
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import cli, contracts, edgar, exhibits, store  # noqa: E402


def main(argv=None):
    parser = argparse.ArgumentParser(description='8-K 발표 자료 문단 수집')
    parser.add_argument('--ticker', required=True)
    parser.add_argument('--limit', type=int, default=3)
    args = cli.collection_args(parser, argv, cache=True)
    as_of = contracts.utc(args.as_of, 'as_of') if args.as_of else None
    with store.open_default(ROOT, path=args.store) as database:
        cache = cli.cache_path(ROOT, args.cache)
        report = exhibits.collect(database, edgar.EdgarClient(cache), args.ticker,
                                  limit=args.limit, as_of=as_of)
        if args.json:
            cli.print_json(report)
        else:
            print(f"{report['ticker']} · 발표 자료 {report['documents']}건 · 문단 {report['excerpts']}개")
            if report['skipped']:
                print('제외: ' + ', '.join(report['skipped']))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
