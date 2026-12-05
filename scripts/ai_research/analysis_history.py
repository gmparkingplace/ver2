"""분석 이력과 이전 분석 대비 변화.

새 공시가 실제로 늘었는지, 계산 지표가 달라졌는지, 검증 시점이 지난 경로가
있는지 보여준다. 판단을 자동으로 바꾸지 않는다.
"""
from datetime import date

from . import contracts as C
from . import evidence


def _business_facts(snap):
    return [item for item in snap['facts'] if item.get('scope') != 'market-price']


def _delta(previous, current):
    if previous is None or current is None:
        return None
    return round(current - previous, 4)


def compare(store, ticker, previous_as_of, current_as_of):
    """두 기준 시각의 사건·지표 차이를 계산한다."""
    previous_as_of = C.utc(previous_as_of, 'previous_as_of')
    current_as_of = C.utc(current_as_of, 'current_as_of')
    if current_as_of < previous_as_of:
        raise ValueError('current-before-previous')
    old = store.snapshot(ticker, previous_as_of)
    new = store.snapshot(ticker, current_as_of)
    old_events = {item['event_id']: item for item in old['events']}
    new_events = [item for item in new['events'] if item['event_id'] not in old_events]

    old_build = evidence.build(_business_facts(old), old['events'], previous_as_of)
    new_build = evidence.build(_business_facts(new), new['events'], current_as_of)
    old_metrics = {item['id']: item for item in old_build['derived']}
    new_metrics = {item['id']: item for item in new_build['derived']}
    changes = []
    for metric_id in sorted(set(old_metrics) & set(new_metrics)):
        before, after = old_metrics[metric_id], new_metrics[metric_id]
        if before.get('unit') != after.get('unit'):
            continue
        if before['value'] == after['value']:
            continue
        changes.append({'id': metric_id, 'label': after['label'], 'unit': after['unit'],
                        'previous': before['value'], 'current': after['value'],
                        'delta': _delta(before['value'], after['value'])})
    return {'from': previous_as_of, 'to': current_as_of,
            'new_events': new_events, 'metric_changes': changes}


def due_paths(paths, today=None):
    """검증 기한이 지난 경로를 표시한다. 판단을 자동으로 바꾸지 않는다."""
    today = today or date.today().isoformat()
    due = []
    for path in paths or []:
        if path.get('verify_by') and path['verify_by'] <= today:
            due.append({'id': path.get('id'), 'claim': path.get('claim'),
                        'verify_by': path['verify_by']})
    return due


def history(store, ticker, latest_run, latest_result, paths, today=None):
    """화면용 이력 요약: 최근 실행 목록과 직전 실행 대비 변화."""
    ticker = C.ticker(ticker.upper())
    runs = store.list_runs(ticker, limit=6)
    previous = None
    for run in runs:
        if latest_run and run['run_id'] == latest_run['run_id']:
            continue
        if latest_run and run['as_of'] < latest_run['as_of']:
            previous = run
            break
    payload = {'run_count': len(runs),
               'runs': [{'run_id': item['run_id'], 'as_of': item['as_of'],
                         'status': item['status']} for item in runs],
               'due_paths': due_paths(paths, today=today),
               'compare': None}
    if previous and latest_run:
        payload['compare'] = compare(store, ticker, previous['as_of'], latest_run['as_of'])
        payload['compare']['previous_run_id'] = previous['run_id']
        payload['compare']['current_run_id'] = latest_run['run_id']
        payload['compare']['new_event_count'] = len(payload['compare']['new_events'])
        payload['compare']['new_events'] = [
            {'event_id': item['event_id'], 'headline': item['headline'],
             'kind': item['kind'], 'published_at': item['published_at']}
            for item in payload['compare']['new_events'][:8]]
    return payload
