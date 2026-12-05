"""화면용 중장기 분석 요약. 읽기 전용이며 저장소를 새로 만들지 않는다."""
from datetime import datetime, timezone

from . import analysis_history, chart_bridge, contracts as C, evidence

MAX_PATHS = 4


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def _format_metric(item):
    return {'id': item['id'], 'label': item['label'], 'value': item['value'],
            'unit': item['unit'], 'method': item['method'], 'period': item.get('period')}


def _path_view(hypothesis):
    return {
        'id': hypothesis['hypothesis_id'],
        'claim': hypothesis['claim'],
        'status': hypothesis['status'],
        'steps': [{'step': step['step'], 'status': step['status'], 'note': step['note']}
                  for step in hypothesis['path']],
        'assumptions': list(hypothesis['assumptions']),
        'verify_by': hypothesis['verify_by'],
        'invalidation': hypothesis['invalidation'],
        'evidence_count': len(hypothesis['evidence_for']) + len(hypothesis['evidence_against']),
    }


def summary(store, ticker, as_of=None, chart=None):
    """수집 근거와 최신 완료 분석을 함께 돌려준다. 없으면 이유를 설명한다."""
    ticker = C.ticker(ticker.upper())
    when = C.utc(as_of or _now(), 'as_of')
    chart = chart if chart is not None else chart_bridge.unavailable('not-requested')
    packet = evidence.packet(store, ticker, when, chart=chart)
    if not packet['facts'] and not packet['events']:
        return {'available': False, 'ticker': ticker, 'as_of': when,
                'reason': 'no-evidence', 'metrics': [], 'analysis': None, 'chart': chart}
    run = store.latest_run(ticker)
    analysis = None
    if run:
        result = store.result(run['run_id'])
        if result:
            known = {item['hypothesis_id']: item for item in store.latest_hypotheses(ticker)}
            paths = [_path_view(known[path]) for path in result['paths'] if path in known][:MAX_PATHS]
            analysis = {
                'run_id': run['run_id'], 'as_of': run['as_of'],
                'created_at': result['created_at'],
                'headline': result['headline'], 'summary': result['summary'],
                'paths': paths,
                'scenarios': result.get('scenarios') or {
                    'status': 'legacy', 'cases': [],
                    'reason': '이전 분석에는 금액 시나리오가 없습니다. 저장된 본문은 그대로 표시합니다.'},
                'limitations': list(result['limitations']),
                'warnings': (result.get('verification') or {}).get('warnings') or [],
                'verification': store.verify_run(run['run_id']),
                'history': analysis_history.history(store, ticker, run, result, paths),
            }
    sources = {}
    for item in packet['facts']:
        doc_id = item['source_doc_id']
        if doc_id not in sources:
            document = store.document(doc_id) or {}
            sources[doc_id] = {'doc_id': doc_id,
                               'published_at': document.get('published_at', ''),
                               'form': document.get('form') or document.get('title') or ''}
    docs = sorted(sources.values(), key=lambda item: item['published_at'], reverse=True)[:3]
    return {
        'available': True,
        'ticker': ticker,
        'as_of': packet['as_of'],
        'coverage': {'documents': len({item['source_doc_id'] for item in packet['facts']}),
                     'facts': len(packet['facts']), 'events': len(packet['events']),
                     'excerpts': len(rows := store.excerpts(ticker)),
                     'userExcerpts': sum(1 for item in rows
                                         if item.get('publisher') == '사용자 자료')},
        'metrics': [_format_metric(item) for item in packet['derived']],
        'market': packet.get('market') or {'vix': None, 'short_interest': None, 'limitations': []},
        'chart': chart,
        'priceZone': packet.get('priceZone'),
        'limitations': packet['coverage']['limitations']
                       + [f'{metric} 자료가 없습니다.' for metric in packet['coverage']['missing']]
                       + chart_bridge.limitation(chart),
        'filings': docs,
        'analysis': analysis,
    }


def _form(store, doc_id):
    document = store.document(doc_id)
    return (document or {}).get('form') or (document or {}).get('title')
