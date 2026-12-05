"""VIX·공매도 수집 CLI.

실행:
  .venv/bin/python scripts/research_market.py --ticker AAPL
  .venv/bin/python scripts/research_market.py --ticker AAPL --as-of 2026-11-14T00:00:00Z

원문은 work/ai-research/http-cache 에만 캐시하며 공개 저장소로 내보내지 않는다.
공매도 공개 시점은 결제일+12일로 보수적으로 추정한다.
"""
from pathlib import Path
import argparse
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import cli, contracts, market, store  # noqa: E402


def main(argv=None):
    parser = argparse.ArgumentParser(description='VIX·공매도 자료 수집')
    parser.add_argument('--ticker', required=True)
    args = cli.collection_args(parser, argv, cache=True)
    as_of = contracts.utc(args.as_of, 'as_of') if args.as_of else None
    with store.open_default(ROOT, path=args.store) as database:
        cache = cli.cache_path(ROOT, args.cache)
        report = market.collect(database, market.Client(cache), args.ticker, as_of=as_of)
        if args.json:
            cli.print_json(report)
        else:
            vix = report['vix']
            short = report['short_interest']
            print(f"{report['ticker']} · 기준 {report['as_of']}")
            if vix:
                change = vix['change_20d']
                print(f"VIX {vix['close']} ({vix['date']})"
                      + (f" · 20거래일 {change:+.2f}%" if change is not None else '')
                      + f" · 1년 백분위 {vix['percentile_1y']}%")
            else:
                print('VIX: 확인하지 못함')
            if short:
                print(f"공매도 잔고 {short['shares']:,}주 ({short['settlement']} 결제일)"
                      + (f" · 커버일수 {short['days_to_cover']}" if short.get('days_to_cover') else '')
                      + (f" · 직전 대비 {short['change_pct']:+.2f}%" if short.get('change_pct') is not None else ''))
            else:
                print('공매도: 확인하지 못함')
            if report['skipped']:
                print('제외: ' + ', '.join(report['skipped']))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
