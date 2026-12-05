"""중장기 모멘텀 AI 분석 CLI.

1) 프롬프트 내보내기 (키 없이 사용 가능):
   .venv/bin/python scripts/research_analyze.py --ticker AAPL --export work/ai-research/out

2) AI가 만든 JSON 검증·저장:
   .venv/bin/python scripts/research_analyze.py --ticker AAPL --import work/ai-research/out/aapl-analysis.json

3) 설정된 로컬/외부 AI로 바로 실행:
   .venv/bin/python scripts/research_analyze.py --ticker AAPL --provider external
"""
from pathlib import Path
import argparse
import json
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import analysis, cli, contracts, providers, store  # noqa: E402

DEFAULT_EXPORT = ROOT / 'work' / 'ai-research' / 'out'


def _print_summary(report):
    result = report['result']
    print(f"실행 {report['run_id']} · 기준 시각 {report['packet']['as_of']}")
    print(f"제목: {result['headline']}")
    print()
    print(result['summary'])
    print()
    for index, path in enumerate(report['paths'], start=1):
        print(f"[경로 {index}] {path['claim']}")
        print(f"  확인 조건: {path['verify_by']} 까지")
        print(f"  무효화: {path['invalidation']}")
        for step in path['path']:
            marker = {'confirmed': '확인', 'assumed': '가정', 'missing': '자료 없음',
                      'contradicted': '반대'}[step['status']]
            print(f"    - [{marker}] {step['step']}")
        print()
    print('한계:')
    for item in result['limitations']:
        print(f"  - {item}")
    if report['warnings']:
        print('수치 경고:')
        for item in report['warnings']:
            print(f"  - {item}")
    print(f"검증: {'통과' if report['verification']['ok'] else '실패'}")


def main(argv=None):
    parser = argparse.ArgumentParser(description='미국 주식 중장기 모멘텀 AI 분석')
    parser.add_argument('--ticker', required=True)
    parser.add_argument('--as-of', help='분석 기준 시각 (기본 현재)')
    parser.add_argument('--store')
    parser.add_argument('--export', nargs='?', const=str(DEFAULT_EXPORT),
                        help='근거·프롬프트를 파일로 내보내고 종료')
    parser.add_argument('--import', dest='import_file', help='검증할 AI 응답 JSON 파일')
    parser.add_argument('--provider', choices=['local', 'external', 'codex'],
                        help='설정 파일에 따라 AI를 직접 호출')
    parser.add_argument('--config', help='AI 설정 파일 경로')
    parser.add_argument('--run-id', help='실행 식별자 (기본 자동)')
    parser.add_argument('--json', action='store_true', help='기계 판독용 JSON 출력')
    args = parser.parse_args(argv)

    as_of = contracts.utc(args.as_of, 'as_of') if args.as_of else None
    database = store.open_default(ROOT, path=args.store)
    try:
        if args.export:
            paths = analysis.export(database, args.ticker, Path(args.export), as_of=as_of)
            print(f"근거: {paths['packet']}")
            print(f"프롬프트: {paths['prompt']}")
            print('이 프롬프트를 AI에 붙여넣고 JSON 응답을 --import 로 검증하세요.')
            return 0
        if args.import_file:
            payload = json.loads(Path(args.import_file).read_text(encoding='utf-8'))
            report = analysis.import_payload(database, args.ticker, payload, as_of=as_of,
                                             run_id=args.run_id, model_external='manual-import')
        elif args.provider:
            config = providers.load_config(args.config)
            provider = providers.for_scope(args.provider, config)
            report = analysis.analyze(database, args.ticker, provider, as_of=as_of,
                                      run_id=args.run_id,
                                      model_local=provider.name if args.provider == 'local' else None,
                                      model_external=provider.name if args.provider != 'local' else None)
        else:
            parser.error('--export, --import, --provider 중 하나가 필요합니다')
            return 2
        if args.json:
            cli.print_json({key: report[key] for key in ('run_id', 'result', 'warnings', 'verification')})
        else:
            _print_summary(report)
        return 0
    except (analysis.synthesis.SynthesisError, providers.ProviderError, store.StoreError) as exc:
        print(f'분석을 저장하지 않았습니다: {exc}', file=sys.stderr)
        return 1
    finally:
        database.close()


if __name__ == '__main__':
    raise SystemExit(main())
