#!/usr/bin/env python3
"""미국 섹터 탐색 읽기 경로의 합성 성능·동등성 측정기.

목적
- `sector_explorer.handle`의 실제 읽기 경로를 로컬 루프백 HTTP로
  왕복해 카탈로그, 13 ETF 개요, XLK node 응답 시간을 잰다.
- 저장 입력은 shared=1(임시 SQLite의 실제 MarketStore)와 shared=0(비공유
  `screener_data.remember` 메모리) 두 가지를 모두 지원한다.
- 15개 종목(IWM+광역 11+ITA+XLK 등록 2)에 같은 결정적 400개 XNYS 연속
  일봉과 대표 state/lines/marks를 넣는다. 합성 clock은 고정한다.
- cold(프로세스에서 그 엔드포인트의 첫 응답)와 warm(같은 프로세스의 반복)
  을 분리한다. 전체 정규 JSON과 실제 전송 본문의 SHA-256을 측정 시간 밖에서 계산한다.

안전 경계
- `--root`로 지정한 구현의 `scripts/`와 `config/`만 읽는다. 설치본, 사용자
  캐시, `.local.json`, 계좌, 외부 공급처는 읽지 않는다.
- 자식 프로세스는 HOME/TMP/XDG를 임시 폴더로, `TOSS_CREDENTIALS_FILE`을
  없는 경로로 바꾼다. `CHART_*`는 측정에 필요한 값만 명시한다.
- 소켓은 127.0.0.1 루프백 서버 하나뿐이다. 고정 외부 URL이나 수집 호출은 없다.
- 엔진은 대상 구현의 로컬 `work/sector-engine/chart-sector`를 쓰고, 사본에
  없으면 이 개발 프로젝트의 같은 로컬 바이너리를 쓴다. 설치·빌드는 하지 않는다.
- 임시 SQLite와 임시 폴더는 기본적으로 측정 뒤 지운다.

사용 예
  .venv/bin/python -B tools/bench-sector-explorer.py \\
      --root "$BEFORE_ROOT" \\
      --storage both --cases full,empty --repeats 30 --passes 1 \\
      --json-out /tmp/sector-speed-before.json

  .venv/bin/python -B tools/bench-sector-explorer.py --root . ...  # 새 버전
"""
from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import math
import os
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import traceback
from datetime import date, datetime, timedelta
from pathlib import Path

SCHEMA = 'sector-explorer-bench-v1'
FIXTURE_SCHEMA = 'sector-speed-fixture-v1'
DEFAULT_CLOCK = '2026-12-03T23:00:00+00:00'
BENCH_MARKER = 'BENCH_JSON '
SUMMARY_MARKER = 'BENCH_SUMMARY '

# IWM(기준) + 광역 ETF 11 + ITA(업종 ETF) + XLK 등록 2 = 15 종목.
CODES = (
    'IWM', 'XLK', 'XLF', 'XLV', 'XLY', 'XLP', 'XLE', 'XLI', 'XLB',
    'XLRE', 'XLU', 'XLC', 'ITA', 'AEHR', 'CLMB',
)
ETF_CODES = CODES[:13]
XLK_ASSETS = ('AEHR', 'CLMB')
BARS = 400

class BenchError(RuntimeError):
    pass


# ---------------------------------------------------------------------------
# 공통 유틸


def _percentile(values, percent):
    if not values:
        return None
    ordered = sorted(values)
    rank = max(0, int(math.ceil(percent / 100.0 * len(ordered))) - 1)
    return ordered[min(rank, len(ordered) - 1)]


def _sha256_file(path):
    digest = hashlib.sha256()
    with Path(path).open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def _display_path(value):
    try:
        return str(Path(value).resolve())
    except OSError:
        return str(value)


def _parse_marker(stdout, marker=BENCH_MARKER):
    found = None
    for line in (stdout or '').splitlines():
        if line.startswith(marker):
            try:
                found = json.loads(line[len(marker):])
            except ValueError:
                continue
    return found


def _tail(text, limit=4000):
    text = text or ''
    return text[-limit:]


def _loadavg():
    try:
        one, five, fifteen = os.getloadavg()
        return {'one': round(one, 2), 'five': round(five, 2),
                'fifteen': round(fifteen, 2), 'cpus': os.cpu_count()}
    except (AttributeError, OSError):
        return {'one': None, 'five': None, 'fifteen': None, 'cpus': os.cpu_count()}


def _prepare_temp(path):
    path = Path(path)
    for name in ('home', 'tmp', 'xdg-cache', 'xdg-config', 'xdg-data'):
        (path / name).mkdir(parents=True, exist_ok=True)
    return path


def _child_env(temp_dir, storage):
    """개인 설정·캐시·프록시를 상속하지 않는 자식 환경."""
    temp_dir = Path(temp_dir).resolve()
    env = {
        'PATH': os.environ.get('PATH', '/usr/local/bin:/usr/bin:/bin'),
        'LANG': 'C.UTF-8',
        'LC_ALL': 'C.UTF-8',
        'TZ': 'UTC',
        'HOME': str(temp_dir / 'home'),
        'TMPDIR': str(temp_dir / 'tmp'),
        'XDG_CACHE_HOME': str(temp_dir / 'xdg-cache'),
        'XDG_CONFIG_HOME': str(temp_dir / 'xdg-config'),
        'XDG_DATA_HOME': str(temp_dir / 'xdg-data'),
        'PYTHONNOUSERSITE': '1',
        'PYTHONDONTWRITEBYTECODE': '1',
        'PYTHONHASHSEED': '0',
        # toss_market.credentials_path()가 .local.json을 읽지 않게 한다.
        'TOSS_CREDENTIALS_FILE': str(temp_dir / 'no-toss-credentials'),
        'CHART_SECTOR_EXPLORER_V2': '1',
        'CHART_SHARED_CACHE': '1' if storage == 'shared' else '0',
        'CHART_MARKET_PROVIDER': 'yfinance',
        'CHART_H4_PROVIDER': 'yfinance',
        'NO_PROXY': '*',
        'no_proxy': '*',
    }
    return env


def _run_process(argv, cwd, env, timeout):
    return subprocess.run(
        argv, cwd=str(cwd), env=env, text=True, capture_output=True,
        timeout=timeout, check=False,
    )


# ---------------------------------------------------------------------------
# 대상 루트·엔진 확인


def _validate_root(root):
    root = Path(root).resolve()
    required = (
        root / 'scripts' / 'sector_explorer.py',
        root / 'scripts' / 'sector_screener.py',
        root / 'scripts' / 'sector_catalog.py',
        root / 'scripts' / 'screener_data.py',
        root / 'config' / 'sector-catalog-v2.json',
    )
    missing = [str(item) for item in required if not item.is_file()]
    if missing:
        raise BenchError('대상 구현 파일이 없습니다: ' + ', '.join(missing))
    return root


