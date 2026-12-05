#!/usr/bin/env python3
"""Loopback fixture transport; control requests use the production mailbox unchanged."""
import argparse
import copy
import datetime as dt
import io
import json
import mimetypes
from pathlib import Path
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs, unquote

ROOT = Path(__file__).resolve().parents[2]
DASH = ROOT / 'results/dashboard'
# 선택형 성능 시험만 기준 복사본을 사용한다. 일반 회귀의 가져오기·정적 경로는 그대로다.
import os
import hashlib
PERF_ONLY = os.environ.get('SECTOR_PERF_ONLY') == '1'
PERF_SOURCE = os.environ.get('SECTOR_PERF_SOURCE_ROOT') if PERF_ONLY else None
SOURCE_ROOT = Path(PERF_SOURCE).resolve(strict=True) if PERF_SOURCE else ROOT
if PERF_ONLY:
    for directory in ('scripts', 'config', 'work/sector-engine'):
        if not (SOURCE_ROOT / directory).is_dir():
            raise RuntimeError('성능 시험 기준 소스 디렉터리 없음: ' + directory)
    # 사용자 설정·인증·공유 DB·외부 공급처를 읽지 않는다.
    for flag in ('CHART_SHARED_CACHE', 'CHART_HORIZONTAL_PATTERNS', 'CHART_FLAG_PATTERNS',
                 'CHART_TRIANGLE_PATTERNS', 'CHART_STRUCTURE_PATTERNS',
                 'CHART_STRUCTURE_EVIDENCE_V2', 'CHART_SERVER_MONITOR'):
        os.environ[flag] = '0'
    os.environ['CHART_SECTOR_EXPLORER_V2'] = '1'
    def _loopback_only(event, args):
        if event == 'socket.connect' and isinstance(args[1], tuple):
            if args[1][0] not in ('127.0.0.1', '::1'):
                raise RuntimeError('성능 시험의 외부 연결 금지')
    sys.addaudithook(_loopback_only)
sys.path.insert(0, str(SOURCE_ROOT / 'scripts'))
# 기준에 있는 최상위 UI JS/CSS/HTML 중 현재와 다른 파일만 기준으로 제공한다.
# 글꼴·lib·동결 자료 등 나머지 정적 자원은 현재 프로젝트에서 읽는다.
PERF_UI = {}
if PERF_ONLY and SOURCE_ROOT != ROOT:
    source_dash = SOURCE_ROOT / 'results/dashboard'
    for candidate in sorted(source_dash.iterdir()):
        if candidate.is_file() and candidate.suffix in ('.js', '.css', '.html'):
            current = DASH / candidate.name
            if not current.is_file() or candidate.read_bytes() != current.read_bytes():
                PERF_UI[candidate.name] = candidate

def perf_source_manifest():
    files = {}
    for folder, suffixes in (('scripts', {'.py'}), ('config', {'.json'})):
        for item in sorted((SOURCE_ROOT / folder).rglob('*')):
            if item.is_file() and item.suffix in suffixes:
                files[str(item.relative_to(SOURCE_ROOT))] = hashlib.sha256(item.read_bytes()).hexdigest()
    engine = SOURCE_ROOT / 'work/sector-engine/chart-sector'
    files['work/sector-engine/chart-sector'] = hashlib.sha256(engine.read_bytes()).hexdigest()
    for item in sorted(DASH.iterdir()):
        if item.is_file() and item.suffix in ('.js', '.css', '.html') and item.name != 'data.js':
            served = PERF_UI.get(item.name, item)
            files['results/dashboard/' + item.name] = hashlib.sha256(served.read_bytes()).hexdigest()
    return {'sourceRoot': str(SOURCE_ROOT), 'uiOverrides': sorted(PERF_UI), 'files': files,
            'sha256': hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()}

PERF_MANIFEST = perf_source_manifest() if PERF_ONLY else None
# The suite asserts the Toss H4 path with a fixture feed. Force the provider
# choice here so a personal .local.json (e.g. h4Provider=yfinance) cannot make
# the run depend on local settings.
import os
os.environ['CHART_H4_PROVIDER'] = 'toss'
os.environ['CHART_MARKET_PROVIDER'] = 'toss'
import chart_control
import serve_dashboard as production
import time_contract
import toss_market
import toss_catalog
import market_cache
import pattern_service
import monitor_service
import screener_data
import sector_screener
# 고정 복사본이 최상위 scripts만 담은 경우 측정과 무관한 게시 시험의
# ai_research 계약 패키지만 현재 트리에서 읽는다. 탐색 모듈은 반드시 기준본이다.
if PERF_ONLY and not (SOURCE_ROOT / 'scripts/ai_research').is_dir():
    import importlib.util
    package = ROOT / 'scripts/ai_research'
    spec = importlib.util.spec_from_file_location('ai_research', package / '__init__.py',
                                                submodule_search_locations=[str(package)])
    module = importlib.util.module_from_spec(spec)
    sys.modules['ai_research'] = module
    spec.loader.exec_module(module)
import signal_snapshot
if PERF_ONLY:
    toss_market.credentials_path = lambda: None
    import sector_feature
    sector_feature.enabled = lambda: True
    # 가져온 기준 모듈이 기준 밖 scripts를 섞지 않았는지 검증한다.
    for module in (production, screener_data, sector_screener):
        if not Path(module.__file__).resolve().is_relative_to(SOURCE_ROOT / 'scripts'):
            raise RuntimeError('성능 시험의 소스 혼합 금지')
# v2 탐색은 구현 모듈이 있을 때만 시험한다. 기본 경로는 404(구서버)이며,
# explorerScenario가 /api/test/config로 명시적으로 켠 경우에만 아래 라우트가 동작한다.
try:
    import sector_explorer
except ImportError:
    sector_explorer = None
from types import SimpleNamespace
from market_store import MarketStore, revision
PATTERN_STORE = MarketStore(':memory:')
market_cache.enabled = lambda: CONFIG.get("monitor",False)
# 감시 시험에서 공유 캐시가 켜져도 섹터의 저장 일봉 읽기는 실제 DB에 닿지 않는다.
market_cache.read_snapshot = lambda provider, code, tf: None

EPOCH = dt.datetime(2026, 9, 7, 6, tzinfo=dt.timezone.utc)
START = time.monotonic()

def clock():
    base = dt.datetime.fromisoformat(CONFIG['now']) if CONFIG.get('now') else EPOCH
    return (base + dt.timedelta(seconds=time.monotonic()-START)).isoformat()
