"""SEC EDGAR 읽기 전용 수집기.

공정 접근 정책을 지키기 위해 식별 가능한 User-Agent와 호출 간격을 사용하고,
응답은 개인 작업 폴더의 캐시에만 둔다. 인증정보·계좌 자료는 다루지 않는다.
"""
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

DATA_HOST = 'https://data.sec.gov'
ARCHIVE_HOST = 'https://www.sec.gov/Archives/edgar/data'
TICKERS_URL = 'https://www.sec.gov/files/company_tickers.json'
DEFAULT_UA = os.environ.get(
    'CHART_SEC_USER_AGENT', 'Stock-Newbby local research (contact not configured)')

ACCESSION = re.compile(r'^\d{10}-\d{2}-\d{6}$')
CIK = re.compile(r'^\d{1,10}$')
DOCUMENT_FORMS = frozenset({'10-K', '10-K/A', '10-Q', '10-Q/A', '8-K', '8-K/A'})
MAX_DOCUMENT_BYTES = 32 * 1024 * 1024


class EdgarError(RuntimeError):
    """수집 실패. 원인 코드를 보존한다."""


def cik10(value):
    value = str(value).strip()
    if not CIK.match(value):
        raise EdgarError('cik-invalid')
    return value.zfill(10)


def cik_archive(value):
    return str(int(cik10(value)))


def filing_url(cik, accession, document):
    if not ACCESSION.match(accession or ''):
        raise EdgarError('accession-invalid')
    document = (document or '').lstrip('/')
    if not document or '..' in document.split('/'):
        raise EdgarError('document-invalid')
    return f'{ARCHIVE_HOST}/{cik_archive(cik)}/{accession.replace("-", "")}/{document}'


def filing_json_url(cik, accession):
    if not ACCESSION.match(accession or ''):
        raise EdgarError('accession-invalid')
    return f'{ARCHIVE_HOST}/{cik_archive(cik)}/{accession.replace("-", "")}/index.json'


def parse_tickers(payload):
    rows = payload if isinstance(payload, list) else list(payload.values())
    result = {}
    for row in rows:
        ticker, cik, title = row.get('ticker'), row.get('cik_str'), row.get('title')
        if not ticker or cik is None:
            continue
        result[str(ticker).upper()] = {'cik': cik10(cik), 'title': str(title or '').strip()}
    return result


def parse_filings(payload, forms=DOCUMENT_FORMS, limit=40):
    """submissions 응답에서 최근 공시를 최신순으로 정리한다."""
    recent = (payload or {}).get('filings', {}).get('recent', {})
    columns = ('accessionNumber', 'form', 'filingDate', 'reportDate', 'acceptanceDateTime',
               'primaryDocument', 'primaryDocDescription', 'items', 'isXBRL', 'isInlineXBRL')
    rows = {name: recent.get(name) or [] for name in columns}
    length = max((len(values) for values in rows.values()), default=0)
    filings = []
    for index in range(length):
        row = {name: (rows[name][index] if index < len(rows[name]) else None) for name in columns}
        form = (row['form'] or '').strip()
        if form not in forms:
            continue
        accession = (row['accessionNumber'] or '').strip()
        if not ACCESSION.match(accession):
            continue
        filings.append({
            'accession': accession,
            'form': form,
            'filing_date': (row['filingDate'] or '').strip(),
            'report_date': (row['reportDate'] or '').strip() or None,
            'accepted_at': (row['acceptanceDateTime'] or '').strip() or None,
            'primary_document': (row['primaryDocument'] or '').strip() or None,
            'description': (row['primaryDocDescription'] or '').strip() or None,
            'items': [item.strip() for item in (row['items'] or '').split(',') if item.strip()],
            'xbrl': bool(row['isXBRL'] or row['isInlineXBRL']),
        })
        if len(filings) >= limit:
            break
    filings.sort(key=lambda item: (item['filing_date'], item['accession']), reverse=True)
    return filings


def _retry_after(exc):
    value = exc.headers.get('Retry-After') if getattr(exc, 'headers', None) else None
    if not value:
        return None
    try:
        return max(0.0, float(value))
    except ValueError:
        try:
            return max(0.0, (parsedate_to_datetime(value) - datetime.now(timezone.utc)).total_seconds())
        except (TypeError, ValueError):
            return None