def _resolve_engine(root, script_root, override=None):
    """대상 사본의 로컬 엔진을 우선하고, 없으면 개발본의 같은 바이너리를 쓴다."""
    candidates = []
    if override:
        candidates.append(Path(override).expanduser())
    candidates.extend((
        Path(root) / 'work' / 'sector-engine' / 'chart-sector',
        Path(script_root) / 'work' / 'sector-engine' / 'chart-sector',
    ))
    for candidate in candidates:
        if candidate.is_file():
            if not os.access(candidate, os.X_OK):
                raise BenchError(f'엔진 실행 권한이 없습니다: {candidate}')
            return candidate
    raise BenchError(
        '로컬 엔진 chart-sector를 찾지 못했습니다. '
        '--engine으로 실행 파일을 지정하세요(설치·빌드는 하지 않습니다).'
    )


# ---------------------------------------------------------------------------
# 고정 합성 자료


def _seed_for(code):
    return sum((index + 1) * ord(char) for index, char in enumerate(code))


def _make_frame(code, sessions, as_of, fetched_at):
    """같은 입력이면 언제나 같은 400봉 frame. production store 형식만 쓴다."""
    seed = _seed_for(code)
    candles = []
    states = []
    sma20 = []
    sma60 = []
    marks = {key: [] for key in ('A', 'B', 'C', 'F')}
    closes = []
    for index, day in enumerate(sessions):
        base = 100.0 + (seed % 97) + index * 0.03
        close = round(base + 2.0 * math.sin(index / 11.0 + seed % 13), 4)
        open_ = round(close - 0.6 + 0.4 * math.sin(index / 5.0 + seed % 7), 4)
        high = round(max(open_, close) + 0.8 + 0.3 * math.sin(index / 3.0 + seed % 5), 4)
        low = round(min(open_, close) - 0.7 - 0.2 * math.cos(index / 4.0 + seed % 3), 4)
        volume = 1000 + (index * 37 + seed) % 500
        closes.append(close)
        candles.append(dict(time=day, open=open_, high=high, low=low, close=close,
                            volume=volume))
        states.append(dict(
            time=day,
            rsi14=round(50.0 + 10.0 * math.sin(index / 9.0), 2),
            atr14=round(2.0 + 0.5 * math.cos(index / 7.0), 2),
            vol_ratio=round(1.0 + 0.2 * math.sin(index / 5.0), 3),
            don_hi=round(high + 0.1, 2),
            don_lo=round(low - 0.1, 2),
            sigA='none', sigB='none', sigC='none', sigF='none',
        ))
        if index >= 19:
            sma20.append(dict(time=day, value=round(sum(closes[-20:]) / 20.0, 4)))
        if index >= 59:
            sma60.append(dict(time=day, value=round(sum(closes[-60:]) / 60.0, 4)))
        if index % 40 == 10:
            marks['A'].append(dict(time=day, side='entry', info='bench'))
        if index % 40 == 30:
            marks['A'].append(dict(time=day, side='exit', info='bench'))
        if index % 50 == 20:
            marks['B'].append(dict(time=day, side='entry', info='bench'))
        if index % 60 == 40:
            marks['C'].append(dict(time=day, side='exit', info='bench'))
        if index % 70 == 50:
            marks['F'].append(dict(time=day, side='entry', info='bench'))
    return dict(
        symbol=code, name=code, source='yfinance', tf='D',
        candles=candles, state=states,
        lines={'sma20': sma20, 'sma60': sma60},
        marks=marks,
        fetchedAt=fetched_at,
        lastConfirmedTime=as_of,
        confirmedPolicy='market-calendar',
        calculationVersion='sector-bench-v1',
        dataWarnings=[],
        dataRevision=f'bench-{code}-{len(sessions)}',
    )


def _build_frames(fixture):
    now = datetime.fromisoformat(fixture['clock'])
    as_of = fixture['as_of']
    sessions = fixture['sessions']
    fetched_at = (now - timedelta(hours=1)).isoformat()
    frames = {}
    for code in CODES:
        frame = _make_frame(code, sessions, as_of, fetched_at)
        frames[code] = frame
    return frames


# ---------------------------------------------------------------------------
# 고정 fixture 생성(격리된 자식 프로세스)


def _fixture_worker_main(args):
    result = {'ok': False, 'role': 'fixture'}
    try:
        if not args.fixture_out:
            raise BenchError('--_fixture-out이 필요합니다')
        if args.temp:
            _prepare_temp(args.temp)
        import exchange_calendars
        from zoneinfo import ZoneInfo

        now = datetime.fromisoformat(args.clock)
        if now.tzinfo is None:
            raise BenchError('clock에는 시간대가 필요합니다')
        calendar = exchange_calendars.get_calendar('XNYS')
        local_date = now.astimezone(ZoneInfo('America/New_York')).date()
        candidates = calendar.sessions_in_range(
            (local_date - timedelta(days=30)).isoformat(), local_date.isoformat())
        schedule = calendar.schedule
        as_of = None
        for session in reversed(candidates):
            close = schedule.loc[session]['close'].to_pydatetime()
            if close + timedelta(minutes=30) <= now:
                as_of = str(session)[:10]
                break
        if as_of is None:
            raise BenchError('고정 clock에 대한 확정 거래일을 찾지 못했습니다')
        start = (date.fromisoformat(as_of) - timedelta(days=700)).isoformat()
        sessions = [str(item)[:10] for item in
                    calendar.sessions_in_range(start, as_of)][-BARS:]
        if len(sessions) != BARS or sessions[-1] != as_of:
            raise BenchError('400개 XNYS 연속 일봉을 만들지 못했습니다')
        fixture = dict(
            schema=FIXTURE_SCHEMA,
            clock=args.clock,
            as_of=as_of,
            sessions=sessions,
            codes=list(CODES),
            bars=BARS,
        )
        Path(args.fixture_out).write_text(
            json.dumps(fixture, ensure_ascii=False), encoding='utf-8')
        result.update(
            ok=True, as_of=as_of, sessions=len(sessions),
            first=sessions[0], last=sessions[-1],
        )
        return 0
    except Exception as error:  # noqa: BLE001 - 자식 경계에서 오류를 JSON으로 넘긴다
        result['error'] = f'{type(error).__name__}: {error}'
        result['traceback'] = _tail(traceback.format_exc())
        return 1
    finally:
        print(BENCH_MARKER + json.dumps(result, ensure_ascii=False), flush=True)


# ---------------------------------------------------------------------------
# 측정 자식 프로세스


def _install_shared_store(temp_dir, frames):
    """임시 SQLite에 실제 MarketStore 형식으로 넣고 _INSTANCE로 고정한다."""
    import market_cache

    db_path = Path(temp_dir) / 'market-cache.sqlite3'
    service = None
    store = None
    key_fn = None
    cache_version = None
    try:
        service = market_cache.MarketCache(db_path)
        store = service.store
        key_fn = service.key
        cache_version = getattr(service, 'version', None)
    except Exception:
        # 서비스 생성자가 바뀐 구현에서도 실제 store와 같은 키 규칙을 쓴다.
        import market_store
        store = market_store.MarketStore(db_path)
        cache_version = market_cache.current_version()
        def key_fn(provider, symbol, tf):
            return '|'.join((provider, symbol, tf, 'adjusted', cache_version))
    for code, frame in frames.items():
        store.put(key_fn('yfinance', code, 'D'), frame)
    # read_snapshot은 path가 없고 _INSTANCE가 있으면 이 store만 읽는다.
    market_cache._INSTANCE = service if service is not None else _StoreProxy(store)

    def close():
        market_cache._INSTANCE = None
        if service is not None:
            try:
                service.close()
            except Exception:
                pass
        else:
            try:
                store.close()
            except Exception:
                pass

    return {
        'kind': 'shared',
        'entries': len(frames),
        'cacheVersion': cache_version,
        'db': str(db_path),
        'storeBytes': _store_bytes(db_path),
    }, close