LOCK = threading.RLock()
GATE = threading.Event()
GATE.set()
PATTERN_GATE=threading.Event()
PATTERN_GATE.set()
SCREENER_GATE=threading.Event()
SCREENER_GATE.set()
SECTOR_GATE=threading.Event()
SECTOR_GATE.set()
EXPLORER_GATE=threading.Event()
EXPLORER_GATE.set()
EXPLORER_PREPARE_GATE=threading.Event()
EXPLORER_PREPARE_GATE.set()
# 자동 갱신 동의는 서버 메모리에만 둔다. 실제 사용자 동의 파일·공급처·서비스는
# 읽거나 쓰지 않으며, 시험 도중 켜고 끈 횟수만 기록한다.
WATCH = {'enabled': False, 'status': 'off', 'total': 13, 'completed': 0,
         'nextCheckAt': None, 'asOf': '2026-09-04', 'reason': None,
         'lastSuccessAt': None}
DEFAULTS = {'blockDelivery': False, 'holdSymbol': None, 'futureVolumeAfter': None,
            'futureVolumeFactor': 1, 'disableStaleGuard': False, 'now': None,
            'sourceThrough':'2026-09-07','priceMode':'candidate','restError':False,
            'calendarError':False,'keepSource':False,'perSymbol':{},'patterns':False,'flags':False,'monitor':False,'triangles':False,'triangleKind':'ascending','triangleDirection':'up','triangleBreakout':True,'asyncPatterns':False,'holdPatterns':False,'patternJobError':False,
            'holdScreener':False,'holdSectorDetail':None,
            'sectorExplorerV2':False,'holdExplorerNode':None,'holdExplorerPrepare':None,
            'explorerNodeError':None,'explorerOverviewError':None}
CONFIG = dict(DEFAULTS)
EVENTS = []

SOURCE = {}


class FixtureDateTime(dt.datetime):
    @classmethod
    def now(cls, tz=None):
        value = cls.fromisoformat(clock())
        return value.astimezone(tz) if tz else value.replace(tzinfo=None)


time_contract.datetime = FixtureDateTime
# 스크리너의 기대일·확정 판정도 고정 시계로 계산한다. 실제 운영 시계가 아니라
# 시험 서버의 합성 저장 일봉에 맞춘 값이다.
screener_data.datetime = FixtureDateTime
sector_screener.datetime = FixtureDateTime
if sector_explorer is not None:
    # v2 탐색의 기대 거래일·확인 시각도 같은 합성 시계로 계산한다.
    sector_explorer.datetime = FixtureDateTime
toss_market.enabled = lambda: True
toss_catalog.resolve = lambda code: code


def provider_get(path, **params):
    if path == '/api/v1/stocks':
        return [{'name': '삼성전자' if params['symbols'].isdigit() else 'Apple'}]
    if not path.startswith('/api/v1/market-calendar/'):
        raise AssertionError('unexpected provider endpoint')
    if CONFIG['calendarError']:
        raise toss_market.TossError('calendar-fixture-error')
    market = path.rsplit('/', 1)[1]
    query = dt.date.fromisoformat(params['date'])
    before, after = query-dt.timedelta(days=1), query+dt.timedelta(days=1)
    while before.weekday()>4: before-=dt.timedelta(days=1)
    while after.weekday()>4: after+=dt.timedelta(days=1)
    def day(value):
        sessions = dict.fromkeys(['preMarket','regularMarket','afterMarket'] if market=='KR'
                                 else ['dayMarket','preMarket','regularMarket','afterMarket'])
        if value.weekday()<5:
            zone = '+09:00' if market=='KR' else '-04:00'
            sessions['regularMarket']={'startTime':f'{value}T09:00:00{zone}','endTime':f'{value}T15:30:00{zone}'}
            sessions['afterMarket']={'startTime':f'{value}T16:00:00{zone}','endTime':f'{value}T20:00:00{zone}'}
        return {'date':str(value),**({'integrated':sessions if value.weekday()<5 else None} if market=='KR' else sessions)}
    return dict(today=day(query),previousBusinessDay=day(before),nextBusinessDay=day(after))


toss_market.CLIENT.get = provider_get


def source_daily(symbol, timezone, force=False):
    with LOCK:
        config = dict(CONFIG)
        ps = config.get('perSymbol', {}).get(symbol, {})
    if 'priceMode' in ps: config['priceMode'] = ps['priceMode']
    if 'restError' in ps: config['restError'] = ps['restError']
    if config['restError']:
        raise toss_market.TossError('source-fixture-error')
    if config['keepSource'] and symbol in SOURCE:
        rows, fetched = SOURCE[symbol]
        return copy.deepcopy(rows), True, fetched
    kr = symbol == '005930.KS'
    base, step = (70000, 40) if kr else (180, .31)
    dates = []
    day = dt.date(2025, 12, 1)
    while day <= dt.date.fromisoformat(config['sourceThrough']):
        if day.weekday() < 5:
            dates.append(day.isoformat())
        day += dt.timedelta(days=1)
    # A weekday market holiday has no session, so a fixture bar there would make
    # the Toss H4 session grid reject the whole frame. Keep real trading days only.
    from time_contract import calendar_days
    market = 'KR' if kr else 'US'
    try:
        sessions = {}
        for name in dates:
            sessions.update(calendar_days(market, name))
        dates = [name for name in dates if sessions.get(name)]
    except Exception:
        # The calendar-error scenario must still exercise the data path; the H4
        # scenario that needs an exact session grid runs with a working calendar.
        pass
    if config['triangles']:
        sys.path.insert(0,str(ROOT/'tests'))
        from triangle_fixture import triangle_rows
        target=triangle_rows(config['triangleKind'],config['triangleDirection'],breakout=config['triangleBreakout'])
        days=dates[-len(target):]
        rows=[dict(t=str(day),open=r['open'],high=r['high'],low=r['low'],close=r['close'],volume=r['volume']) for r,day in zip(target,days)]
        fetched=clock();SOURCE[symbol]=(copy.deepcopy(rows),fetched)
        return rows,False,fetched
    elif config['flags']:
        sys.path.insert(0,str(ROOT/'tests'))
        from flag_fixture import flag_rows
        rows=flag_rows('up' if symbol=='005930.KS' else 'down')
        for r,t in zip(rows,dates[-len(rows):]):r['t']=t;r.pop('time')
        fetched=clock();SOURCE[symbol]=(copy.deepcopy(rows),fetched)
        return rows,False,fetched
    rows = []
    for i, day in enumerate(dates):
        price = round(base + i * step, 2)
        rows.append(dict(t=day, open=price-step, high=price+2*step,
                         low=price-2*step, close=price, volume=(1000+i*17)*(100 if kr else 1)))
    last=rows[-1]
    if config['priceMode']=='candidate':
        last['close'] += 2*step
        last['high'] = last['close']+step
        last['volume'] *= 2
    elif config['priceMode']=='chase':
        last['close'] += 20*step
        last['high'] = last['close']+step
        last['volume'] *= 2
    elif config['priceMode']=='avoid':
        last['close'] -= 30*step
        last['low'] = last['close']-step
    for row in rows:
        if config['futureVolumeAfter'] and row['t'] > config['futureVolumeAfter']:
            row['volume'] *= config['futureVolumeFactor']
    fetched=clock()
    SOURCE[symbol]=(copy.deepcopy(rows),fetched)
    return rows,False,fetched


