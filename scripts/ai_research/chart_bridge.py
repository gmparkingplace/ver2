"""차트 앱이 게시한 기술적 판단을 읽는 연결부.

차트 판단은 펀더멘털을 반영하지 않은 기술적 분석이다. 분석 결과에서도
그 성격을 명시하고, 차트 앱이 꺼져 있으면 연결하지 못했다고 남긴다.
"""
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen
import json
import os

from . import service_contract

DEFAULT_BASE = os.environ.get('CHART_APP_URL', 'http://127.0.0.1:8735')


def unavailable(reason):
    return {'available': False, 'reason': reason, 'note': '기술적 분석 · 펀더멘털 미반영'}


def fetch(base_url=None, ticker=None, timeout=2.0, opener=urlopen):
    if not ticker:
        return unavailable('ticker-required')
    base = (base_url or DEFAULT_BASE).rstrip('/')
    url = f'{base}/api/signal-snapshot?code={ticker.upper()}'
    request = Request(url, headers={'Accept': 'application/json'})
    try:
        with opener(request, timeout=timeout) as response:
            payload = json.loads(response.read(256 * 1024).decode('utf-8'))
    except HTTPError as exc:
        return unavailable('no-snapshot' if exc.code == 404 else f'http-{exc.code}')
    except (URLError, TimeoutError, OSError):
        return unavailable('chart-app-unreachable')
    except (ValueError, UnicodeDecodeError):
        return unavailable('bad-json')
    problems = service_contract.validate_signal(payload)
    if problems:
        return unavailable('contract:' + ','.join(problems))
    verdict = payload['verdict']
    price = payload['price']
    return {
        'available': True,
        'ticker': payload['ticker'],
        'timeframe': payload['timeframe'],
        'as_of': payload['as_of'],
        'price': {'value': price['value'], 'currency': price.get('currency', 'USD'),
                  'source': price.get('source')},
        'levels': payload.get('levels'),
        'verdict': {'code': verdict['code'], 'label': verdict.get('label'),
                    'ruleVersion': verdict['ruleVersion']},
        'provisional': bool(payload.get('provisional')),
        'basis': payload.get('basis'),
        'savedAt': payload.get('savedAt'),
        'note': '기술적 분석 · 펀더멘털 미반영',
    }


def limitation(snapshot):
    if snapshot and snapshot.get('available'):
        return [f"차트 판단은 {snapshot['timeframe']}주기 기술적 분석이며 펀더멘털을 반영하지 않습니다."]
    return ['차트 앱의 기술적 판단을 연결하지 못했습니다(앱 미실행 또는 스냅샷 없음).']