class EdgarClient:
    def __init__(self, cache_dir, user_agent=None, opener=urlopen, sleep=time.sleep,
                 min_interval=0.15, timeout=25, retries=3, ttl_seconds=6 * 3600):
        self.cache_dir = Path(cache_dir)
        self.cache_dir.mkdir(parents=True, exist_ok=True)
        self.user_agent = (user_agent or DEFAULT_UA).strip()
        if not self.user_agent:
            raise EdgarError('user-agent-required')
        # SEC는 연락처가 있는 식별자를 요청한다. 미설정이면 수집은 하되 보고에 남긴다.
        self.contact_configured = '@' in self.user_agent
        self.opener, self.sleep = opener, sleep
        self.min_interval, self.timeout, self.retries = min_interval, timeout, retries
        self.ttl = ttl_seconds
        self._last = 0.0

    # -- 캐시 -----------------------------------------------------------
    def _paths(self, url):
        digest = sha256(url.encode()).hexdigest()
        return self.cache_dir / f'{digest}.body', self.cache_dir / f'{digest}.json'

    def cached(self, url):
        body_path, meta_path = self._paths(url)
        if not (body_path.is_file() and meta_path.is_file()):
            return None
        meta = json.loads(meta_path.read_text())
        if time.time() - meta.get('fetched_epoch', 0) > self.ttl:
            return None
        return body_path.read_bytes()

    def _store(self, url, body, status):
        body_path, meta_path = self._paths(url)
        body_path.write_bytes(body)
        meta_path.write_text(json.dumps({'url': url, 'status': status,
                                         'fetched_epoch': time.time()}, ensure_ascii=False))

    # -- 요청 -----------------------------------------------------------
    def _throttle(self):
        wait = self.min_interval - (time.monotonic() - self._last)
        if wait > 0:
            self.sleep(wait)
        self._last = time.monotonic()

    def fetch(self, url, use_cache=True, max_bytes=MAX_DOCUMENT_BYTES):
        if not url.startswith(('https://data.sec.gov/', 'https://www.sec.gov/')):
            raise EdgarError('url-not-sec')
        if use_cache:
            hit = self.cached(url)
            if hit is not None:
                return hit
        last = None
        for attempt in range(self.retries):
            self._throttle()
            request = Request(url, headers={
                'User-Agent': self.user_agent,
                'Accept': 'application/json, text/html;q=0.9, */*;q=0.8',
            })
            try:
                with self.opener(request, timeout=self.timeout) as response:
                    chunks, size = [], 0
                    while True:
                        chunk = response.read(65536)
                        if not chunk:
                            break
                        size += len(chunk)
                        if size > max_bytes:
                            raise EdgarError('response-too-large')
                        chunks.append(chunk)
                    body = b''.join(chunks)
                    self._store(url, body, getattr(response, 'status', 200))
                    return body
            except HTTPError as exc:
                last = exc
                if exc.code in (403, 404):
                    raise EdgarError(f'http-{exc.code}:{url}') from exc
                if exc.code == 429 or 500 <= exc.code < 600:
                    pause = _retry_after(exc) or (2 ** attempt)
                    self.sleep(min(pause, 10))
                    continue
                raise EdgarError(f'http-{exc.code}:{url}') from exc
            except (URLError, TimeoutError, OSError) as exc:
                last = exc
                self.sleep(min(2 ** attempt, 8))
        raise EdgarError(f'request-failed:{type(last).__name__}')

    def json(self, url, use_cache=True):
        body = self.fetch(url, use_cache=use_cache)
        try:
            return json.loads(body.decode('utf-8'))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise EdgarError('json-invalid') from exc

    # -- 공개 API -------------------------------------------------------
    def tickers(self):
        return parse_tickers(self.json(TICKERS_URL))

    def submissions(self, cik):
        return self.json(f'{DATA_HOST}/submissions/CIK{cik10(cik)}.json')

    def companyfacts(self, cik):
        return self.json(f'{DATA_HOST}/api/xbrl/companyfacts/CIK{cik10(cik)}.json')

    def filing_index(self, cik, accession):
        return self.json(filing_json_url(cik, accession))

    def document(self, cik, accession, name):
        return self.fetch(filing_url(cik, accession, name))
