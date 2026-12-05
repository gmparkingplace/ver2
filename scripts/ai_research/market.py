"""시장 변동성(VIX)과 공매도 자료 수집·요약.

VIX는 S&P 500 옵션의 약 30일 변동성 기대이고, 공매도 잔고는 결제일 기준
보고값이다. 둘 다 기업의 미래 실적을 대신하지 않는 보조 근거로만 쓴다.
"""
from csv import DictReader
from datetime import date, datetime, timedelta, timezone
from hashlib import sha256
import io
import json
from pathlib import Path
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

from . import contracts as C

VIX_URL = 'https://cdn.cboe.com/api/global/us_indices/daily_prices/VIX_History.csv'
FINRA_URL = 'https://api.finra.org/data/group/otcMarket/name/consolidatedShortInterest'
UA = 'Stock-Newbby research (local desktop)'
MAX_BYTES = 8 * 1024 * 1024


class MarketError(RuntimeError):
    """시장 자료 수집 실패."""


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


class Client:
    def __init__(self, cache_dir, opener=urlopen, timeout=25, ttl_seconds=6 * 3600, sleep=time.sleep):
        self.cache_dir = Path(cache_dir)
        self.cache_dir.mkdir(parents=True, exist_ok=True)
        self.opener, self.timeout, self.ttl, self.sleep = opener, timeout, ttl_seconds, sleep

    def _paths(self, key):
        digest = sha256(key.encode()).hexdigest()
        return self.cache_dir / f'{digest}.body', self.cache_dir / f'{digest}.json'

    def fetch(self, url, body=None, use_cache=True):
        key = url + ('|' + (body or ''))
        body_path, meta_path = self._paths(key)
        if use_cache and body_path.is_file() and meta_path.is_file():
            meta = json.loads(meta_path.read_text())
            if time.time() - meta.get('fetched_epoch', 0) <= self.ttl:
                return body_path.read_bytes()
        headers = {'User-Agent': UA, 'Accept': 'text/csv, application/json;q=0.9, */*;q=0.8'}
        data = None
        if body is not None:
            headers['Content-Type'] = 'application/json'
            data = body.encode()
        request = Request(url, data=data, headers=headers, method='POST' if data else 'GET')
        try:
            with self.opener(request, timeout=self.timeout) as response:
                raw = response.read(MAX_BYTES)
        except HTTPError as exc:
            raise MarketError(f'http-{exc.code}:{url}') from exc
        except (URLError, TimeoutError, OSError) as exc:
            raise MarketError(f'connection-failed:{type(exc).__name__}') from exc
        body_path.write_bytes(raw)
        meta_path.write_text(json.dumps({'url': url, 'fetched_epoch': time.time()}))
        return raw

    def vix_csv(self):
        return self.fetch(VIX_URL).decode('utf-8', 'replace')

    def short_interest(self, symbol, settlement):
        payload = json.dumps({'limit': 1, 'compareFilters': [
            {'compareType': 'EQUAL', 'fieldName': 'symbolCode', 'fieldValue': symbol},
            {'compareType': 'EQUAL', 'fieldName': 'settlementDate', 'fieldValue': settlement}]})
        return self.fetch(FINRA_URL, body=payload).decode('utf-8', 'replace')


def parse_vix(text):
    rows = []
    for row in DictReader(io.StringIO(text)):
        try:
            rows.append({'date': datetime.strptime(row['DATE'], '%m/%d/%Y').date().isoformat(),
                         'close': float(row['CLOSE'])})
        except (KeyError, TypeError, ValueError):
            continue
    rows.sort(key=lambda item: item['date'])
    return rows


def vix_summary(rows):
    if not rows:
        return None
    recent = rows[-252:]
    latest = rows[-1]
    base = rows[-21] if len(rows) > 20 else None
    change = round((latest['close'] / base['close'] - 1) * 100, 2) if base and base['close'] else None
    below = sum(1 for item in recent if item['close'] <= latest['close'])
    return {'date': latest['date'], 'close': round(latest['close'], 2),
            'change_20d': change,
            'percentile_1y': round(below / len(recent) * 100, 1) if recent else None}


def parse_short_interest(text, symbol):
    text = (text or '').strip()
    if not text or text.startswith('{'):
        return None
    try:
        rows = list(DictReader(io.StringIO(text)))
    except Exception:
        return None
    for row in rows:
        if (row.get('symbolCode') or '').upper() != symbol:
            continue
        try:
            return {
                'settlement': C.day(row['settlementDate'], 'settlement'),
                'shares': int(float(row['currentShortPositionQuantity'])),
                'previous_shares': int(float(row['previousShortPositionQuantity']))
                if row.get('previousShortPositionQuantity') else None,
                'days_to_cover': float(row['daysToCoverQuantity'])
                if row.get('daysToCoverQuantity') else None,
                'change_pct': float(row['changePercent']) if row.get('changePercent') else None,
                'exchange': (row.get('issuerServicesGroupExchangeCode') or '').strip(),
            }
        except (KeyError, TypeError, ValueError):
            return None
    return None


def _settlement_candidates(as_of):
    """공매도 결제일 후보: 매월 15일과 월말 영업일을 최근 순으로 만든다."""
    try:
        anchor = date.fromisoformat(as_of[:10])
    except ValueError:
        anchor = date.today()
    candidates = []
    year, month = anchor.year, anchor.month
    for _ in range(9):
        candidates.append(date(year, month, 15))
        last = date(year, month, 28)
        while last.month == month:
            try:
                last = last + timedelta(days=1)
            except OverflowError:
                break
        last = last - timedelta(days=1)
        while last.weekday() > 4:
            last -= timedelta(days=1)
        candidates.append(last)
        month -= 1
        if month == 0:
            month, year = 12, year - 1
    days = sorted({item for item in candidates if item <= anchor}, reverse=True)
    return [item.isoformat() for item in days]


