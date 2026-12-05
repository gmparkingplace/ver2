"""시장·업종 대비 상대 성과 수집 CLI.

실행:
  .venv/bin/python scripts/research_relative.py --ticker AAPL
  .venv/bin/python scripts/research_relative.py --ticker AAPL --sector-etf XLK

기존 시세 공급처(Yahoo)를 그대로 사용하며 새 공급처를 추가하지 않는다.
"""
from pathlib import Path
import argparse
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import cli, contracts, relative, store  # noqa: E402


def main(argv=None):
    parser = argparse.ArgumentParser(description='시장·업종 대비 상대 성과 수집')
    parser.add_argument('--ticker', required=True)
    parser.add_argument('--sector-etf', help='업종 ETF 직접 지정 (예: XLK)')
    args = cli.collection_args(parser, argv)
    as_of = contracts.utc(args.as_of, 'as_of') if args.as_of else None
    with store.open_default(ROOT, path=args.store) as database:
        report = relative.ingest(database, relative.YahooClient(), args.ticker,
                                 sector_etf=args.sector_etf, as_of=as_of)
        if args.json:
            cli.print_json(report)
        else:
            print(f"{report['ticker']} · 기준 {report['as_of']}")
            print(f"시장 기준 {report['benchmark']} · 업종 {report['sector'] or '미확인'}"
                  + (f" ({report['sector_etf']})" if report['sector_etf'] else ''))
            for note in report['skipped']:
                print(f"제외: {note}")
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
