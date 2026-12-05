"""무료 공개 자료 공급처 목록과 접근 점검.

여기의 `reachable`은 이 실행에서 응답을 받았다는 뜻일 뿐 이용 권한·필드 완전성·
장기 안정성을 보증하지 않는다. 원문 재배포는 공급처별 조건을 별도로 확인한다.
"""
from datetime import datetime, timezone
from time import monotonic
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

DEFAULT_HEADERS = {
    'User-Agent': 'Stock-Newbby research (local desktop; contact: user)',
    'Accept': '*/*',
}

# required: 분석 완료에 반드시 필요한 범주. optional: 없으면 범위를 줄여 표시.
SOURCES = (
    {
        'id': 'sec-submissions',
        'name': 'SEC EDGAR 제출 이력',
        'category': 'filings',
        'access': 'public-api',
        'rights': 'SEC 공개 자료. 공정 접근 정책(식별 User-Agent, 초당 요청 제한) 준수',
        'latency': '제출 직후 수 분 내 반영, 공식 지연 보장 없음',
        'cost': 'free',
        'required': True,
        'endpoint': 'https://data.sec.gov/submissions/CIK0000320193.json',
        'docs': 'https://www.sec.gov/search-filings/edgar-application-programming-interfaces',
        'note': '수정 공시·회사명 변경·제출 유형을 함께 확인한다.',
    },
    {
        'id': 'sec-companyfacts',
        'name': 'SEC XBRL 구조화 재무',
        'category': 'fundamentals',
        'access': 'public-api',
        'rights': 'SEC 공개 자료. 공정 접근 정책 준수',
        'latency': '공시 제출 후 순차 반영',
        'cost': 'free',
        'required': True,
        'endpoint': 'https://data.sec.gov/api/xbrl/companyfacts/CIK0000320193.json',
        'docs': 'https://www.sec.gov/search-filings/edgar-application-programming-interfaces',
        'note': '분기/누적 기간과 태그 중복을 검증해야 한다. 태그 부재를 0으로 보지 않는다.',
    },
    {
        'id': 'sec-filing-archive',
        'name': 'SEC 공시 원문 문서',
        'category': 'filings',
        'access': 'public-file',
        'rights': 'SEC 공개 자료. 공정 접근 정책 준수',
        'latency': '제출 즉시',
        'cost': 'free',
        'required': True,
        'endpoint': 'https://www.sec.gov/Archives/edgar/data/320193/000032019325000079/0000320193-25-000079-index.htm',
        'docs': 'https://www.sec.gov/edgar',
        'note': '10-K/10-Q/8-K 원문 위치와 제출 버전을 보존한다.',
    },
    {
        'id': 'sec-fulltext',
        'name': 'SEC EDGAR 전문 검색',
        'category': 'filings',
        'access': 'public-api',
        'rights': 'SEC 공개 자료. 공정 접근 정책 준수',
        'latency': '색인 지연 있음',
        'cost': 'free',
        'required': False,
        'endpoint': 'https://efts.sec.gov/LATEST/search-index?q=%22artificial%20intelligence%22&forms=8-K',
        'docs': 'https://efts.sec.gov/LATEST/search-index?q=test',
        'note': '발견용으로만 사용한다. 검색 결과 요약을 핵심 주장의 유일한 근거로 쓰지 않는다.',
    },
    {
        'id': 'finra-short-interest',
        'name': 'FINRA 공매도 잔고',
        'category': 'short-interest',
        'access': 'public-api',
        'rights': 'FINRA 공개 데이터. 이용 약관·재배포 조건 별도 확인 필요',
        'latency': '격주 결제일 기준, 공개 지연 있음',
        'cost': 'free',
        'required': False,
        'endpoint': 'https://api.finra.org/data/group/otcMarket/name/consolidatedShortInterest?limit=1',
        'docs': 'https://www.finra.org/finra-data/browse-catalog/equity-short-interest',
        'note': '잔고와 공매도 거래량을 섞지 않는다. 분모(유통/발행주식)를 명시한다.',
    },
    {
        'id': 'finra-short-volume',
        'name': 'FINRA Reg SHO 공매도 거래량',
        'category': 'short-interest',
        'access': 'public-file',
        'rights': 'FINRA 공개 데이터. 이용 약관 확인 필요',
        'latency': '영업일 기준 다음 날 공개',
        'cost': 'free',
        'required': False,
        'endpoint': 'https://cdn.finra.org/equity/regsho/daily/CNMSshvol20261113.txt',
        'docs': 'https://www.finra.org/finra-data/browse-catalog/short-sale-volume-data',
        'note': '잔고 증가·순수 하락 베팅과 동일하지 않다.',
    },
    {
        'id': 'cboe-vix-history',
        'name': 'Cboe VIX 일별 이력',
        'category': 'volatility',
        'access': 'public-file',
        'rights': 'Cboe 자료. 재배포·상업적 이용 조건 별도 확인 필요',
        'latency': '일별 종가',
        'cost': 'free',
        'required': False,
        'endpoint': 'https://cdn.cboe.com/api/global/us_indices/daily_prices/VIX_History.csv',
        'docs': 'https://www.cboe.com/tradable_products/vix/',
        'note': 'S&P 500 옵션의 약 30일 변동성 기대다. 개별 종목 방향 지표가 아니다.',
    },
    {
        'id': 'fred-csv',
        'name': 'FRED 경제 시계열 CSV',
        'category': 'macro',
        'access': 'public-file',
        'rights': 'FRED 및 원출처별 이용 조건. 상업적 이용 전 확인 필요',
        'latency': '시계열별 상이, 개정 이력 있음',
        'cost': 'free',
        'required': False,
        'endpoint': 'https://fred.stlouisfed.org/graph/fredgraph.csv?id=DGS10',
        'docs': 'https://fred.stlouisfed.org/',
        'note': '개정 전 값을 현재 사실처럼 쓰지 않는다. 원출처와 기준일을 남긴다.',
    },
    {
        'id': 'company-ir',
        'name': '기업 공식 투자자 자료',
        'category': 'company-ir',
        'access': 'web-only',
        'rights': '기업별 이용 조건. 자동 수집 전 확인 필요',
        'latency': '기업별 상이',
        'cost': 'free',
        'required': False,
        'endpoint': None,
        'docs': 'https://www.sec.gov/edgar/searchedgar/companysearch',
        'note': '전망·가이던스·발표 자료의 1차 출처. 접근 불가하면 사용자 제공 원문을 쓴다.',
    },
    {
        'id': 'market-price',
        'name': '기존 앱 시세 계층',
        'category': 'price',
        'access': 'via-existing-app',
        'rights': '기존 공급처(Yahoo 등) 조건을 그대로 따른다',
        'latency': '기존 앱과 동일',
        'cost': 'free',
        'required': True,
        'endpoint': None,
        'docs': 'docs/FEATURES.md',
        'note': '새 공급처를 추가하지 않는다. 앱이 이미 검증한 수정주가·기간 정의를 재사용한다.',
    },
)