toss_market.CANDLES.daily = source_daily


def source_minute(symbol, timezone, force=False):
    from time_contract import calendar_days
    daily, cached, fetched = source_daily(symbol, timezone, force)
    market = 'KR' if symbol.endswith('.KS') else 'US'
    step = dt.timedelta(hours=4)
    rows = []
    for row in daily:
        day = dt.date.fromisoformat(row['t']).isoformat()
        intervals = calendar_days(market, day).get(day, ())
        if not intervals:
            continue
        start, end = min(s for s, _ in intervals), max(e for _, e in intervals)
        # The integrated session grid is what the Toss H4 annotator validates.
        while start < end:
            if any(s <= start < e for s, e in intervals):
                rows.append({**row, 't': int(start.timestamp()), 'volume': row['volume'] / 8})
            start += step
    return rows, cached, fetched, revision(rows), {'stop': 'fixture-history'}


toss_market.CANDLES.minute = source_minute


def async_calculation(payload):
    with LOCK:
        EVENTS.append({'kind':'pattern-start','symbol':payload['symbol']})
        held=CONFIG['holdPatterns'];error=CONFIG['patternJobError']
    if held and not PATTERN_GATE.wait(30):
        raise ValueError('fixture-pattern-timeout')
    if error:
        raise ValueError('fixture-pattern-error')
    out=dict(payload)
    out['patternAnalysis']=pattern_service.evaluate(payload,PATTERN_STORE,FixtureDateTime.now(dt.timezone.utc))
    with LOCK:EVENTS.append({'kind':'pattern-done','symbol':payload['symbol']})
    return out


import pattern_async
ASYNC_JOBS=pattern_async.AsyncPatterns(attach_fn=async_calculation,
    context_fn=lambda payload:dict(features=(('patternAnalysis','horizontal'),),shared=True,store=PATTERN_STORE,levels={}),
    clock=lambda:dt.datetime.fromisoformat(clock()).timestamp())
pattern_async.JOBS=ASYNC_JOBS


def async_fixture(payload):
    return ASYNC_JOBS.attach(payload)


def fixture(symbol, force=False):
    result=production.market_lookup(symbol, force=force)
    if CONFIG['asyncPatterns']:
        result['dataRevision']=revision(result['candles'])
        return {**async_fixture(result),'servedAt':clock()}
    if CONFIG['patterns']:
        result['dataRevision'] = revision(result['candles'])
        result['patternAnalysis'] = pattern_service.evaluate(result,PATTERN_STORE,FixtureDateTime.now(dt.timezone.utc))
    if CONFIG['flags']:
        result['dataRevision']=revision(result['candles'])
        result['flagAnalysis']=pattern_service.evaluate(result,PATTERN_STORE,FixtureDateTime.now(dt.timezone.utc),family='flag')
    if CONFIG['triangles']:
        result['dataRevision']=revision(result['candles'])
        result['triangleAnalysis']=pattern_service.evaluate(result,PATTERN_STORE,FixtureDateTime.now(dt.timezone.utc),family='triangle')
    return {**result,'servedAt':clock()}


def basis_daily(payload):
    """?basisFixture=1 에서만 일봉 payload 를 서버 dailyBasisMeta 계약으로 바꾼다.

    실제 앱 코드에는 시험 분기를 넣지 않는다. 일봉 날짜 문자열 봉에만 적용하고,
    분봉(정수 시각) payload 는 그대로 돌려준다. weekly/monthly 하위에는 meta 를
    넣지 않고 state/lines 값도 건드리지 않는다.
    """
    rows = payload.get('candles') or []
    if len(rows) < 2:
        return payload
    last, previous = rows[-1], rows[-2]
    if not isinstance(last.get('time'), str) or not isinstance(previous.get('time'), str):
        return payload
    symbol = str(payload.get('symbol') or '')
    kr = symbol.endswith('.KS') or symbol.endswith('.KQ')
    tz = 'Asia/Seoul' if kr else 'America/New_York'
    payload['source'] = 'yfinance'
    payload['lastConfirmedTime'] = previous['time']
    payload['confirmed'] = False
    payload['marketSession'] = {'state': 'open', 'scope': 'regular',
                                'source': 'exchange-calendar', 'sessionDate': last['time']}
    payload['dailyBasisMeta'] = {
        'version': 1,
        'basisTime': last['time'],
        'previousSessionDate': previous['time'],
        'currency': 'KRW' if kr else 'USD',
        'session': {'calendar': 'regular', 'tz': tz, 'state': 'open',
                    'sessionDate': last['time']},
        'adjustment': {'method': 'adj_close', 'basisFactor': 1, 'actionsSince': []},
        'priceScaleVerified': True,
        'reason': None,
    }
    return payload


def basis_stream_prices(symbol):
    """관찰 SSE 재전송용 경계 가격. 일봉 조회와 같은 원천 행의 확정봉 20봉 고점을 쓴다."""
    rows, _cached, _fetched = source_daily(symbol, 'Asia/Seoul' if symbol.endswith(('.KS', '.KQ'))
                                          else 'America/New_York')
    index = len(rows) - 2
    if index < 19:
        return None
    high = round(max(float(row['high']) for row in rows[index - 19:index + 1]), 6)
    return high, round(high * 1.01, 6)


# 스크리너 UI 전용 합성 저장 일봉. 실제 스크리너 API 계약은
# tests/test_screener_data.py·tests/test_screener_server.py가 별도로 검증한다.
# 여기서는 production screener_data.handle 경로에 같은 저장 프레임만 공급한다.
# 일반 차트 조회가 이 합성 프레임을 덮어쓰지 않도록 remember 연결만 끊는다.
production._remember_screener = lambda payload: payload
SCREENER_BASIS = '2026-09-04'