class _StoreProxy:
    """MarketCache 없이도 read_snapshot이 쓰는 .store만 제공한다."""

    def __init__(self, store):
        self.store = store


def _store_bytes(path):
    total = 0
    for suffix in ('', '-wal', '-shm'):
        try:
            total += Path(str(path) + suffix).stat().st_size
        except OSError:
            pass
    return total


def _seed_remember(frames):
    import screener_data
    for frame in frames.values():
        screener_data.remember(frame)
    return {
        'kind': 'remember',
        'entries': len(frames),
        'memoryEntries': len(getattr(screener_data, '_MEMORY', {})),
        'jsonBytes': sum(len(json.dumps(frame, ensure_ascii=False).encode())
                         for frame in frames.values()),
    }


def _fingerprint(payload):
    raw = json.dumps(payload, ensure_ascii=False, sort_keys=True,
                     separators=(',', ':'), allow_nan=False).encode()
    return hashlib.sha256(raw).hexdigest()


def _measure_http(port, path):
    started = time.perf_counter_ns()
    connection = http.client.HTTPConnection('127.0.0.1', port, timeout=20)
    try:
        connection.request('GET', path, headers={'Accept': 'application/json'})
        response = connection.getresponse()
        status = response.status
        headers = response.getheaders()
        body = response.read()
        elapsed_ms = (time.perf_counter_ns() - started) / 1_000_000.0
    finally:
        connection.close()
    header_bytes = sum(len(f'{key}: {value}\r\n'.encode('utf-8'))
                       for key, value in headers) + 2
    content_length = None
    for key, value in headers:
        if key.lower() == 'content-length':
            try:
                content_length = int(value)
            except ValueError:
                content_length = None
            break
    return dict(
        status=status,
        headers=headers,
        body=body,
        elapsed_ms=elapsed_ms,
        body_bytes=len(body),
        header_bytes=header_bytes,
        content_length=content_length,
    )


def _check(checks, name, condition, detail=''):
    checks.append(dict(name=name, ok=bool(condition), detail=detail))
    return bool(condition)


def _require(condition, message):
    if not condition:
        raise BenchError(message)


def _payload_checks(endpoint, case, payload, now, as_of, catalog, checks):
    mode = payload.get('mode')
    _check(checks, 'payload.mode', mode == endpoint,
           f'{mode!r} (기대 {endpoint!r})')
    if mode != endpoint:
        return {}

    if endpoint == 'catalog':
        nodes = payload.get('nodes')
        _require(isinstance(nodes, list), 'catalog.nodes 형식 오류')
        by_id = {item.get('id'): item for item in nodes if isinstance(item, dict)}
        xlk = by_id.get('sector-xlk') or {}
        sectors = [item for item in nodes if item.get('kind') == 'sector']
        _check(checks, 'catalog.nodeCount', len(nodes) == 16,
               f'{len(nodes)} nodes')
        _check(checks, 'catalog.sectorCount', len(sectors) == 11,
               f'{len(sectors)} sectors')
        _check(checks, 'catalog.xlkRegistered', xlk.get('memberCount') == 2,
               f'XLK memberCount={xlk.get("memberCount")}')
        return {
            'nodes': len(nodes),
            'sectors': len(sectors),
            'xlkMemberCount': xlk.get('memberCount'),
        }

    _check(checks, 'payload.clock', payload.get('checkedAt') == now.isoformat(),
           f'checkedAt={payload.get("checkedAt")!r}')
    _check(checks, 'payload.asOf', payload.get('asOf') == as_of,
           f'asOf={payload.get("asOf")!r}')
    _check(checks, 'payload.source', payload.get('source') == 'yfinance',
           f'source={payload.get("source")!r}')

    if endpoint == 'overview':
        sectors = payload.get('sectors') or []
        industries = payload.get('industryEtfs') or []
        symbols = [payload.get('benchmark', {}).get('symbol')]
        symbols.extend(item.get('symbol') for item in sectors)
        symbols.extend(item.get('symbol') for item in industries)
        etf_symbols = [item for item in symbols if item]
        _check(checks, 'overview.sectorCount', len(sectors) == 11,
               f'{len(sectors)} sectors')
        _check(checks, 'overview.industryEtfCount', len(industries) == 1,
               f'{len(industries)} industry ETFs')
        _check(checks, 'overview.etfSymbols', len(etf_symbols) == 13
               and len(set(etf_symbols)) == 13, f'{len(etf_symbols)} symbols')
        if case == 'full':
            _check(checks, 'overview.engineStatus',
                   payload.get('engineStatus') == 'ready',
                   f'engineStatus={payload.get("engineStatus")!r}')
            _check(checks, 'overview.benchmarkReady',
                   payload.get('benchmark', {}).get('dataStatus') == 'ready',
                   f'benchmark={payload.get("benchmark")!r}')
            bad = [item.get('symbol') for item in [*sectors, *industries]
                   if item.get('dataStatus') != 'ready'
                   or item.get('metricStatus') != 'ready'
                   or item.get('value') is None]
            _check(checks, 'overview.allMetricsReady', not bad,
                   f'미준비={bad}')
        else:
            _check(checks, 'overview.engineStatus', payload.get('engineStatus') == 'not-needed',
                   f'engineStatus={payload.get("engineStatus")!r}')
            bad = [item.get('symbol') for item in [*sectors, *industries]
                   if item.get('dataStatus') != 'missing']
            _check(checks, 'overview.allMissing', not bad, f'비정상={bad}')
        return {
            'sectors': len(sectors),
            'industryEtfs': len(industries),
            'etfSymbols': len(etf_symbols),
            'engineStatus': payload.get('engineStatus'),
            'metricReady': sum(1 for item in [*sectors, *industries]
                               if item.get('metricStatus') == 'ready'),
        }

    node = payload.get('node') or {}
    groups = payload.get('groups') or []
    assets = payload.get('assets') or []
    rows = payload.get('rows') or []
    members = payload.get('members') or {}
    etf = payload.get('etf') or {}
    _check(checks, 'node.id', node.get('id') == 'sector-xlk',
           f'id={node.get("id")!r}')
    _check(checks, 'node.groups', len(groups) == 2, f'{len(groups)} groups')
    _check(checks, 'node.assets', len(assets) == 2, f'{len(assets)} assets')
    _check(checks, 'node.rows', len(rows) == 2, f'{len(rows)} rows')
    if case == 'full':
        _check(checks, 'node.engineStatus', payload.get('engineStatus') == 'ready',
               f'engineStatus={payload.get("engineStatus")!r}')
        _check(checks, 'node.rowsReady', all(row.get('status') == 'ready' for row in rows),
               f'status={[row.get("status") for row in rows]}')
        _check(checks, 'node.etfReady', etf.get('dataStatus') == 'ready'
               and etf.get('value') is not None,
               f'etfStatus={etf.get("dataStatus")!r}')
        _check(checks, 'node.bundle', payload.get('bundle') is not None,
               f'bundle={type(payload.get("bundle")).__name__}')
        _check(checks, 'node.members', members.get('registered') == 2
               and members.get('evaluated') == 2, f'members={members}')
    else:
        _check(checks, 'node.engineStatus', payload.get('engineStatus') == 'not-needed',
               f'engineStatus={payload.get("engineStatus")!r}')
        _check(checks, 'node.allMissing', all(row.get('status') == 'missing' for row in rows),
               f'status={[row.get("status") for row in rows]}')
        _check(checks, 'node.bundle', payload.get('bundle') is None,
               f'bundle={type(payload.get("bundle")).__name__}')
        _check(checks, 'node.members', members.get('registered') == 2
               and members.get('evaluated') == 0, f'members={members}')
    return {
        'groups': len(groups),
        'assets': len(assets),
        'rows': len(rows),
        'members': members,
        'engineStatus': payload.get('engineStatus'),
        'bundle': payload.get('bundle') is not None,
        'focus': payload.get('focus'),
        'etfStatus': etf.get('dataStatus'),
    }


