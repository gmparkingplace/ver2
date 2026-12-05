"""분석 서비스 계약 v1.

차트 화면과 분석 서비스 사이의 필수 필드를 검증한다. 새 필드는 무시할 수
있지만, 버전·식별자·필수 구조가 없으면 오류로 취급한다.
"""
CONTRACT = 'momentum-v1'
ERROR_CODES = {'no-store', 'no-evidence', 'bad-request', 'bad-ticker', 'internal'}


class ContractViolation(ValueError):
    """서비스 응답이 계약을 충족하지 못한다."""


def envelope(payload, ticker=None):
    data = dict(payload)
    data['contract'] = CONTRACT
    if ticker is not None:
        data['ticker'] = ticker
    data.setdefault('servedAt', payload.get('as_of'))
    return data


def error(code, message, ticker=None):
    if code not in ERROR_CODES:
        code = 'internal'
    return envelope({'error': code, 'message': message}, ticker)


VERDICTS = {'buy', 'hold', 'sell', 'wait', 'blocked'}
TIMEFRAMES = {'D', 'W', 'M', 'M5', 'M15', 'M30', 'H1', 'H2', 'H4'}


def validate_signal(payload):
    """차트 신호 스냅샷 계약. 생산자는 차트 앱이며 분석은 읽기만 한다."""
    problems = []
    if not isinstance(payload, dict):
        return ['signal-not-object']
    if payload.get('contract') != CONTRACT:
        problems.append('contract-mismatch')
    if not payload.get('ticker'):
        problems.append('ticker-missing')
    if payload.get('timeframe') not in TIMEFRAMES:
        problems.append('timeframe-invalid')
    try:
        text = payload.get('as_of') or ''
        if not text.endswith('Z') or 'T' not in text:
            problems.append('as-of-invalid')
    except AttributeError:
        problems.append('as-of-invalid')
    levels = payload.get('levels')
    if levels is not None:
        if not isinstance(levels, dict):
            problems.append('levels-not-object')
        else:
            for key in ('low10', 'high20', 'sma20', 'sma60'):
                value = levels.get(key)
                if value is not None and not isinstance(value, (int, float)):
                    problems.append(f'level-invalid:{key}')
    price = payload.get('price')
    if not isinstance(price, dict) or not isinstance(price.get('value'), (int, float)):
        problems.append('price-missing')
    verdict = payload.get('verdict')
    if not isinstance(verdict, dict):
        problems.append('verdict-missing')
    else:
        if verdict.get('code') not in VERDICTS:
            problems.append('verdict-code-invalid')
        if not verdict.get('ruleVersion'):
            problems.append('rule-version-missing')
    return problems


def validate(payload):
    """응답의 필수 구조를 확인하고 문제 목록을 돌려준다."""
    problems = []
    if not isinstance(payload, dict):
        return ['payload-not-object']
    if payload.get('contract') != CONTRACT:
        problems.append('contract-mismatch')
    if 'error' in payload:
        if payload['error'] not in ERROR_CODES:
            problems.append('error-code-unknown')
        if not payload.get('message'):
            problems.append('error-message-missing')
        return problems
    if 'status' in payload:  # health
        if payload['status'] != 'ok':
            problems.append('health-not-ok')
        return problems
    if 'available' not in payload:
        problems.append('available-missing')
        return problems
    if not payload.get('ticker'):
        problems.append('ticker-missing')
    if payload.get('available'):
        coverage = payload.get('coverage')
        if not isinstance(coverage, dict):
            problems.append('coverage-missing')
        else:
            for key in ('documents', 'facts', 'events'):
                if not isinstance(coverage.get(key), int):
                    problems.append(f'coverage-{key}-missing')
        if not isinstance(payload.get('metrics'), list):
            problems.append('metrics-missing')
    return problems