def latest_short_interest(client, symbol, as_of):
    for settlement in _settlement_candidates(as_of):
        rows = parse_short_interest(client.short_interest(symbol, settlement), symbol)
        if rows:
            return rows
    return None


def collect(store, client, ticker, as_of=None, vix_days=252):
    """VIX와 공매도를 문서·수치로 등록한다. 원천 형식이 바뀌면 저장하지 않는다."""
    ticker = C.ticker(ticker.upper())
    as_of = C.utc(as_of or _now(), 'as_of')
    report = {'ticker': ticker, 'as_of': as_of, 'vix': None, 'short_interest': None,
              'skipped': []}

    rows = parse_vix(client.vix_csv())
    if rows:
        recent = rows[-max(30, vix_days):]
        text = json.dumps(recent, sort_keys=True).encode()
        document = C.SourceDocument(
            doc_id=f'cboe-vix-{recent[-1]["date"]}', publisher='Cboe', kind='volatility-index',
            url=VIX_URL, title='VIX 일별 종가', published_at=f"{recent[-1]['date']}T21:15:00Z",
            fetched_at=_now(), content_hash=sha256(text).hexdigest(),
            license='Cboe 이용 조건 확인 필요')
        store.add_document(document)
        for item in recent:
            store.add_fact(C.Fact(company='VIX', metric='vix_close', value=item['close'],
                                  unit='index', basis='reported', source_doc_id=document.doc_id,
                                  locator=f"VIX close {item['date']}", period_end=item['date'],
                                  scope='market-index'))
        report['vix'] = vix_summary(rows)
    else:
        report['skipped'].append('vix-empty')

    short = latest_short_interest(client, ticker, as_of)
    if short:
        payload = json.dumps(short, sort_keys=True).encode()
        # 실제 공개일을 확인하기 전에는 결제일+12일로 보수적으로 둔다.
        published = C.utc((date.fromisoformat(short['settlement']) + timedelta(days=12)).isoformat()
                          + 'T00:00:00Z', 'published_at')
        document = C.SourceDocument(
            doc_id=f"finra-si-{ticker}-{short['settlement']}", publisher='FINRA',
            kind='short-interest', url=FINRA_URL, title=f'{ticker} 공매도 잔고 (공개일 추정)',
            published_at=published, fetched_at=_now(),
            content_hash=sha256(payload).hexdigest(), license='FINRA 이용 조건 확인 필요')
        store.add_document(document)
        store.add_fact(C.Fact(company=ticker, metric='short_interest_shares', value=short['shares'],
                              unit='shares', basis='reported', source_doc_id=document.doc_id,
                              locator=f"FINRA currentShortPosition {short['settlement']}",
                              period_end=short['settlement']))
        if short.get('days_to_cover') is not None:
            store.add_fact(C.Fact(company=ticker, metric='days_to_cover',
                                  value=short['days_to_cover'], unit='ratio', basis='reported',
                                  source_doc_id=document.doc_id,
                                  locator=f"FINRA daysToCover {short['settlement']}",
                                  period_end=short['settlement']))
        report['short_interest'] = short
    else:
        report['skipped'].append('short-interest-empty')
    return report


def summary(vix_facts, short_facts):
    """저장된 수치에서 화면·프롬프트용 시장 요약을 만든다."""
    result = {'vix': None, 'short_interest': None, 'limitations': []}
    vix = sorted(vix_facts, key=lambda item: item['period_end'])
    if vix:
        latest = vix[-1]
        base = vix[-21] if len(vix) > 20 else None
        change = (round((latest['value'] / base['value'] - 1) * 100, 2)
                  if base and base['value'] else None)
        below = sum(1 for item in vix[-252:] if item['value'] <= latest['value'])
        result['vix'] = {'date': latest['period_end'], 'close': round(latest['value'], 2),
                         'change_20d': change,
                         'percentile_1y': round(below / len(vix[-252:]) * 100, 1)}
    else:
        result['limitations'].append('VIX 자료가 없어 시장 변동성 환경을 확인하지 못했습니다.')

    short = sorted(short_facts, key=lambda item: item['period_end'])
    if short:
        shares = [item for item in short if item['metric'] == 'short_interest_shares']
        cover = [item for item in short if item['metric'] == 'days_to_cover']
        if shares:
            latest = shares[-1]
            result['short_interest'] = {
                'settlement': latest['period_end'], 'shares': latest['value'],
                'days_to_cover': cover[-1]['value'] if cover else None,
                'fact_id': latest['fact_id'], 'source_doc_id': latest['source_doc_id'],
            }
        else:
            result['limitations'].append('공매도 잔고가 없어 수급 보조 지표를 생략했습니다.')
    else:
        result['limitations'].append('공매도 잔고가 없어 수급 보조 지표를 생략했습니다.')
    return result


def limitation_notes(summary_result):
    notes = list(summary_result.get('limitations') or [])
    if summary_result.get('short_interest'):
        notes.append('공매도 잔고는 결제일 기준이며 공개 지연이 있어 현재 포지션과 다를 수 있습니다.')
    if summary_result.get('vix'):
        notes.append('VIX는 S&P 500의 약 30일 변동성 기대이며 개별 기업의 방향 지표가 아닙니다.')
    return notes