def _screener_saved_frame(symbol, name):
    """차트 프레임과 같은 state/lines/marks를 가진 yfinance 일봉 사본.

    기준일 뒤 봉·선·마커를 일부러 하나씩 남겨, 검색 결과와 복기 차트가 기준일
    이후 값을 섞지 않는지 확인한다. 09-07은 휴장일이라 확정 판정을 깨뜨리므로
    다음 거래일(09-08) 봉을 미래 값으로 둔다.
    """
    frame = copy.deepcopy(fixture('AAPL'))
    candles = [c for c in frame['candles'] if c['time'] <= SCREENER_BASIS]
    states = frame['state'][:len(candles)]
    base = candles[-1]
    future = copy.deepcopy(base)
    future.update({'time': '2026-09-08', 'open': base['close'], 'high': base['close'] + 1,
                   'low': base['close'] - 1, 'close': base['close'], 'volume': 1000})
    candles.append(future)
    states.append(copy.deepcopy(states[-1]))
    lines = {}
    for key, points in frame['lines'].items():
        kept = [p for p in points if p['time'] <= SCREENER_BASIS]
        if kept:
            kept.append({'time': '2026-09-08', 'value': kept[-1]['value']})
        lines[key] = kept
    marks = {key: [m for m in points if m['time'] <= SCREENER_BASIS]
             for key, points in frame['marks'].items()}
    marks['F'] = marks.get('F', []) + [{'time': '2026-09-08', 'side': 'entry',
                                        'info': '미래 봉 시험 값'}]
    frame.update({'symbol': symbol, 'name': name, 'tf': 'D', 'source': 'yfinance',
                  'candles': candles, 'state': states, 'lines': lines, 'marks': marks,
                  'fetchedAt': clock(), 'stale': False})
    frame.pop('lastError', None)
    return frame


def _basis_index(frame):
    return next((i for i, candle in enumerate(frame['candles'])
                 if candle['time'] == SCREENER_BASIS), -1)


# AAPL은 추세·거래량 조건을 모두 통과하는 확정 프레임이고, MSFT는 확정일 종가가
# 두 이동평균 아래인 불충족 프레임이다. 005930.KS는 저장 일봉 없이 보류로 둔다.
SCREENER_FRAMES = {}
for _symbol, _name in (('AAPL', 'Apple'), ('MSFT', 'Microsoft'),
                       ('AAA', '시험 종목 AAA'), ('BBB', '시험 종목 BBB')):
    SCREENER_FRAMES[_symbol] = _screener_saved_frame(_symbol, _name)
_a = _basis_index(SCREENER_FRAMES['AAPL'])
if _a >= 0:
    SCREENER_FRAMES['AAPL']['candles'][_a]['volume'] = 20000
_m = _basis_index(SCREENER_FRAMES['MSFT'])
if _m >= 0:
    SCREENER_FRAMES['MSFT']['candles'][_m].update(open=100, high=100.5, low=99.5,
                                                 close=100, volume=1200)
# 기준일은 맞지만 가격 또는 거래량이 손상된 저장 자료를 재현한다.
for _symbol in ('AAA', 'BBB'):
    _frame = SCREENER_FRAMES[_symbol]
    _bar = _frame['candles'][_basis_index(_frame)]
    if _symbol == 'AAA':
        _bar['high'] = _bar['low'] / 2
    else:
        _bar['volume'] = 10.5
for _frame in SCREENER_FRAMES.values():
    screener_data.remember(_frame)


def _sector_fixture_window(frame):
    """XNYS 최근 64개 거래일과 복기에서 제외할 다음 거래일 한 봉을 남긴다."""
    dates = set(sector_screener._sessions(SCREENER_BASIS))
    idx = [i for i, candle in enumerate(frame['candles'])
           if candle['time'] in dates or candle['time'] > SCREENER_BASIS]
    candles = [frame['candles'][i] for i in idx]
    keep = {bar['time'] for bar in candles}
    assert len(candles) == 65 and dates <= keep
    frame.update(candles=candles, state=[frame['state'][i] for i in idx],
                 lines={k:[p for p in items if p['time'] in keep] for k,items in frame['lines'].items()},
                 marks={k:[p for p in items if p['time'] in keep] for k,items in frame['marks'].items()})
    return frame


PREPARE_NAMES = {'CLMB': 'Climb Global Solutions', 'ITA': 'iShares U.S. Aerospace & Defense ETF',
                 'IWM': 'iShares Russell 2000 ETF', 'XLK': 'Technology Select Sector SPDR ETF',
                 'XLI': 'Industrial Select Sector SPDR ETF', 'AEHR': 'Aehr Test Systems'}


def prepare_screener_fixture(code):
    """AAA는 재조회하면 정상화되고, BBB는 원천 자료 이상이 계속된다.

    v2 시험에서 명시적으로 받는 ETF도 같은 확정일 창을 쓴다. 준비 응답의 행은
    production screener_data가 검증하므로, 시험 쪽에서 별도 raw 값을 만들지 않는다.
    """
    with LOCK:
        EVENTS.append({'kind': 'screener-prepare', 'symbol': code})
    frame = copy.deepcopy(SCREENER_FRAMES['BBB' if code == 'BBB' else 'AAPL'])
    frame.update({'symbol': code, 'name': PREPARE_NAMES.get(code, SCREENER_FRAMES.get(code, {}).get('name', code)),
                  'fetchedAt': clock(), 'stale': False})
    # HLIO는 비거래일이 섞인 기존 합성 자료, 나머지 섹터·ETF는 섹터 검증까지 통과한다.
    return _sector_fixture_window(frame) if code in ('CLMB', 'TNC', 'ITA', 'IWM', 'XLK', 'XLI', 'AEHR') else frame


def _clear_screener_memory():
    with screener_data._MEMORY_LOCK:
        screener_data._MEMORY.clear()
    with screener_data._PREPARE_LOCK:
        screener_data._LAST_PREPARE.clear()


def _seed_explorer_frame(code, slope, name=None):
    frame = _sector_fixture_window(copy.deepcopy(SCREENER_FRAMES['AAPL']))
    frame.update(symbol=code, name=name or code)
    candles = frame['candles']
    for i, candle in enumerate(candles):
        price = round(100 + i * slope, 4)
        candle.update(open=price, high=price + 1, low=price - 1, close=price)
    for ma, discount in [('sma20', 5), ('sma60', 10)]:
        frame['lines'][ma] = [dict(time=bar['time'], value=bar['close'] - discount) for bar in candles]
    screener_data.remember(frame)