def _storage_readiness(case, now, as_of, checks):
    import screener_data
    import sector_screener

    saved = screener_data.frames(CODES, provider='yfinance', now=now)
    rows = {row.get('symbol'): row for row in saved.get('rows', [])}
    ready = [code for code in CODES if rows.get(code, {}).get('status') == 'ready']
    bars_ok = (all(len((rows.get(code, {}).get('frame') or {}).get('candles') or []) == BARS
                   for code in CODES if code in ready)
               if case == 'full' else None)
    if case == 'full':
        _check(checks, 'store.allReady', len(ready) == len(CODES),
               f'{len(ready)}/{len(CODES)} ready')
        _check(checks, 'store.barsPerSymbol', bars_ok,
               f'400봉={bars_ok}')
    else:
        missing = [code for code in CODES if rows.get(code, {}).get('status') == 'missing']
        _check(checks, 'store.allMissing', len(missing) == len(CODES),
               f'{len(missing)}/{len(CODES)} missing')
        _check(checks, 'store.noReady', not ready, f'ready={ready}')
    last64 = sector_screener._sessions(as_of)
    _check(checks, 'calendar.last64',
           len(last64) == 64 and last64[-1] == as_of,
           f'{len(last64)} sessions, last={last64[-1] if last64 else None}')
    return {
        'ready': len(ready),
        'expected': len(CODES),
        'bars400': bars_ok,
        'last64': len(last64),
    }


def _engine_limit_check(endpoint, case, sector_explorer, sector_screener, checks):
    """측정 밖에서 엔진 입력 크기와 ready를 한 번 더 확인한다."""
    if case != 'full' or endpoint == 'catalog':
        return {
            'engineCalls': 0, 'engineRequestBytesMax': 0,
            'engineRequestBytes': [],
            'engineMaxInput': getattr(sector_screener, 'MAX_INPUT', None),
            'engineMaxOutput': getattr(sector_screener, 'MAX_OUTPUT', None),
        }
    reset = getattr(sector_explorer, 'reset_cache', None)
    if callable(reset):
        reset()
    real_run = sector_screener._run
    sizes = []

    def wrapped(request):
        raw = (json.dumps(request, ensure_ascii=False, allow_nan=False,
                          separators=(',', ':')) + '\n').encode()
        sizes.append(len(raw))
        return real_run(request)

    sector_screener._run = wrapped
    try:
        if endpoint == 'overview':
            check_payload = sector_explorer.overview(provider='yfinance')
        else:
            check_payload = sector_explorer.node_payload('sector-xlk', 0,
                                                         provider='yfinance')
    finally:
        sector_screener._run = real_run
    max_input = getattr(sector_screener, 'MAX_INPUT', None)
    _check(checks, f'{endpoint}.engineCalls', len(sizes) > 0, f'{len(sizes)} calls')
    _check(checks, f'{endpoint}.engineInputLimit',
           max_input is not None and max(sizes, default=0) <= max_input,
           f'최대 {max(sizes, default=0)} / 한도 {max_input}')
    _check(checks, f'{endpoint}.engineReady',
           check_payload.get('engineStatus') == 'ready',
           f'engineStatus={check_payload.get("engineStatus")!r}')
    return {
        'engineCalls': len(sizes),
        'engineRequestBytesMax': max(sizes, default=0),
        'engineRequestBytes': sizes,
        'engineMaxInput': max_input,
        'engineMaxOutput': getattr(sector_screener, 'MAX_OUTPUT', None),
    }