SOURCE_IDS = tuple(item['id'] for item in SOURCES)
_REACHABLE = 'reachable'


def get(source_id):
    for item in SOURCES:
        if item['id'] == source_id:
            return item
    raise KeyError(source_id)


def required_sources():
    return tuple(item for item in SOURCES if item['required'])


def probe(source, opener=urlopen, timeout=20, headers=None):
    """공급처 한 곳의 응답 여부만 확인한다. 내용은 저장하지 않는다."""
    if not source.get('endpoint'):
        return {'source_id': source['id'], 'status': 'skipped',
                'http_status': None, 'bytes': 0, 'elapsed_ms': 0,
                'detail': '자동 점검 대상 아님 (수동·기존 앱 경유)'}
    request = Request(source['endpoint'], headers={**DEFAULT_HEADERS, **(headers or {})}, method='GET')
    started = monotonic()
    try:
        with opener(request, timeout=timeout) as response:
            chunk = response.read(4096)
            elapsed = int((monotonic() - started) * 1000)
            return {'source_id': source['id'], 'status': _REACHABLE,
                    'http_status': getattr(response, 'status', 200), 'bytes': len(chunk),
                    'elapsed_ms': elapsed, 'detail': f'{len(chunk)}바이트 수신'}
    except HTTPError as exc:
        elapsed = int((monotonic() - started) * 1000)
        return {'source_id': source['id'], 'status': 'blocked', 'http_status': exc.code,
                'bytes': 0, 'elapsed_ms': elapsed, 'detail': f'HTTP {exc.code}'}
    except (URLError, TimeoutError, OSError) as exc:
        elapsed = int((monotonic() - started) * 1000)
        return {'source_id': source['id'], 'status': 'unreachable', 'http_status': None,
                'bytes': 0, 'elapsed_ms': elapsed, 'detail': type(exc).__name__}


def check_all(store=None, opener=urlopen, timeout=20, sleep=None, sources=None):
    """순차 점검. SEC 공정 접근을 위해 호출 간 간격을 둔다."""
    import time as _time
    pause = sleep if sleep is not None else _time.sleep
    results = []
    for source in (sources if sources is not None else SOURCES):
        outcome = probe(source, opener=opener, timeout=timeout)
        results.append(outcome)
        if store is not None:
            store.record_source_check(source['id'], outcome['status'], outcome['detail'],
                                      checked_at=datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ'))
        if source.get('endpoint'):
            pause(0.25)
    return results


def coverage(results=None):
    """필수 범주가 이번 점검에서 실제로 응답했는지 요약한다.

    자동 점검 대상이 아닌 필수 자료(기존 앱 시세)는 `manual_required`로 분리해
    네트워크 점검 실패와 구별한다.
    """
    status = {item['source_id']: item['status'] for item in (results or [])}
    auto = [item for item in required_sources() if item.get('endpoint')]
    manual = [item['id'] for item in required_sources() if not item.get('endpoint')]
    missing = [item['id'] for item in auto if status.get(item['id']) != _REACHABLE]
    return {'ok': not missing, 'unverified_required': missing, 'manual_required': manual,
            'verified': sorted(k for k, v in status.items() if v == _REACHABLE)}