def seed_explorer_fixture(scenario='empty'):
    """v2 브라우저 시험용 저장 일봉만 바꾼다. 원천·개인 저장소에는 닿지 않는다.

    카탈로그·개요·노드 응답은 production sector_explorer.handle이 만들며,
    여기서는 그 입력이 되는 저장 프레임만 비우거나 채운다.
    """
    _clear_screener_memory()
    seeds = {
        'empty': (),
        'ita': (('IWM', .1), ('ITA', .6)),
        # XLK의 등록 AEHR만 준비하고 CLMB는 미준비로 남겨 한 화면에서 두 상태를 본다.
        'xlk': (('XLK', 1.1), ('AEHR', .8)),
        'clmb': (('CLMB', .7),),
        'full': (('IWM', .1), ('XLK', 1.1), ('XLI', .4), ('AEHR', .8)),
    }
    if PERF_ONLY and scenario == 'perf':
        import sector_catalog
        codes = sector_catalog.watch_symbols()
        seeds['perf'] = tuple((code, 1.1 if code == 'XLK' else .1) for code in codes) + (('AEHR', .8), ('CLMB', .7))
    if scenario not in seeds:
        raise ValueError('unknown-explorer-scenario')
    for code, slope in seeds[scenario]:
        _seed_explorer_frame(code, slope, PREPARE_NAMES.get(code, code))
    return {'scenario': scenario, 'basis': SCREENER_BASIS,
            'frames': [code for code, _ in seeds[scenario]],
            'engineInstalled': sector_screener.ENGINE.is_file(),
            'v2Module': sector_explorer is not None}


def seed_sector_fixture():
    """실제 XNYS 거래일에 정렬한 브라우저 시험 자료. 원천 시세나 개인 저장소는 읽지 않는다."""
    for code, slope in [('IWM', .1), ('XLK', 1.1), ('XLI', .4), ('AEHR', .8)]:
        _seed_explorer_frame(code, slope, PREPARE_NAMES.get(code, code))
    return {'basis':SCREENER_BASIS,'engineInstalled':sector_screener.ENGINE.is_file()}


def screener_summary():
    out = {}
    for symbol, frame in SCREENER_FRAMES.items():
        candles = frame['candles']
        basis = next((c for c in candles if c['time'] == SCREENER_BASIS), None)
        out[symbol] = {
            'last': candles[-1]['time'],
            'basisClose': basis['close'] if basis else None,
            'future': [c['time'] for c in candles if c['time'] > SCREENER_BASIS],
        }
    return out


class FixtureCandles:
    def daily(self,code,tz,force=False,reconcile_after=None,audit=False):
        rows,cached,fetched=source_daily(code,tz,force)
        return rows,cached,fetched,revision(rows)
    def needs_audit(self,code,tz,reconcile_after=None):
        return False

class FixtureMinutes(SimpleNamespace):
    def needs_audit(self,code,tz):
        return False
    def minute(self,code,tz,force=False,yield_check=None,audit=False):
        return source_minute(code,tz,force)

class FixtureCache:
    store=PATTERN_STORE
    candles=FixtureCandles()
    lock=LOCK
    minutes=FixtureMinutes(minute=source_minute)
    def lookup(self,provider,code,tf,fn,force=False,background=False,prefer_stale=False):
        result=fn(force);return {**result,'stale':False,'cacheHit':False,'cacheAge':0}

market_cache.services=lambda:FixtureCache()
pattern_service.enabled=lambda:CONFIG['patterns']
pattern_service.flags_enabled=lambda:CONFIG['flags']
pattern_service.triangles_enabled=lambda:CONFIG['triangles']
monitor_service.enabled=lambda:CONFIG['monitor']

def monitor_collect(code,**kwargs):
    with LOCK:EVENTS.append({'kind':'monitor-collect','symbol':code})
    return fixture(code,force=kwargs.get('force',False))

MONITOR=monitor_service.MonitorService(PATTERN_STORE,monitor_collect,lambda code,now:time_contract.market_session(code,now.isoformat()),lambda:dt.datetime.fromisoformat(clock()).timestamp())
monitor_service.services=lambda:MONITOR

EARLY = """<script>
window.__jsErrors=[];window.__jsRejections=[];
{const original=window.fetch;window.fetch=function(url,options){if(String(url)==='/api/control/poll')window.__controlTab=JSON.parse(options.body).tab;return original.apply(this,arguments);};}
addEventListener('error',e=>window.__jsErrors.push(String(e.message)));
addEventListener('unhandledrejection',e=>window.__jsRejections.push(String(e.reason)));
{const RealDate=Date;let start=RealDate.now(),epoch=RealDate.parse('__CLOCK__');
window.__setClock=iso=>{epoch=RealDate.parse(iso);start=RealDate.now();};
window.Date=class extends RealDate {constructor(...a){super(...(a.length?a:[epoch+RealDate.now()-start]));} static now(){return epoch+RealDate.now()-start;}};}
</script>"""

# 이 쿼리에서만 고정 시계와 결정적 EventSource를 주입한다. 실제 앱에는 시험 분기를 두지 않는다.
LIVE_EARLY = """<script>
{
 const RealDate=Date, epoch=RealDate.parse('2026-09-07T06:00:00Z');let now=epoch;
 window.Date=class extends RealDate {constructor(...a){super(...(a.length?a:[now]));}static now(){return now;}};
 const original=window.fetch;
 const basis=new URL(location.href).searchParams.get('basisFixture')==='1';
 window.fetch=function(input,options){const u=new URL(String(input),location.href);
   if(['/api/market-provider','/api/lookup','/api/intraday'].includes(u.pathname)){
     u.searchParams.set('liveFixture','1');
     if(basis)u.searchParams.set('basisFixture','1');
     return original.call(this,u.href,options);
   }
   return original.call(this,input,options);
 };
 const streams=[];
 window.__liveFixture={streams,setAge:age=>{now=epoch+age;},
   step:()=>{const stream=streams.filter(s=>!s.closed).at(-1);if(!stream?.messages.length)return false;
     const data=stream.messages.shift();stream.onmessage?.({data:JSON.stringify(data)});return data.kind;}};
 window.EventSource=class {
   constructor(url){this.closed=false;this.messages=[];streams.push(this);
     const u=new URL(url,location.href);u.searchParams.set('liveFixture','1');
     if(basis)u.searchParams.set('basisFixture','1');
     original(u.href).then(r=>{if(r.headers.get('content-type')!=='text/event-stream')throw Error('시험 체결 응답 형식 오류');return r.text();})
       .then(text=>{this.messages=text.split('\\n').filter(line=>line.startsWith('data: ')).map(line=>JSON.parse(line.slice(6)));})
       .catch(error=>{window.__jsErrors.push(String(error));this.onerror?.();});
   }
   close(){this.closed=true;}
 };
}
</script>"""

def watch_payload():
    """앱이 읽는 표준 동의 상태. 설정 파일이 아니라 이 프로세스의 메모리다."""
    return {key: WATCH[key] for key in
            ('enabled', 'status', 'total', 'completed', 'nextCheckAt', 'asOf',
             'reason', 'lastSuccessAt')}


def set_watch_enabled(value):
    WATCH['enabled'] = bool(value)
    WATCH['status'] = 'waiting' if value else 'off'
    WATCH['nextCheckAt'] = clock() if value else None
    WATCH['reason'] = None
    return watch_payload()