def _worker_main(args):
    started_ns = time.perf_counter_ns()
    load_start = _loadavg()
    endpoint = args.endpoint
    storage = args.storage or 'none'
    case = args.case or 'full'
    # 호출자가 지정한 경로는 자식이 지우지 않는다. 직접 만든 임시 폴더만 회수한다.
    owns_temp = not args.temp
    temp_dir = Path(args.temp or tempfile.mkdtemp(prefix='sector-speed-run-'))
    root = Path(args.root).resolve()
    result = {
        'ok': False,
        'schema': SCHEMA,
        'role': 'measure',
        'root': str(root),
        'endpoint': endpoint,
        'storage': storage,
        'case': case,
        'repeats': int(args.repeats or 0),
        'pass': int(args.pass_index or 0),
    }
    server = None
    thread = None
    close_store = None
    try:
        _prepare_temp(temp_dir)
        # 자식 환경을 다시 고정한다(직접 실행해도 같은 경계).
        os.environ['CHART_SECTOR_EXPLORER_V2'] = '1'
        os.environ['CHART_SHARED_CACHE'] = '1' if storage == 'shared' else '0'
        os.environ['TOSS_CREDENTIALS_FILE'] = str(temp_dir / 'no-toss-credentials')
        os.chdir(root)
        sys.path.insert(0, str(root / 'scripts'))

        import screener_data
        import sector_catalog
        import sector_explorer
        import sector_feature
        import sector_screener

        _require(sector_feature.enabled(), '섹터 탐색 v2가 비활성입니다')
        fixture = json.loads(Path(args.fixture).read_text(encoding='utf-8'))
        now = datetime.fromisoformat(fixture['clock'])
        as_of = fixture['as_of']
        sessions = fixture['sessions']
        _require(len(sessions) == BARS, 'fixture 봉 수가 400이 아닙니다')

        engine = Path(args.engine or sector_screener.ENGINE)
        sector_screener.ENGINE = engine
        _require(engine.is_file(), f'엔진이 없습니다: {engine}')
        _require(os.access(engine, os.X_OK), f'엔진 실행 권한이 없습니다: {engine}')
        engine_info = {
            'path': str(engine),
            'resolved': _display_path(engine),
            'bytes': engine.stat().st_size,
            'sha256': _sha256_file(engine),
        }

        frames = _build_frames(fixture) if case == 'full' else {}
        seed = {'kind': storage, 'entries': len(frames)}
        if storage == 'shared':
            seed, close_store = _install_shared_store(temp_dir, frames)
        elif storage == 'remember':
            seed = _seed_remember(frames)
        elif storage == 'none':
            seed = {'kind': 'none', 'entries': 0}
        else:
            raise BenchError(f'알 수 없는 storage: {storage}')

        # production handle이 now=None으로 부르는 _aware만 고정 clock으로 바꾼다.
        real_aware = sector_explorer._aware

        def fixed_aware(value=None):
            return now if value is None else real_aware(value)

        sector_explorer._aware = fixed_aware

        from http.server import BaseHTTPRequestHandler
        from local_http import LocalOnlyHTTPMixin, LocalThreadingHTTPServer

        class Handler(LocalOnlyHTTPMixin, BaseHTTPRequestHandler):
            def log_message(self, fmt, *values):
                return None

            def do_GET(self):
                if sector_explorer.handle(self, lambda timeframe: 'yfinance'):
                    return
                self.send_error(404)

            def _send_json(self, status, payload, headers=()):
                return self._send_json_bytes(status, json.dumps(payload, ensure_ascii=False).encode(), headers)

            def _send_json_bytes(self, status, body, headers=()):
                try:
                    self.send_response(status)
                    for key, value in headers:
                        self.send_header(key, str(value))
                    self.send_header('Content-Type', 'application/json; charset=utf-8')
                    self.send_header('Content-Length', str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                    return True
                except OSError:
                    self.close_connection = True
                    return False

        server = LocalThreadingHTTPServer(('127.0.0.1', 0), Handler)
        thread = __import__('threading').Thread(
            target=server.serve_forever, kwargs={'poll_interval': 0.05}, daemon=True)
        thread.start()
        port = server.server_port
        startup_ms = (time.perf_counter_ns() - started_ns) / 1_000_000.0

        path = {
            'catalog': '/api/sector-explorer/v2/catalog',
            'overview': '/api/sector-explorer/v2/overview',
            'node': '/api/sector-explorer/v2/node?id=sector-xlk',
        }[endpoint]
        cold = _measure_http(port, path)
        _require(cold['status'] == 200,
                 f'{endpoint} 콜드 응답 HTTP {cold["status"]}: '
                 f'{cold["body"][:300]!r}')
        cold_payload = json.loads(cold['body'])
        cold_fingerprint = _fingerprint(cold_payload)

        warm = []
        warm_fingerprints = [cold_fingerprint]
        body_sizes = [cold['body_bytes']]
        body_hashes = {hashlib.sha256(cold['body']).hexdigest()}
        checks = []
        repeats = int(args.repeats or 0)
        _require(repeats >= 1, '--repeats는 1 이상이어야 합니다')
        for _ in range(repeats):
            sample = _measure_http(port, path)
            _require(sample['status'] == 200,
                     f'{endpoint} 웜 응답 HTTP {sample["status"]}')
            warm.append(sample['elapsed_ms'])
            warm_fingerprints.append(_fingerprint(json.loads(sample['body'])))
            body_sizes.append(sample['body_bytes'])
            body_hashes.add(hashlib.sha256(sample['body']).hexdigest())

        _check(checks, 'response.exactBodyStable', len(body_hashes) == 1)
        _check(checks, 'response.status', cold['status'] == 200)
        _check(checks, 'response.bodyBytes', cold['body_bytes'] > 0,
               f'{cold["body_bytes"]} bytes')
        _check(checks, 'response.contentLength',
               cold['content_length'] == cold['body_bytes'],
               f'content-length={cold["content_length"]} body={cold["body_bytes"]}')
        _check(checks, 'fingerprint.stable', len(set(warm_fingerprints)) == 1,
               f'{len(set(warm_fingerprints))} unique')
        _check(checks, 'response.bodyBytesStable', len(set(body_sizes)) == 1,
               f'{sorted(set(body_sizes))} sizes')

        catalog = sector_catalog.load()
        catalog_info = {
            'revision': catalog.revision,
            'sectors': len(catalog.sector_nodes()),
            'watchSymbols': len(sector_catalog.watch_symbols(catalog)),
            'xlkAssets': len(catalog.assets('sector-xlk')),
            'xlkGroups': len(catalog.groups('sector-xlk')),
        }
        _check(checks, 'catalog.sectors', catalog_info['sectors'] == 11,
               f'{catalog_info["sectors"]}')
        _check(checks, 'catalog.watchSymbols', catalog_info['watchSymbols'] == 13,
               f'{catalog_info["watchSymbols"]}')
        _check(checks, 'catalog.xlkAssets', catalog_info['xlkAssets'] == 2,
               f'{catalog_info["xlkAssets"]}')
        _check(checks, 'catalog.xlkGroups', catalog_info['xlkGroups'] == 2,
               f'{catalog_info["xlkGroups"]}')

        ready_info = {
            'framesReady': None, 'framesExpected': len(CODES),
            'bars400': None, 'last64': None,
        }
        if endpoint != 'catalog':
            ready_info = _storage_readiness(case, now, as_of, checks)

        payload_summary = _payload_checks(endpoint, case, cold_payload, now, as_of,
                                          catalog, checks)
        limits = {
            'responseBytesMax': getattr(sector_explorer, 'MAX_RESPONSE', None),
            'responseBytes': cold['body_bytes'],
            'memberHistory': getattr(sector_screener, 'MEMBER_HISTORY', None),
            'memberLimitXlk': sector_screener.member_history_limit(2),
            'engineCalls': 0,
            'engineRequestBytesMax': 0,
            'engineMaxInput': getattr(sector_screener, 'MAX_INPUT', None),
            'engineMaxOutput': getattr(sector_screener, 'MAX_OUTPUT', None),
        }
        _check(checks, 'limits.response',
               limits['responseBytesMax'] is not None
               and cold['body_bytes'] <= limits['responseBytesMax'],
               f'{cold["body_bytes"]} / {limits["responseBytesMax"]}')
        _check(checks, 'limits.memberHistory',
               limits['memberHistory'] == BARS and limits['memberLimitXlk'] == BARS,
               f'{limits["memberHistory"]}, XLK limit {limits["memberLimitXlk"]}')
        if endpoint != 'catalog':
            engine_limits = _engine_limit_check(endpoint, case, sector_explorer,
                                                sector_screener, checks)
            limits.update(engine_limits)
        else:
            _check(checks, 'limits.engineCatalog', True, '카탈로그는 엔진 없음')

        warm_stats = {
            'n': len(warm),
            'min': min(warm) if warm else None,
            'median': statistics.median(warm) if warm else None,
            'p95': _percentile(warm, 95),
            'max': max(warm) if warm else None,
        }
        _check(checks, 'timing.coldPositive', cold['elapsed_ms'] > 0,
               f'{cold["elapsed_ms"]:.3f} ms')
        _check(checks, 'timing.warmOrder',
               warm_stats['median'] is not None
               and warm_stats['median'] <= warm_stats['p95'] <= warm_stats['max'],
               f'median={warm_stats["median"]} p95={warm_stats["p95"]}')

        result.update(
            ok=all(item['ok'] for item in checks),
            clock=fixture['clock'],
            asOf=as_of,
            sessions={
                'count': len(sessions),
                'first': sessions[0],
                'last': sessions[-1],
            },
            codes=list(CODES),
            engine=engine_info,
            seed=seed,
            loadStart=load_start,
            loadEnd=_loadavg(),
            startupMs=startup_ms,
            coldMs=cold['elapsed_ms'],
            warmMs=warm_stats,
            warmSamplesMs=warm,
            coldWarmRatio=(cold['elapsed_ms'] / warm_stats['median']
                           if warm_stats['median'] else None),
            response={
                'status': cold['status'],
                'bodyBytes': cold['body_bytes'],
                'bodySha256': hashlib.sha256(cold['body']).hexdigest(),
                'headerBytes': cold['header_bytes'],
                'contentLength': cold['content_length'],
                'contentType': next((value for key, value in cold['headers']
                                     if key.lower() == 'content-type'), None),
                'cacheControl': next((value for key, value in cold['headers']
                                      if key.lower() == 'cache-control'), None),
            },
            readBytes={
                'body': cold['body_bytes'],
                'headers': cold['header_bytes'],
                'wireApprox': cold['body_bytes'] + cold['header_bytes'],
            },
            fingerprint=cold_fingerprint,
            fingerprints=sorted(set(warm_fingerprints)),
            fingerprintStable=len(set(warm_fingerprints)) == 1,
            payloadSummary=payload_summary,
            catalog=catalog_info,
            ready=ready_info,
            limits=limits,
            checks=checks,
            clockOk=cold_payload.get('checkedAt') == now.isoformat()
                    if endpoint != 'catalog' else None,
        )
        failed = [item for item in checks if not item['ok']]
        if failed:
            result['error'] = '검증 실패: ' + '; '.join(
                f'{item["name"]}({item["detail"]})' for item in failed[:6])
        return 0 if result['ok'] else 1
    except Exception as error:  # noqa: BLE001 - 자식 경계에서 오류를 JSON으로 넘긴다
        result['error'] = f'{type(error).__name__}: {error}'
        result['traceback'] = _tail(traceback.format_exc())
        return 1
    finally:
        cleanup_error = None
        if server is not None:
            try:
                server.shutdown()
            except Exception:
                pass
            try:
                server.server_close()
            except Exception:
                pass
        if thread is not None:
            try:
                thread.join(timeout=2)
            except Exception:
                pass
        if close_store is not None:
            try:
                close_store()
            except Exception as error:  # noqa: BLE001
                cleanup_error = f'{type(error).__name__}: {error}'
        try:
            if args.keep_temp:
                result['temp'] = str(temp_dir)
            elif owns_temp:
                shutil.rmtree(temp_dir, ignore_errors=True)
        except OSError:
            pass
        if cleanup_error:
            result['cleanupError'] = cleanup_error
        print(BENCH_MARKER + json.dumps(result, ensure_ascii=False), flush=True)


# ---------------------------------------------------------------------------
# 드라이버


def _fixture_for(script_path, clock, timeout):
    temp_dir = Path(tempfile.mkdtemp(prefix='sector-speed-fixture-'))
    fixture_path = temp_dir / 'fixture.json'
    try:
        env = _child_env(temp_dir, 'none')
        process = _run_process(
            [sys.executable, '-B', str(script_path),
             '--_fixture-worker', '--_fixture-out', str(fixture_path),
             '--_temp', str(temp_dir), '--clock', clock],
            cwd=temp_dir, env=env, timeout=min(timeout, 120.0),
        )
        data = _parse_marker(process.stdout)
        if not data or not data.get('ok'):
            detail = (data or {}).get('error') or _tail(process.stderr, 2000)
            raise BenchError(f'fixture 생성 실패: {detail}')
        fixture = json.loads(fixture_path.read_text(encoding='utf-8'))
        fixture['_fixtureDir'] = str(temp_dir)
        return fixture
    except Exception:
        shutil.rmtree(temp_dir, ignore_errors=True)
        raise


def _run_worker(script_path, root, script_root, fixture, engine, pass_index,
                endpoint, storage, case, repeats, timeout, keep_temp):
    child_dir = Path(tempfile.mkdtemp(prefix='sector-speed-run-'))
    env = _child_env(child_dir, storage)
    command = [
        sys.executable, '-B', str(script_path),
        '--_worker',
        '--root', str(root),
        '--_fixture', str(fixture['_path']),
        '--_temp', str(child_dir),
        '--_endpoint', endpoint,
        '--_storage', storage,
        '--_case', case,
        '--_repeats', str(repeats),
        '--_engine', str(engine),
        '--pass-index', str(pass_index),
    ]
    if keep_temp:
        command.append('--_keep-temp')
    record = {
        'ok': False,
        'pass': pass_index,
        'endpoint': endpoint,
        'storage': storage,
        'case': case,
        'root': str(root),
        'command': ' '.join(shlex.quote(item) for item in command),
    }
    try:
        process = _run_process(command, cwd=root, env=env, timeout=timeout)
        data = _parse_marker(process.stdout)
        if data is None:
            record['error'] = (f'자식 JSON 없음(exit {process.returncode}): '
                               f'{_tail(process.stderr, 2000)}')
            return record
        data.update({'pass': pass_index, 'command': record['command'],
                     'returncode': process.returncode,
                     'stderrTail': _tail(process.stderr, 1000)})
        return data
    except subprocess.TimeoutExpired as error:
        record['error'] = f'자식 시간 초과({timeout}s): {error}'
        return record
    except Exception as error:  # noqa: BLE001
        record['error'] = f'{type(error).__name__}: {error}'
        record['traceback'] = _tail(traceback.format_exc())
        return record
    finally:
        if not keep_temp:
            shutil.rmtree(child_dir, ignore_errors=True)


def _check_runs(runs, storages, cases, passes, repeats):
    checks = []
    expected = passes * (1 + len(storages) * len(cases) * 2)
    _check(checks, 'driver.runCount', len(runs) == expected,
           f'{len(runs)} / {expected}')
    for run in runs:
        label = f'{run.get("endpoint")}/{run.get("storage")}/{run.get("case")}'
        if not run.get('ok'):
            _check(checks, f'{label}.ok', False, str(run.get('error'))[:300])
            continue
        timing = run.get('warmMs') or {}
        _check(checks, f'{label}.cold', isinstance(run.get('coldMs'), (int, float))
               and run['coldMs'] > 0, f'{run.get("coldMs")}')
        _check(checks, f'{label}.warmCount', timing.get('n') == repeats,
               f'{timing.get("n")} / {repeats}')
        _check(checks, f'{label}.p95', timing.get('p95') is not None
               and timing.get('median') is not None
               and timing['p95'] >= timing['median'],
               f'median={timing.get("median")} p95={timing.get("p95")}')
        _check(checks, f'{label}.bytes', (run.get('response') or {}).get('bodyBytes', 0) > 0,
               f'{(run.get("response") or {}).get("bodyBytes")}')
        _check(checks, f'{label}.fingerprint', len(str(run.get('fingerprint') or '')) == 64,
               str(run.get('fingerprint'))[:16])
        _check(checks, f'{label}.fingerprintStable', run.get('fingerprintStable') is True)
        if run.get('endpoint') != 'catalog' and run.get('case') == 'full':
            _check(checks, f'{label}.ready',
                   (run.get('ready') or {}).get('ready') == len(CODES),
                   f'{(run.get("ready") or {}).get("ready")}')
        if run.get('endpoint') != 'catalog' and run.get('case') == 'empty':
            _check(checks, f'{label}.empty',
                   (run.get('ready') or {}).get('ready') == 0,
                   f'{(run.get("ready") or {}).get("ready")}')
        if run.get('endpoint') != 'catalog':
            _check(checks, f'{label}.clock', run.get('clockOk') is True)
        limits = run.get('limits') or {}
        max_input = limits.get('engineMaxInput')
        if max_input is not None:
            _check(checks, f'{label}.engineInput',
                   limits.get('engineRequestBytesMax', 0) <= max_input,
                   f'{limits.get("engineRequestBytesMax")} / {max_input}')

    # 저장 방식과 실행 회차가 달라도 같은 엔드포인트/케이스의 응답은 같아야 한다.
    groups = {}
    for run in runs:
        if not run.get('ok'):
            continue
        key = (run.get('endpoint'), run.get('case'))
        groups.setdefault(key, {'fingerprints': set(), 'bytes': set()})
        groups[key]['fingerprints'].add(run.get('fingerprint'))
        groups[key]['bytes'].add((run.get('response') or {}).get('bodyBytes'))
    for (endpoint, case), values in sorted(groups.items()):
        _check(checks, f'equivalence.{endpoint}.{case}.fingerprints',
               len(values['fingerprints']) == 1,
               f'{len(values["fingerprints"])} unique')
        _check(checks, f'equivalence.{endpoint}.{case}.bytes',
               len(values['bytes']) == 1, f'{sorted(values["bytes"])}')
    return checks


def _format_ms(value):
    return '—' if value is None else f'{value:.3f}'


def _print_report(summary):
    fixture = summary['fixture']
    print('=== 미국 섹터 탐색 읽기 성능·동등성 측정 ===')
    print(f'대상 구현: {summary["root"]}')
    print(f'엔진: {summary["engine"]["path"]}')
    print(f'  resolved={summary["engine"]["resolved"]} bytes={summary["engine"]["bytes"]} '
          f'sha256={summary["engine"]["sha256"][:16]}…')
    print(f'고정 clock: {fixture["clock"]} / asOf: {fixture["as_of"]}')
    print(f'합성 봉: {len(CODES)} 종목 × {BARS} XNYS '
          f'({fixture["sessions"][0]} ~ {fixture["sessions"][-1]})')
    print('격리: HOME/TMP/XDG=임시 폴더, TOSS_CREDENTIALS_FILE=없는 경로, '
          '127.0.0.1 루프백만, 외부 URL 없음')
    print(f'웜 반복: {summary["repeats"]}회 / 실행 회차: {summary["passes"]} / '
          f'모드: {", ".join(summary["storages"])} / 케이스: {", ".join(summary["cases"])}')
    host = summary.get('host') or {}
    print(f'호스트 부하(측정 종료): load1={host.get("one")} load5={host.get("five")} '
          f'CPU={host.get("cpus")}')
    print()
    header = (f'{"회차":>4} {"모드":<8} {"케이스":<6} {"엔드포인트":<10} '
              f'{"기동 ms":>9} {"콜드 ms":>10} {"웜 중앙값":>11} {"p95":>9} '
              f'{"응답 B":>9} {"엔진 호출":>8} {"엔진 최대 B":>11} {"지문":<12}')
    print(header)
    print('-' * len(header))
    for run in summary['runs']:
        if not run.get('ok'):
            print(f'{run.get("pass", 0):>4} {run.get("storage", ""):<8} '
                  f'{run.get("case", ""):<6} {run.get("endpoint", ""):<10} '
                  f'{"실패":>9}  {str(run.get("error", ""))[:70]}')
            continue
        timing = run.get('warmMs') or {}
        limits = run.get('limits') or {}
        print(f'{run.get("pass", 0):>4} {run.get("storage", ""):<8} '
              f'{run.get("case", ""):<6} {run.get("endpoint", ""):<10} '
              f'{_format_ms(run.get("startupMs")):>9} '
              f'{_format_ms(run.get("coldMs")):>10} '
              f'{_format_ms(timing.get("median")):>11} '
              f'{_format_ms(timing.get("p95")):>9} '
              f'{str((run.get("response") or {}).get("bodyBytes")):>9} '
              f'{str(limits.get("engineCalls", 0)):>8} '
              f'{str(limits.get("engineRequestBytesMax", 0)):>11} '
              f'{str(run.get("fingerprint", ""))[:12]:<12}')
    print()
    failed = [item for item in summary['checks'] if not item['ok']]
    for item in summary['checks']:
        mark = '통과' if item['ok'] else '실패'
        detail = f' — {item["detail"]}' if item.get('detail') else ''
        print(f'  [{mark}] {item["name"]}{detail}')
    print()
    print(f'전체 판정: {"통과" if summary["ok"] else "실패"}')
    print('콜드 정의: 프로세스에서 해당 엔드포인트의 첫 HTTP 응답. '
          '사전 엔드포인트 호출·카탈로그/DB/엔진 예열 없음. '
          '모듈 import·자료 생성·시드·서버 기동은 startupMs로 분리했고, '
          '첫 요청이 유발하는 지연 import(pandas/exchange_calendars)와 엔진 실행은 콜드에 포함된다.')
    print('웜 정의: 콜드 직후 같은 프로세스에서 새 loopback 연결로 반복한 값. '
          'median/p95는 그 표본에서 계산.')
    print('지문: 시각을 포함한 전체 정규 JSON 및 실제 전송 바이트의 SHA-256. 계산은 측정 시간 밖.')
    if failed:
        print(f'실패 검증: {len(failed)}개')


def _driver_main(args):
    script_path = Path(__file__).resolve()
    script_root = script_path.parents[1]
    root = _validate_root(args.root)
    engine = _resolve_engine(root, script_root, args.engine)
    passes = int(args.passes)
    repeats = int(args.repeats)
    if not 1 <= passes <= 10:
        raise BenchError('--passes는 1~10이어야 합니다')
    if not 1 <= repeats <= 1000:
        raise BenchError('--repeats는 1~1000이어야 합니다')
    storages = ('shared', 'remember') if args.storage == 'both' else (args.storage,)
    cases = tuple(item.strip() for item in args.cases.split(',') if item.strip())
    if not cases or any(item not in ('full', 'empty') for item in cases):
        raise BenchError('--cases는 full,empty 조합이어야 합니다')
    temp_root = Path(tempfile.mkdtemp(prefix='sector-speed-bench-'))
    fixture = None
    try:
        fixture = _fixture_for(script_path, args.clock, args.timeout)
        fixture['_path'] = str(Path(fixture['_fixtureDir']) / 'fixture.json')
        runs = []
        for pass_index in range(1, passes + 1):
            runs.append(_run_worker(
                script_path, root, script_root, fixture, engine, pass_index,
                'catalog', 'none', 'full', repeats, args.timeout, args.keep_temp))
            for storage in storages:
                for case in cases:
                    for endpoint in ('overview', 'node'):
                        runs.append(_run_worker(
                            script_path, root, script_root, fixture, engine, pass_index,
                            endpoint, storage, case, repeats, args.timeout,
                            args.keep_temp))
        checks = _check_runs(runs, storages, cases, passes, repeats)
        summary = {
            'schema': SCHEMA,
            'ok': all(item['ok'] for item in checks),
            'root': str(root),
            'engine': {
                'path': str(engine),
                'resolved': _display_path(engine),
                'bytes': engine.stat().st_size,
                'sha256': _sha256_file(engine),
            },
            'fixture': {
                'schema': fixture['schema'],
                'clock': fixture['clock'],
                'as_of': fixture['as_of'],
                'sessions': fixture['sessions'],
                'codes': fixture['codes'],
                'bars': fixture['bars'],
            },
            'host': _loadavg(),
            'storages': list(storages),
            'cases': list(cases),
            'passes': passes,
            'repeats': repeats,
            'runs': runs,
            'checks': checks,
            'command': ' '.join(shlex.quote(item) for item in
                                [sys.executable, '-B', str(script_path), *sys.argv[1:]]),
            'isolation': {
                'home': '임시 폴더',
                'tmp': '임시 폴더',
                'xdg': '임시 폴더',
                'tossCredentialsFile': '없는 경로',
                'sockets': '127.0.0.1 루프백만',
                'externalUrls': '없음',
                'engine': '대상 구현의 로컬 바이너리 또는 개발본 동일 바이너리',
            },
        }
        _print_report(summary)
        if args.json_out:
            output = Path(args.json_out)
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + '\n',
                              encoding='utf-8')
            print(f'JSON 저장: {output}')
        print(SUMMARY_MARKER + json.dumps({
            'ok': summary['ok'],
            'root': summary['root'],
            'as_of': summary['fixture']['as_of'],
            'clock': summary['fixture']['clock'],
            'passes': passes,
            'repeats': repeats,
            'run_count': len(runs),
            'failed_checks': [item['name'] for item in checks if not item['ok']],
        }, ensure_ascii=False))
        return 0 if summary['ok'] else 1
    except Exception as error:  # noqa: BLE001
        print(f'측정 실패: {type(error).__name__}: {error}', file=sys.stderr)
        traceback.print_exc()
        return 1
    finally:
        if fixture is not None and fixture.get('_fixtureDir'):
            if args.keep_temp:
                print(f'임시 폴더 유지: {fixture["_fixtureDir"]}')
            else:
                shutil.rmtree(fixture['_fixtureDir'], ignore_errors=True)
        if args.keep_temp:
            print(f'드라이버 임시 폴더 유지: {temp_root}')
        else:
            shutil.rmtree(temp_root, ignore_errors=True)


