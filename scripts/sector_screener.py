"""고정 섹터 관찰판: 저장된 Yahoo 확정 일봉과 설치된 Rust 실행기만 사용한다."""
from collections import deque
from copy import deepcopy
from datetime import date, datetime, timedelta, timezone
import json
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile
from threading import BoundedSemaphore, Lock
from time import monotonic
from urllib.parse import urlsplit

import exchange_sessions
import screener_data
import sector_feature

ROOT = Path(__file__).resolve().parents[1]
CATALOG = ROOT / 'config' / 'sector-catalog.json'
CATALOG_V2 = ROOT / 'config' / 'sector-catalog-v2.json'
ENGINE = ROOT / 'work' / 'sector-engine' / ('chart-sector.exe' if os.name == 'nt' else 'chart-sector')
SCHEMA = 'sector-screener-v1'
ENGINE_VERSION = '0.1.0'
SECTORS = {'XLK': '기술', 'XLF': '금융', 'XLE': '에너지', 'XLV': '헬스케어',
           'XLI': '산업재', 'XLY': '임의소비재', 'XLP': '필수소비재', 'XLU': '유틸리티',
           'XLB': '소재', 'XLRE': '부동산', 'XLC': '커뮤니케이션'}
MAX_INPUT = 2 * 1024 * 1024
MAX_OUTPUT = 1024 * 1024
MAX_MEMBERS = 200
# 개별 주식은 전략·복기용 이력을 64봉으로 자르지 않는다. 엔진 입력 한도(2 MiB)를
# 넘지 않도록 충분한 상한만 둔다. ETF/IWM의 64거래일 창과는 별개다.
MEMBER_HISTORY = 400
_ENGINE_BARS_BUDGET = 1536 * 1024
_BAR_JSON_BYTES = 96
_CALLS = deque()
_RATE_LOCK = Lock()
_EXECUTION = BoundedSemaphore(1)
RequestError = screener_data.RequestError


class EngineError(Exception):
    def __init__(self, status, reason):
        self.status, self.reason = status, reason


def _symbol(value):
    return isinstance(value, str) and re.fullmatch(r'[A-Z][A-Z0-9]*(?:[.-][A-Z0-9]+)*', value) and len(value) <= 24


def _catalog():
    """v2가 켜져 있고 유효하면 단일 원본에서 v1 형식으로 투영하고, 아니면 기존 파일을 읽는다."""
    if sector_feature.enabled():
        try:
            import sector_catalog
            return sector_catalog.v1_sectors(sector_catalog.load(CATALOG_V2))
        except (ImportError, OSError, ValueError, TypeError, KeyError):
            # v2 후보가 없거나 검증에 실패하면 구버전 실행·복구용 파일을 그대로 쓴다.
            # 일부만 유효한 v2를 정상 목록으로 축소하지 않는다.
            pass
    # 아래는 구버전 실행·복구용 v1 파일 파서다. 한 섹터의 잘못된 그룹은 다른
    # 섹터에 전파하지 않는다.
    with CATALOG.open('rb') as stream:
        raw = stream.read(256 * 1024 + 1)
    if len(raw) > 256 * 1024:
        raise ValueError('catalog-too-large')
    value = json.loads(raw, object_pairs_hook=screener_data._unique_object)
    if (not isinstance(value, dict) or value.get('version') != 1 or value.get('benchmark') != 'IWM'
            or not isinstance(value.get('sectors'), list)):
        raise ValueError('invalid-catalog')
    entries = value['sectors']
    if len(entries) != 11 or any(not isinstance(item, dict) for item in entries):
        raise ValueError('invalid-catalog')
    if {item.get('symbol') for item in entries} != set(SECTORS):
        raise ValueError('invalid-catalog')
    result = []
    for entry in entries:
        item = {'symbol': entry['symbol'], 'name': entry.get('name'), 'groups': [], 'assets': []}
        if not isinstance(item['name'], str) or not 0 < len(item['name']) <= 100:
            item['name'] = SECTORS[item['symbol']]
        try:
            groups = entry['groups']
            if not isinstance(groups, list) or len(groups) > 20:
                raise ValueError('invalid-groups')
            names, symbols = set(), set()
            for group in groups:
                name, members = group['name'], group['members']
                if (not isinstance(name, str) or not name.strip() or len(name) > 100
                        or name.strip().casefold() in names or not isinstance(members, list) or not members):
                    raise ValueError('invalid-group')
                names.add(name.strip().casefold())
                selected = []
                for member in members:
                    code, label = member['symbol'], member['name']
                    if (not _symbol(code) or code in symbols or code in SECTORS or code == 'IWM'
                            or not isinstance(label, str) or not 0 < len(label) <= 200):
                        raise ValueError('invalid-member')
                    symbols.add(code)
                    selected.append(code)
                    item['assets'].append(dict(symbol=code, name=label, kind='stock', group=name.strip()))
                item['groups'].append(dict(name=name.strip(), symbols=selected))
            if len(symbols) > MAX_MEMBERS:
                raise ValueError('too-many-members')
        except (KeyError, TypeError, ValueError):
            item.update(groups=[], assets=[], catalogReason='invalid-sector-groups')
        result.append(item)
    return result