EXPLORER_API = ('/api/sector-explorer/v2/catalog', '/api/sector-explorer/v2/overview',
                '/api/sector-explorer/v2/node')


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass  # No URLs, headers, local configuration or request bodies in logs.

    def send(self, status, raw, kind='application/json'):
        self.send_response(status)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(raw)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        try:
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def reply(self, obj, status=200):
        self.send(status, json.dumps(obj, ensure_ascii=False).encode())

    def _send_json(self, status, payload, headers=()):
        """production screener_data.handle이 쓰는 응답 경계와 같은 형태."""
        return self._send_json_bytes(status, json.dumps(payload, ensure_ascii=False).encode(), headers)

    def _send_json_bytes(self, status, raw, headers=()):
        # 표·가격·응답 상태는 브라우저에서 검증한다. 서버 계측으로 JSON을 다시 읽지 않는다.
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(raw)))
        for key, value in headers:
            self.send_header(key, value)
        self.end_headers()
        try:
            if getattr(self, 'held_prepare', None):
                # 정상 응답의 헤더와 첫 바이트는 보내고 본문을 멈춘다. 공급처 작업은 이미 끝났다.
                self.wfile.write(raw[:1])
                self.wfile.flush()
                with LOCK:
                    EVENTS.append({'kind':'explorer-prepare-hold','symbol':self.held_prepare,'headersSent':True})
                EXPLORER_PREPARE_GATE.wait(20)
                raw = raw[1:]
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass
        return True

    def do_POST(self):
        self.route()

    def do_PUT(self):
        self.route()

    def do_GET(self):
        self.route()

    def route(self):
        u = urlparse(self.path)
        p = u.path
        if p == '/api/control/poll' and CONFIG['blockDelivery']:
            self.rfile.read(int(self.headers.get('Content-Length', 0)))
            self.reply({'command': None})
            return
        if pattern_async.handle(self):
            return
        if monitor_service.handle(self):
            return
        # 실제 게시·판독 계약을 사용하되 이 시험 프로세스의 메모리에만 보관한다.
        if p == '/api/signal-snapshot':
            if self.command == 'POST':
                return signal_snapshot.handle_post(self)
            if self.command == 'GET':
                return signal_snapshot.handle_get(self, parse_qs(u.query))
            return self.reply({'error': 'method-not-allowed'}, 405)
        if p=='/api/market-context':
            # 실제 공급처를 부르지 않는 고정 응답: 화면이 요청하는 부가 경로를 모두 대체한다.
            return self.reply({'ok':True,'data':{'source':'yfinance','symbol':'^VIX','market':'US',
                'available':True,'applicable':True,'value':17.4,'previousClose':17.1,'changePercent':1.75,
                'level':'normal','asOf':'2026-09-07','fetchedAt':'2026-09-07T12:00:00+00:00','stale':False}})
        if p=='/api/analysis-session':
            from analysis_jobs import SESSION_TOKEN
            return self.reply({'sessionToken':SESSION_TOKEN})
        if p.startswith('/api/sector-watch/'):
            status = p.endswith('/status') and self.command == 'GET' and not u.query
            settings = p.endswith('/settings') and self.command == 'POST' and not u.query
            if not (status or settings):
                return self.reply({'error':'method-not-allowed','kind':'method-not-allowed'},405)
            if not CONFIG['sectorExplorerV2']:
                return self.reply({'error':'no-fixture','kind':'old-server'},404)
            if status:
                with LOCK:
                    EVENTS.append({'kind':'watch-status','method':self.command})
                return self.reply(watch_payload())
            # 명시적 동의만 받는다. 잘못된 헤더·본문은 production 계약과 같은 코드로 거절한다.
            if self.headers.get_all('X-Chart-Sector-Watch') != ['1']:
                return self.reply({'error':'explicit-setting-required',
                                   'kind':'explicit-setting-required'},403)
            if self.headers.get_content_type() != 'application/json':
                return self.reply({'error':'json-required','kind':'json-required'},415)
            lengths = self.headers.get_all('Content-Length') or []
            if (self.headers.get('Transfer-Encoding') or len(lengths) != 1
                    or not lengths[0].isdigit() or not 0 < int(lengths[0]) <= 64):
                return self.reply({'error':'invalid-body-length',
                                   'kind':'invalid-body-length'},400)
            try:
                value = json.loads(self.rfile.read(int(lengths[0])))
            except (ValueError, UnicodeError):
                return self.reply({'error':'invalid-json','kind':'invalid-json'},400)
            if (not isinstance(value, dict) or set(value) != {'enabled'}
                    or type(value['enabled']) is not bool):
                return self.reply({'error':'enabled-boolean-required',
                                   'kind':'enabled-boolean-required'},400)
            with LOCK:
                EVENTS.append({'kind':'watch-settings','method':self.command,
                               'enabled':value['enabled']})
                payload = set_watch_enabled(value['enabled'])
            return self.reply(payload)
        if p.startswith('/api/sector-explorer/v2/'):
            with LOCK:
                EVENTS.append({'kind':'explorer-api','path':p,'method':self.command,
                               'query':u.query})
                enabled = CONFIG['sectorExplorerV2']
            if not enabled:
                # 기본값은 구서버다. 화면은 이 404를 기존 진입점 안내로만 쓴다.
                with LOCK:
                    EVENTS.append({'kind':'explorer-404','path':p})
                return self.reply({'error':'no-fixture','kind':'old-server'},404)
            if p not in EXPLORER_API:
                return self.reply({'error':'not-found','kind':'not-found'},404)
            if self.command != 'GET':
                return self.reply({'error':'method-not-allowed',
                                   'kind':'method-not-allowed'},405)
            if sector_explorer is None:
                return self.reply({'error':'explorer-module-unavailable',
                                   'kind':'explorer-module-unavailable'},503)
            if p.endswith('/overview'):
                with LOCK:
                    overview_error = CONFIG['explorerOverviewError']
                    CONFIG['explorerOverviewError'] = None
                if overview_error:
                    status = int(overview_error)
                    headers = [('Retry-After','3')] if status == 429 else []
                    return self._send_json(status, {'error':'fixture-overview-error',
                                                    'kind':'fixture-overview-error'}, headers)
            if p.endswith('/node'):
                query = parse_qs(u.query)
                node_id = query.get('id', [None])[0]
                page = query.get('page', ['0'])[0]
                with LOCK:
                    EVENTS.append({'kind':'explorer-node','id':node_id,
                                   'page':page,'method':self.command})
                    node_error = CONFIG['explorerNodeError']
                    if node_error and node_error.get('id') == node_id:
                        CONFIG['explorerNodeError'] = None
                        status = int(node_error.get('status', 503))
                        return self._send_json(status, {'error':'fixture-node-error',
                                                        'kind':'fixture-node-error'})
                    hold = node_id is not None and node_id == CONFIG['holdExplorerNode']
                    if hold:
                        EVENTS.append({'kind':'explorer-hold','id':node_id})
                if hold and not EXPLORER_GATE.wait(20):
                    return self.reply({'error':'gate timeout'},504)
            # 응답 본문·수치·행은 production 핸들러가 저장 프레임에서 만든다.
            sector_explorer.handle(self, lambda tf:'yfinance')
            return
        if p == '/api/sector-screener':
            code = parse_qs(u.query).get('sector',[None])[0]
            with LOCK:
                EVENTS.append({'kind':'sector-read','sector':code, 'method':self.command})
                hold = code is not None and code == CONFIG['holdSectorDetail']
                if hold:
                    EVENTS.append({'kind':'sector-hold','sector':code})
            if hold and not SECTOR_GATE.wait(15):
                return self.reply({'error':'gate timeout'},504)
            sector_screener.handle(self, lambda tf:'yfinance')
            return
        if p in ('/api/screener/frames','/api/screener/prepare'):
            # production handle을 그대로 사용하되, 시험용 합성 저장 프레임만 공급한다.
            # 실제 공급처 수집·캐시·날짜 계산 계약은 Python 테스트가 담당한다.
            if p.endswith('/frames'):
                codes = parse_qs(u.query).get('codes',[''])[0].split(',')
                with LOCK:
                    EVENTS.append({'kind':'screener-frames','codes':codes,'method':self.command})
                if CONFIG['holdScreener']:
                    with LOCK:
                        EVENTS.append({'kind':'screener-hold','codes':codes})
                    if not SCREENER_GATE.wait(15):
                        return self.reply({'error':'gate timeout'},504)
            else:
                # 본문을 미리 읽어 특정 ETF의 준비 응답만 늦춘다. 읽은 본문은
                # production 핸들러가 같은 Content-Length로 다시 소비한다.
                with LOCK:
                    held = CONFIG['holdExplorerPrepare']
                lengths = self.headers.get_all('Content-Length') or []
                if held and len(lengths) == 1 and lengths[0].isdigit():
                    raw = self.rfile.read(int(lengths[0]))
                    symbol = None
                    try:
                        symbol = json.loads(raw).get('symbol')
                    except (ValueError, UnicodeError, AttributeError):
                        pass
                    saved_rfile = self.rfile
                    self.rfile = io.BytesIO(raw)
                    self.held_prepare = symbol if symbol == held else None
                    try:
                        screener_data.handle(self, lambda tf:'yfinance', prepare_screener_fixture)
                    finally:
                        self.held_prepare = None
                        self.rfile = saved_rfile
                    return
            screener_data.handle(self, lambda tf:'yfinance', prepare_screener_fixture)
            return
        if chart_control.handle(self):
            return
        if p.startswith('/api/test/'):
            if self.headers.get('Host') != f'127.0.0.1:{self.server.server_port}':
                return self.reply({'error':'loopback required'}, 403)
            if p == '/api/test/config' and self.command == 'POST':
                body = json.loads(self.rfile.read(int(self.headers.get('Content-Length', 0))))
                with LOCK:
                    if body.get('reset'):
                        MONITOR.control('pause')
                        MONITOR.configure([],MONITOR.state['configRevision'])
                        MONITOR.state['migrations']=[]
                        with PATTERN_STORE.lock, PATTERN_STORE.db:
                            for table in ('pattern_results','pattern_events','pattern_snapshots'):
                                PATTERN_STORE.db.execute('DELETE FROM '+table)
                        EVENTS.clear()
                        signal_snapshot.STORE.clear()
                        CONFIG.update(DEFAULTS)
                        SOURCE.clear()
                        GATE.set()
                        PATTERN_GATE.set()
                        SCREENER_GATE.set()
                        SECTOR_GATE.set()
                        EXPLORER_GATE.set()
                        EXPLORER_PREPARE_GATE.set()
                        WATCH.update(enabled=False, status='off', total=13, completed=0,
                                     nextCheckAt=None, asOf=SCREENER_BASIS, reason=None,
                                     lastSuccessAt=None)
                    CONFIG.update({k:v for k,v in body.items() if k in CONFIG})
                    time_contract._CALENDAR_CACHE.clear()
                    if body.get('holdExplorerNode'):
                        EXPLORER_GATE.clear()
                    if body.get('releaseExplorerNode'):
                        CONFIG['holdExplorerNode']=None
                        EXPLORER_GATE.set()
                    if body.get('holdExplorerPrepare'):
                        EXPLORER_PREPARE_GATE.clear()
                    if body.get('releaseExplorerPrepare'):
                        CONFIG['holdExplorerPrepare']=None
                        EXPLORER_PREPARE_GATE.set()
                    if body.get('holdSectorDetail'):
                        SECTOR_GATE.clear()
                    if body.get('releaseSectorDetail'):
                        CONFIG['holdSectorDetail']=None
                        SECTOR_GATE.set()
                    if body.get('holdSymbol'):
                        GATE.clear()
                    if body.get('holdPatterns'):
                        PATTERN_GATE.clear()
                    if body.get('releasePatterns'):
                        CONFIG['holdPatterns']=False
                        PATTERN_GATE.set()
                    if body.get('holdScreener'):
                        SCREENER_GATE.clear()
                    if body.get('releaseScreener'):
                        CONFIG['holdScreener']=False
                        SCREENER_GATE.set()
                    if body.get('release'):
                        CONFIG['holdSymbol'] = None
                        GATE.set()
                if CONFIG['monitor']:MONITOR.start_worker()
                return self.reply(dict(CONFIG))
            if p == '/api/test/perf-source' and PERF_ONLY:
                return self.reply(PERF_MANIFEST)
            if p == '/api/test/state':
                with LOCK:
                    return self.reply({'events': list(EVENTS), 'config': dict(CONFIG), 'clock':clock()})
            if p == '/api/test/explorer' and self.command == 'POST':
                body = json.loads(self.rfile.read(int(self.headers.get('Content-Length', 0))))
                try:
                    return self.reply(seed_explorer_fixture(body.get('scenario','empty')))
                except (ValueError, TypeError):
                    return self.reply({'error':'unknown-explorer-scenario',
                                       'kind':'unknown-explorer-scenario'},400)
            if p == '/api/test/sector-screener' and self.command == 'POST':
                return self.reply(seed_sector_fixture())
            if p == '/api/test/screener':
                return self.reply({'basis':SCREENER_BASIS, 'frames':screener_summary(),
                                   'holding':bool(CONFIG['holdScreener'])})
            if p == '/api/test/fixtures':
                return self.reply({s:fixture(s) for s in ('005930.KS','AAPL')})
            return self.reply({'error':'unknown test endpoint'}, 404)
        if p.startswith('/api/snapshots/'):
            snap = PATTERN_STORE.pattern_snapshot(p.rsplit('/',1)[1])
            return self.reply(snap or {'kind':'snapshot-not-found'},200 if snap else 404)
        if p.startswith('/api/events/'):
            event = PATTERN_STORE.pattern_event(p.rsplit('/',1)[1])
            return self.reply(event or {'kind':'event-not-found'},200 if event else 404)
        if p == '/api/events':
            query = parse_qs(u.query)
            events = PATTERN_STORE.pattern_events(query.get('symbol',[None])[0],int(query.get('cursor',['0'])[0]),with_symbol=True)
            visible=pattern_service.visible_events(PATTERN_STORE,events)
            return self.reply({'events':visible,'nextCursor':events[-1]['cursor'] if events else 0})
        if p == '/api/patterns':
            symbol = parse_qs(u.query).get('symbol',['005930.KS'])[0]
            family=parse_qs(u.query).get('kind',['horizontal'])[0]
            return self.reply(pattern_service.project(PATTERN_STORE.pattern_result(pattern_service.result_key(symbol,{},family))))
        live_fixture = parse_qs(u.query).get('liveFixture') == ['1']
        basis_fixture = parse_qs(u.query).get('basisFixture') == ['1']
        if p == '/api/toss/stream' and live_fixture:
            symbol = parse_qs(u.query).get('code', [''])[0]
            base = 100 if symbol == '005930.KS' else 200
            stamp = '2026-09-07T06:00:00Z'
            messages = [dict(kind='quote',price=base+4,timestamp=stamp),
                        dict(kind='trade',cached=True,price=base+5,timestamp=stamp),
                        dict(kind='status',state='subscribed'),
                        dict(kind='trade',price=base+2,timestamp=stamp)]
            if basis_fixture:
                prices = basis_stream_prices(symbol)
                if prices:
                    high, above = prices
                    # 고점과 같음 → 고점 위. 기존 4개 메시지 순서는 그대로 유지한다.
                    messages += [dict(kind='trade',price=high,timestamp=stamp),
                                 dict(kind='trade',price=above,timestamp=stamp)]
            with LOCK: EVENTS.append({'kind':'stream','symbol':symbol})
            raw = ''.join('data: '+json.dumps(message)+'\n\n' for message in messages)
            return self.send(200,raw.encode(),'text/event-stream')
        if p in ('/api/lookup','/api/intraday'):
            symbol = parse_qs(u.query).get('code', [''])[0]
            if symbol not in ('005930.KS','AAPL'):
                return self.reply({'error':'no fixture', 'kind':'nodata'}, 404)
            with LOCK:
                EVENTS.append({'kind':'received', 'symbol':symbol})
                hold = symbol == CONFIG['holdSymbol']
            if hold and not GATE.wait(18):
                return self.reply({'error':'gate timeout'}, 504)
            try:
                force = parse_qs(u.query).get('force') == ['1']
                tf = parse_qs(u.query).get('tf', ['H4'])[0]
                payload = production.market_intraday(symbol, tf, force=force) if p == '/api/intraday' else fixture(symbol, force=force)
            except toss_market.TossError:
                return self.reply({'error':'fixture source request failed','kind':'provider'},503)
            if live_fixture:
                # 실제 lookup 계산은 유지하고 가격 표시 계약만 별도 합성 원천으로 고정한다.
                base = 100 if symbol == '005930.KS' else 200
                payload['source'] = 'yfinance'
                payload['lastConfirmedTime'] = payload['candles'][-2]['time']
                for row, price in zip(payload['candles'][-3:], [base-2,base,base+3]):
                    row['close'] = price
                for frame in [payload.get('weekly'),payload.get('monthly')]:
                    if frame: frame['source'] = 'yfinance'
            if basis_fixture:
                # 일봉 날짜 봉일 때만 적용된다. 분봉 payload 는 그대로 둔다.
                payload = basis_daily(payload)
            self.reply(payload)
            with LOCK:
                EVENTS.append({'kind':'delivered', 'symbol':symbol})
            return
        if p == '/api/market-provider':
            return self.reply({'provider':'toss','realtime':True,'realtimeScope':'all'} if live_fixture else {'provider':'yfinance', 'realtime':False})
        if p == '/api/search':
            items = json.loads((Path(__file__).parent/'fixtures'/'search.json').read_text())
            query = parse_qs(u.query).get('q', [''])[0].casefold()
            return self.reply({'results':[item for item in items if query in item['symbol'].casefold() or query in item['name'].casefold()]})
        if p in ('/api/universe','/api/health'):
            return self.send(200, (Path(__file__).parent/'fixtures'/f'{p.rsplit("/",1)[1]}.json').read_bytes())
        if p == '/api/related':
            return self.reply({'related':[]})
        if p.startswith('/api/'):
            return self.reply({'error':'no fixture', 'kind':'nodata'}, 404)
        target = (DASH / unquote(p).lstrip('/')).resolve() if p != '/' else DASH/'chart-first.html'
        if not target.is_relative_to(DASH) or not target.is_file():
            return self.reply({'error':'not found'}, 404)
        raw = PERF_UI.get(target.name, target).read_bytes() if target.parent == DASH else target.read_bytes()
        if target.name == 'chart-first.html':
            text = raw.decode().replace('<head>', '<head>'+EARLY.replace('__CLOCK__', clock()), 1)
            if PERF_ONLY:
                text = text.replace('</head>', '''<script>
window.CHART_RESEARCH_URL=location.origin+'/api/research';
{const original=window.fetch;window.fetch=function(input,options){
const u=new URL(typeof input==='string'?input:input.url,location.href);
if(u.origin!==location.origin)return Promise.reject(Error('성능 시험의 외부·사용자 서버 접근 금지'));
return original.apply(this,arguments);};}
</script></head>''', 1)
            if parse_qs(u.query).get('liveFixture') == ['1']:
                text = text.replace('</head>', LIVE_EARLY+'</head>', 1)
            if CONFIG['disableStaleGuard']:
                text = text.replace('if (mySeq !== reqSeq) { result = {ok:false, cancelled:true}; }', 'if (false) { result = {ok:false, cancelled:true}; }')
            raw = text.encode()
        self.send(200, raw, mimetypes.guess_type(target.name)[0] or 'application/octet-stream')

if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--port', type=int, default=9444)
    args = parser.parse_args()
    server = ThreadingHTTPServer(('127.0.0.1', args.port), Handler)
    print(f'fixture server ready port={server.server_port}; production chart_control mailbox', flush=True)
    try:
        server.serve_forever()
    finally:
        GATE.set()
        server.server_close()