# ---------------------------------------------------------------------------
# 인자


def _build_parser():
    parser = argparse.ArgumentParser(
        description='미국 섹터 탐색 읽기 경로 합성 성능·동등성 측정기')
    parser.add_argument('--root', help='측정할 구현 루트(scripts/config 보유)')
    parser.add_argument('--storage', choices=('shared', 'remember', 'both'),
                        default='both',
                        help='shared=임시 SQLite 실제 store, remember=비공유 메모리')
    parser.add_argument('--cases', default='full,empty',
                        help='full,empty 조합(기본 full,empty)')
    parser.add_argument('--repeats', type=int, default=30,
                        help='warm 반복 횟수(기본 30)')
    parser.add_argument('--passes', type=int, default=1,
                        help='전체 실행 회차(기본 1)')
    parser.add_argument('--clock', default=DEFAULT_CLOCK,
                        help=f'고정 clock(기본 {DEFAULT_CLOCK})')
    parser.add_argument('--engine', help='로컬 chart-sector 경로(선택)')
    parser.add_argument('--json-out', help='전체 결과 JSON 저장 경로')
    parser.add_argument('--keep-temp', action='store_true',
                        help='임시 SQLite/폴더를 지우지 않음')
    parser.add_argument('--timeout', type=float, default=240.0,
                        help='자식 프로세스 제한 시간(초, 기본 240)')
    # 내부 자식 전용
    parser.add_argument('--_worker', action='store_true', dest='worker',
                        help=argparse.SUPPRESS)
    parser.add_argument('--_fixture-worker', action='store_true',
                        dest='fixture_worker', help=argparse.SUPPRESS)
    parser.add_argument('--_fixture', help=argparse.SUPPRESS)
    parser.add_argument('--_fixture-out', dest='fixture_out',
                        help=argparse.SUPPRESS)
    parser.add_argument('--_temp', help=argparse.SUPPRESS)
    parser.add_argument('--_endpoint', dest='endpoint',
                        choices=('catalog', 'overview', 'node'),
                        help=argparse.SUPPRESS)
    parser.add_argument('--_storage', dest='storage_child',
                        choices=('shared', 'remember', 'none'),
                        help=argparse.SUPPRESS)
    parser.add_argument('--_case', dest='case',
                        choices=('full', 'empty'), help=argparse.SUPPRESS)
    parser.add_argument('--_repeats', dest='repeats_child', type=int,
                        help=argparse.SUPPRESS)
    parser.add_argument('--_engine', dest='engine_child',
                        help=argparse.SUPPRESS)
    parser.add_argument('--_keep-temp', dest='keep_temp_child',
                        action='store_true', help=argparse.SUPPRESS)
    parser.add_argument('--pass-index', dest='pass_index', type=int, default=0,
                        help=argparse.SUPPRESS)
    return parser


def main(argv=None):
    args = _build_parser().parse_args(argv)
    if args.fixture_worker:
        args.temp = args._temp
        return _fixture_worker_main(args)
    if args.worker:
        # 내부 자식 인자 이름을 측정에 쓰는 이름으로 맞춘다.
        args.fixture = args._fixture
        args.storage = args.storage_child
        args.repeats = args.repeats_child
        args.engine = args.engine_child or args.engine
        args.temp = args._temp
        args.keep_temp = args.keep_temp_child or args.keep_temp
        return _worker_main(args)
    if not args.root:
        raise BenchError('--root가 필요합니다')
    return _driver_main(args)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except BenchError as error:
        print(f'오류: {error}', file=sys.stderr)
        sys.exit(2)