def _sessions(as_of):
    end = date.fromisoformat(as_of)
    labels = exchange_sessions._calendar('US').sessions_in_range(
        (end - timedelta(days=180)).isoformat(), as_of)
    days = [str(label)[:10] for label in labels][-64:]
    if len(days) != 64 or days[-1] != as_of:
        raise ValueError('calendar-unavailable')
    return days


def _number(value):
    return type(value) in (int, float) and math.isfinite(value)


def member_history_limit(count):
    """등록 종목이 많아도 엔진 입력 2 MiB를 넘기지 않는 봉 이력 상한."""
    if count <= 0:
        return MEMBER_HISTORY
    return max(64, min(MEMBER_HISTORY, _ENGINE_BARS_BUDGET // (count * _BAR_JSON_BYTES)))


def _bar_values(day, bar, positive_volume):
    """사용 창의 한 봉을 OHLCV 수치까지 검사해 엔진 입력 형식으로 만든다."""
    try:
        values = {key: bar[key] for key in ('open', 'high', 'low', 'close', 'volume')}
    except (KeyError, TypeError):
        raise ValueError('invalid-bars') from None
    if not all(_number(value) for value in values.values()):
        raise ValueError('invalid-ohlcv')
    if any(values[key] <= 0 for key in ('open', 'high', 'low', 'close')):
        raise ValueError('invalid-ohlcv')
    if values['volume'] < 0 or positive_volume and values['volume'] <= 0:
        raise ValueError('invalid-ohlcv')
    if not values['low'] <= min(values['open'], values['close']) <= max(values['open'], values['close']) <= values['high']:
        raise ValueError('invalid-ohlcv')
    return dict(time=day, **values)


def _bars(row, as_of, sessions, observation=False, limit=64):
    """행별 검증 및 미래 봉 절단.

    구조(날짜 형식·중복·순서·심볼)는 미래 봉을 포함한 전체 봉에서 확인한다. ETF/IWM의
    엄격한 가격·거래량 검사는 실제로 쓰는 최근 64개 XNYS 거래일에만 적용하고, 그 창의
    날짜가 달력과 일치해야 한다. 개별 주식도 최근 구간의 날짜가 XNYS 일정과 맞는지
    확인하되, 짧은 연속 이력은 가진 봉 수만큼만 대조한다. 거래량 0은 개별 주식에서
    결측 가능 값으로 허용하고, 전략·복기용 긴 봉 이력은 64봉으로 자르지 않는다.
    """
    try:
        if row.get('status') != 'ready':
            return []
        if row.get('expectedDate') != as_of:
            row.update(status='unconfirmed', reason='expected-date-mismatch')
            return []
        frame = row['frame']
        if (not isinstance(frame, dict) or frame.get('symbol') != row['symbol']
                or frame.get('source') != 'yfinance' or frame.get('tf', 'D') != 'D'):
            raise ValueError('unsupported-source')
        candles = frame['candles']
        if not isinstance(candles, list) or len(candles) > 10000:
            raise ValueError('invalid-bars')
        visible, previous = [], ''
        for bar in candles:
            day = bar['time']
            if not isinstance(day, str) or not re.fullmatch(r'\d{4}-\d{2}-\d{2}', day):
                raise ValueError('invalid-daily-dates')
            try:
                date.fromisoformat(day)
            except ValueError:
                raise ValueError('invalid-daily-dates') from None
            # 중복과 역순은 미래 봉을 포함한 전체 구조에서 거절한다.
            if day <= previous:
                raise ValueError('invalid-daily-order')
            previous = day
            # 확정 대상 이후의 장중/미래 봉은 계산 입력에 절대 넣지 않는다.
            if day > as_of:
                continue
            visible.append((day, bar))
        if not visible or visible[-1][0] != as_of:
            row.update(status='unconfirmed', reason='expected-candle-missing')
            return []
        if observation:
            if len(visible) < 64 or len(sessions) < 64:
                row.update(status='insufficient', reason='window-short')
                return []
            recent = visible[-64:]
            # ETF와 IWM은 같은 날을 함께 빠뜨린 저장 자료도 XNYS 일정과 대조한다.
            if [day for day, _ in recent] != sessions[-64:]:
                row.update(status='calendar-gap', reason='missing-trading-sessions')
                return []
            # 실제 비교 창 안의 0거래량은 결측과 무거래를 구분할 수 없어 보류한다.
            window = [_bar_values(day, bar, True) for day, bar in recent]
        else:
            recent = visible[-min(64, len(visible)):]
            if [day for day, _ in recent] != sessions[-len(recent):]:
                row.update(status='calendar-gap', reason='missing-trading-sessions')
                return []
            bars = [_bar_values(day, bar, False) for day, bar in visible]
            window = bars[-limit:] if limit is not None and limit > 0 else bars
        closes = [bar['close'] for bar in window]
        if not math.isfinite(max(closes) / min(closes)):
            raise ValueError('invalid-ohlcv')
        return window
    except (KeyError, TypeError, ValueError, OverflowError) as error:
        reason = str(error) if str(error) in ('unsupported-source', 'invalid-daily-dates',
                  'invalid-daily-order', 'invalid-ohlcv') else 'invalid-bars'
        row.update(status='cache-error', reason=reason, frame=None)
        return []


def _observation(value, symbol):
    if not isinstance(value, dict) or value.get('symbol') != symbol:
        raise ValueError('invalid-observation')
    if value.get('state') not in ('insufficient', 'recovering', 'leading', 'weakening', 'lagging', 'neutral'):
        raise ValueError('invalid-observation')
    if not isinstance(value.get('reason'), str):
        raise ValueError('invalid-observation')
    for key in ('drawdown', 'returnShort', 'returnMid', 'returnLong', 'relShort', 'relMid', 'relLong'):
        if key not in value or not (value[key] is None or _number(value[key])):
            raise ValueError('invalid-observation')
    if 'aboveMa' not in value or value['aboveMa'] is not None and type(value['aboveMa']) is not bool:
        raise ValueError('invalid-observation')
    if value['state'] != 'insufficient' and any(value[key] is None for key in (
            'drawdown', 'returnShort', 'returnMid', 'returnLong', 'relShort', 'relMid', 'relLong', 'aboveMa')):
        raise ValueError('invalid-observation')


def _bundle(value, request, groups):
    if (not isinstance(value, dict) or value.get('sector') != request.get('sector', request.get('sectorSymbols', [None])[0])
            or value.get('asOf') != request['asOf']):
        raise ValueError('invalid-bundle')
    members = {code for group in groups for code in group['symbols']}
    rows = value.get('members')
    if (not isinstance(rows, list) or len(rows) != len(members)
            or {item.get('symbol') for item in rows if isinstance(item, dict)} != members):
        raise ValueError('invalid-bundle')
    for item in rows:
        if item.get('state') not in ('above', 'below', 'insufficient') or type(item.get('aboveMa')) not in (bool, type(None)):
            raise ValueError('invalid-bundle')
        if item.get('aboveMa') is not {'above': True, 'below': False, 'insufficient': None}[item['state']]:
            raise ValueError('invalid-bundle')
    output_groups = value.get('groups')
    if not isinstance(output_groups, list) or len(output_groups) != len(groups):
        raise ValueError('invalid-bundle')
    for item, group in zip(output_groups, groups):
        if not isinstance(item, dict) or item.get('name') != group['name'] or item.get('members') != len(group['symbols']):
            raise ValueError('invalid-bundle')
        for key in ('evaluated', 'above', 'below', 'insufficient'):
            if type(item.get(key)) is not int or not 0 <= item[key] <= len(group['symbols']):
                raise ValueError('invalid-bundle')
        if item['above'] + item['below'] != item['evaluated'] or item['evaluated'] + item['insufficient'] != item['members']:
            raise ValueError('invalid-bundle')
        if 'breadth' not in item or item.get('state') not in ('sufficient', 'insufficient'):
            raise ValueError('invalid-bundle')
        if item.get('breadth') is not None and (not _number(item['breadth']) or not 0 <= item['breadth'] <= 1):
            raise ValueError('invalid-bundle')
    summary = value.get('summary')
    if not isinstance(summary, dict):
        raise ValueError('invalid-bundle')
    for key in ('evaluated', 'above', 'pairedEvaluated', 'groupsEvaluated'):
        if type(summary.get(key)) is not int or not 0 <= summary[key] <= (len(groups) if key == 'groupsEvaluated' else len(members)):
            raise ValueError('invalid-bundle')
    for key in ('breadth', 'breadthChange', 'spread'):
        if key not in summary or summary[key] is not None and (not _number(summary[key]) or not -1 <= summary[key] <= 1):
            raise ValueError('invalid-bundle')


def _validate(value, request):
    op = request['op']
    if op == 'bundle':
        _bundle(value, request, request['groups'])
        return value
    expected = set(request.get('sectorSymbols', request['bars'])) - {'IWM'}
    if (not isinstance(value, dict) or value.get('asOf') != request['asOf'] or value.get('benchmark') != 'IWM'
            or not isinstance(value.get('sectors'), list) or len(value['sectors']) != len(expected)):
        raise ValueError('invalid-sectors-response')
    if {item.get('symbol') for item in value['sectors'] if isinstance(item, dict)} != expected:
        raise ValueError('invalid-sectors-response')
    for item in value['sectors']:
        _observation(item, item['symbol'])
        if op == 'observe':
            groups = request.get('bundles', {}).get(item['symbol'])
            if groups is not None:
                _bundle(item.get('bundle'), request, groups)
            elif item.get('bundle') is not None:
                raise ValueError('unexpected-bundle')
    if op == 'observe':
        focus = value.get('focus')
        if (not isinstance(focus, list) or any(not isinstance(code, str) for code in focus)
                or len(focus) != len(set(focus)) or not set(focus) <= expected):
            raise ValueError('invalid-focus')
    return value


def _run(request):
    raw = (json.dumps(request, ensure_ascii=False, allow_nan=False, separators=(',', ':')) + '\n').encode()
    if len(raw) > MAX_INPUT:
        raise EngineError('error', 'engine-input-too-large')
    if not ENGINE.is_file():
        raise EngineError('unavailable', 'engine-not-installed')
    if not _EXECUTION.acquire(blocking=False):
        raise RequestError(429, 'sector-engine-busy')
    try:
        with _RATE_LOCK:
            tick = monotonic()
            while _CALLS and tick - _CALLS[0] >= 60:
                _CALLS.popleft()
            if len(_CALLS) >= 30:
                raise RequestError(429, 'sector-engine-rate-limit')
            _CALLS.append(tick)
        # 출력을 파일로 받아 메모리 사용량을 제한한다. stderr/내부 경로는 공개하지 않는다.
        with tempfile.TemporaryFile() as output:
            result = subprocess.run([str(ENGINE)], input=raw, stdout=output, stderr=subprocess.DEVNULL,
                                    shell=False, timeout=3, cwd=str(ROOT), check=False)
            output.seek(0)
            response = output.read(MAX_OUTPUT + 1)
        if result.returncode or len(response) > MAX_OUTPUT:
            raise ValueError('invalid-engine-output')
        lines = response.splitlines()
        if len(lines) != 1:
            raise ValueError('invalid-jsonl-response')
        envelope = json.loads(lines[0], object_pairs_hook=screener_data._unique_object,
                              parse_constant=lambda _: (_ for _ in ()).throw(ValueError('nonfinite')))
        json.dumps(envelope, allow_nan=False)
        if not isinstance(envelope, dict) or envelope.get('ok') is not True or set(envelope) != {'ok', 'value'}:
            raise ValueError('engine-rejected-input')
        return _validate(envelope['value'], request)
    except (OSError, subprocess.SubprocessError, ValueError, TypeError, KeyError, IndexError, OverflowError):
        raise EngineError('error', 'engine-execution-failed') from None
    finally:
        _EXECUTION.release()


def snapshot(sector=None, provider='yfinance', now=None):
    now = screener_data._aware(now or datetime.now(timezone.utc))
    catalog = _catalog()
    if sector is not None and sector not in SECTORS:
        raise RequestError(400, 'invalid-sector')
    selected = next((item for item in catalog if item['symbol'] == sector), None)
    entries = [selected] if selected else catalog
    try:
        as_of = screener_data.expected_date('IWM', now)
        sessions = _sessions(as_of)
    except Exception:
        as_of, sessions = None, []
    codes = ['IWM'] + [item['symbol'] for item in entries]
    if selected:
        codes += [item['symbol'] for item in selected['assets']]
    member_limit = member_history_limit(len(selected['assets']) if selected else 0)
    # 재요청은 항상 저장 자료를 다시 읽어 같은 날 새로 준비된 봉을 즉시 반영한다.
    saved = screener_data.frames(codes, provider=provider, now=now)
    by_code = {row['symbol']: deepcopy(row) for row in saved['rows']}
    bars = {}
    for code in codes:
        row = by_code.setdefault(code, dict(symbol=code, status='missing', expectedDate=as_of, frame=None))
        if row['status'] != 'ready' or as_of is None:
            try:
                json.dumps(row, allow_nan=False)
            except (TypeError, ValueError, OverflowError):
                row.update(status='cache-error', reason='invalid-saved-frame', frame=None)
        if as_of is None:
            row.update(status='calendar', reason='calendar-unavailable')
            bars[code] = []
        else:
            is_observation = code in SECTORS or code == 'IWM'
            bars[code] = _bars(row, as_of, sessions, observation=is_observation,
                               limit=None if is_observation else member_limit)
    benchmark = by_code['IWM']
    result = dict(schema=SCHEMA, engineVersion=ENGINE_VERSION,
                  mode='detail' if selected else 'overview', asOf=as_of, checkedAt=now.isoformat(),
                  source='yfinance', benchmark='IWM', benchmarkStatus=benchmark['status'], engineStatus='not-needed')
    summaries = {}
    for item in entries:
        row = by_code[item['symbol']]
        summaries[item['symbol']] = dict(symbol=item['symbol'], name=item['name'], dataStatus=row['status'],
            reason=row.get('reason'), fetchedAt=(row.get('frame') or {}).get('fetchedAt'),
            value=None, memberCount=len(item['assets']))
    request = None
    if selected:
        result.update(sector=summaries[sector], groups=selected['groups'], bundle=None, focus=False,
                      assets=selected['assets'], rows=[by_code[item['symbol']] for item in selected['assets']])
        if selected.get('catalogReason'):
            result['groupStatus'] = selected['catalogReason']
        if as_of and bars['IWM'] and bars[sector]:
            request = dict(op='observe', asOf=as_of, benchmark='IWM', sectorSymbols=[sector],
                           bars={'IWM': bars['IWM'], sector: bars[sector]}, bundles={})
            if selected['groups']:
                request['bundles'][sector] = selected['groups']
                request['bars'].update({item['symbol']: bars[item['symbol']] for item in selected['assets']})
        elif as_of and selected['groups']:
            request = dict(op='bundle', asOf=as_of, benchmark='IWM', sector=sector,
                           groups=selected['groups'], bars={item['symbol']: bars[item['symbol']] for item in selected['assets']})
    else:
        result['sectors'] = list(summaries.values())
        available = {code: bars[code] for code in SECTORS if bars.get(code)}
        if as_of and bars['IWM'] and available:
            request = dict(op='sectors', asOf=as_of, benchmark='IWM', bars={'IWM': bars['IWM'], **available})
    if request:
        try:
            value = _run(request)
            result['engineStatus'] = 'ready'
            if request['op'] == 'bundle':
                result['bundle'] = value
            else:
                for observation in value['sectors']:
                    summaries[observation['symbol']]['value'] = observation
                if selected:
                    result['bundle'] = value['sectors'][0].get('bundle')
                    result['focus'] = sector in value['focus']
        except EngineError as error:
            result.update(engineStatus=error.status, engineReason=error.reason)
    return result


def handle(handler, provider_choice):
    target = urlsplit(handler.path)
    if target.path != '/api/sector-screener':
        return False
    headers = [('Cache-Control', 'no-store')]
    try:
        if handler.command != 'GET':
            raise RequestError(405, 'method-not-allowed')
        if target.query and not re.fullmatch(r'sector=(?:' + '|'.join(SECTORS) + ')', target.query):
            raise RequestError(400, 'invalid-query')
        sector = target.query.split('=', 1)[1] if target.query else None
        handler._send_json(200, snapshot(sector, provider=provider_choice('D')), headers)
    except RequestError as error:
        if error.status == 429:
            headers.append(('Retry-After', '3'))
        handler._send_json(error.status, dict(error=error.reason, kind=error.reason), headers)
    except Exception:
        handler._send_json(503, dict(error='sector-screener-unavailable', kind='sector-screener-unavailable'), headers)
    return True
