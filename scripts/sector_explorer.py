"""미국 섹터·업종 탐색 v2 읽기 전용 API.

`handle(handler, provider_choice)`만 서버 진입점이며, 이 모듈은 저장 자료를
다시 읽을 뿐 공급처 조회·수집 준비·파일 쓰기를 하지 않는다. 화면이 버튼을
누르는 것과 실제 수집을 분리하기 위한 경계다.

응답 계약:
  catalog  {schema, mode, catalogRevision, benchmarkSymbol, nodes[]}
  overview {schema, mode, catalogRevision, snapshotRevision, asOf, checkedAt,
            source, benchmark, sectors[11], industryEtfs[], engineStatus}
  node     {schema, mode, catalogRevision, snapshotRevision, asOf, checkedAt,
            source, node, path, benchmark, engineStatus, etf, children, groups,
            assets, rows, members, page, bundle, focus}
"""
from collections import OrderedDict
from copy import deepcopy
from datetime import date, datetime, timezone
from functools import lru_cache
from hashlib import sha256
import json
import re
from threading import Lock
from urllib.parse import parse_qs, urlsplit

import market_cache
import screener_data
import sector_catalog
from sector_reply import Replies, clock_parts
import sector_screener

SCHEMA = 'sector-explorer-v2'
ROUTES = (
    '/api/sector-explorer/v2/catalog',
    '/api/sector-explorer/v2/overview',
    '/api/sector-explorer/v2/node',
)
PAGE_SIZE = 20
MAX_PAGE = 10000
MAX_QUERY = 1024
MAX_RESPONSE = 4 * 1024 * 1024
MAX_NODE_ID = 80
_VOLATILE_FRAME_KEYS = frozenset((
    'fetchedAt', 'checkedAt', 'cacheAge', 'cacheHit', 'lastSuccessAt',
    'snapshotId', 'dataRevision', 'reconciledAt',
))
_NODE_ID = re.compile(r'[a-z0-9]+(?:-[a-z0-9]+)*')
_PAGE = re.compile(r'0|[1-9][0-9]*')
_DATE = re.compile(r'\d{4}-\d{2}-\d{2}')

# 엔진 결과는 완전히 같은 입력(카탈로그 개정·기준일·봉 digest)에만 재사용한다.
# checkedAt이나 엔진 오류는 캐시하지 않으므로 확정 검증과 불변 개정을 해치지 않는다.
_CACHE = OrderedDict()
_CACHE_LOCK = Lock()
_CACHE_MAX = 32
_REPLIES = Replies()


class RequestError(Exception):
    def __init__(self, status, reason):
        super().__init__(reason)
        self.status = status
        self.reason = reason


def reset_cache():
    with _CACHE_LOCK:
        _CACHE.clear()
    _session_window.cache_clear()
    _REPLIES.clear()


def _digest(value):
    raw = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':'),
                     allow_nan=False).encode()
    return sha256(raw).hexdigest()


def _aware(now=None):
    return screener_data._aware(now or datetime.now(timezone.utc))


def _date_text(value):
    if not isinstance(value, str) or not _DATE.fullmatch(value):
        return False
    try:
        date.fromisoformat(value)
    except ValueError:
        return False
    return True


def _trim_dated(value, basis, allowed=None):
    """중첩 날짜 자료도 절단한다. 차트 표식은 실제 남은 봉에만 붙인다."""
    if isinstance(value, list):
        return [trimmed for item in value
                if (trimmed := _trim_dated(item, basis, allowed)) is not None]
    if isinstance(value, dict):
        for key in ('time', 'date', 'asOf'):
            if key not in value:
                continue
            stamp = value[key]
            if (not _date_text(stamp) or stamp > basis
                    or allowed is not None and stamp not in allowed):
                return None
        return {key: _trim_dated(item, basis, allowed) for key, item in value.items()}
    return value


def _fetched_at(frame, now):
    if not isinstance(frame, dict):
        return None
    value = frame.get('fetchedAt')
    if not isinstance(value, str):
        return None
    try:
        stamp = screener_data._aware(value)
    except (ValueError, TypeError, OverflowError):
        return None
    # 원천 조회 시각은 현재 시각 이하여야 한다. 미래 값은 표시하지 않는다.
    if stamp > now:
        return None
    return value


def _verified_frame(row, as_of, *, owned=False):
    """같은 확정일의 전체 복기 자료만 허용한다. 다른 날짜로 대체하지 않는다."""
    if (not isinstance(row, dict) or row.get('status') != 'ready'
            or row.get('expectedDate') != as_of):
        return None
    frame = row.get('frame')
    if not isinstance(frame, dict) or frame.get('symbol') != row.get('symbol'):
        return None
    return _review_frame(frame, as_of, owned=owned)


def _review_frame(frame, as_of, *, owned=False):
    """확정일·실제 마지막 봉을 일치시키고 전체 이력의 봉/표식을 함께 자른다."""
    if (not isinstance(frame, dict) or not _date_text(as_of)
            or frame.get('lastConfirmedTime') != as_of
            or frame.get('source') != 'yfinance' or frame.get('tf', 'D') != 'D'):
        return None
    candles = frame.get('candles')
    if not isinstance(candles, list) or not candles:
        return None
    dates = [bar.get('time') if isinstance(bar, dict) else None for bar in candles]
    if any(not _date_text(day) for day in dates) or dates != sorted(set(dates)):
        return None
    indexes = {index for index, day in enumerate(dates) if day <= as_of}
    if not indexes or dates[max(indexes)] != as_of:
        return None
    # frames()가 요청 전용 사본을 반환한다. 외부에서 직접 검증할 때만 전체를 복사한다.
    out = dict(frame) if owned else deepcopy(frame)
    out['candles'] = [bar for index, bar in enumerate(out['candles']) if index in indexes]
    allowed = {bar['time'] for bar in out['candles']}
    out['basis'] = as_of
    state = out.get('state')
    if isinstance(state, list):
        # signals.frame의 state는 날짜 없는 봉별 배열이다. 날짜가 있는 자료는
        # 배열 길이가 아닌 실제 봉 날짜로 자르며 혼합 배열도 원래 위치를 쓴다.
        trimmed_state = []
        for index, item in enumerate(state):
            dated = isinstance(item, dict) and any(
                key in item for key in ('time', 'date', 'asOf'))
            if dated:
                trimmed = _trim_dated(item, as_of, allowed)
                if trimmed is not None:
                    trimmed_state.append(trimmed)
            elif index in indexes:
                # 결측 상태도 위치를 차지한다. 제거하면 이후 봉과 어긋난다.
                trimmed_state.append(_trim_dated(item, as_of, allowed))
        out['state'] = trimmed_state
    for key in ('states', 'lines', 'marks'):
        if key in out:
            out[key] = _trim_dated(out[key], as_of, allowed)
    try:
        json.dumps(out, ensure_ascii=False, allow_nan=False)
    except (TypeError, ValueError, OverflowError):
        return None
    return out


def _stable_metadata(value):
    """원천 정정 내용은 보존하고 확인/수집 시각과 저장 식별자는 제외한다."""
    if isinstance(value, list):
        return [_stable_metadata(item) for item in value]
    if isinstance(value, dict):
        return {key: _stable_metadata(item) for key, item in value.items()
                if key not in _VOLATILE_FRAME_KEYS}
    return value


def _row_digest(row, as_of, *, prepared=False):
    if not isinstance(row, dict):
        return None
    frame_digest = None
    frame = (row.get('frame') if row.get('status') == 'ready' else None) if prepared else _verified_frame(row, as_of)
    if frame is not None:
        # marketSession은 현재 장 상태/checkedAt, snapshotId는 수집 시각,
        # dataRevision은 미래 봉까지 담는다. 사용 이력과 판단 근거를 직접 묶는다.
        keys = ('symbol', 'source', 'tf', 'lastConfirmedTime', 'candles', 'state',
                'states', 'lines', 'marks', 'dailyBasisMeta', 'dataWarnings',
                'calculationVersion', 'confirmedPolicy', 'correction',
                'corrections', 'correctionHistory')
        safe = {key: frame[key] for key in keys if key in frame}
        for key in ('correction', 'corrections', 'correctionHistory'):
            if key in safe:
                safe[key] = _trim_dated(safe[key], as_of)
        basis_meta = safe.pop('dailyBasisMeta', None)
        if isinstance(basis_meta, dict) and basis_meta.get('basisTime') == as_of:
            # 프런트도 같은 확정일의 가격 기준만 판단 자료로 넘긴다.
            safe['dailyBasisMeta'] = deepcopy(basis_meta)
            session = safe['dailyBasisMeta'].get('session')
            if isinstance(session, dict):
                safe['dailyBasisMeta']['session'] = {
                    key: session[key] for key in ('calendar', 'tz') if key in session}
        try:
            frame_digest = _digest(_stable_metadata(safe))
        except (TypeError, ValueError, OverflowError):
            frame_digest = 'invalid-frame'
    return [row.get('symbol'), row.get('status'), row.get('reason'),
            row.get('expectedDate'), frame_digest]


def _snapshot_revision(catalog, as_of, rows, codes, *, prepared=False):
    """기준일·카탈로그/계산 버전·관련 원천 개정과 누락 상태로 만든다.

    checkedAt과 fetchedAt은 넣지 않는다. 조회 시각만 바뀐 경우 새 자료로
    취급하지 않기 위해서다.
    """
    payload = dict(catalogRevision=catalog.revision, asOf=as_of, source='yfinance',
                   engineVersion=sector_screener.ENGINE_VERSION,
                   rows=[_row_digest(rows.get(code), as_of, prepared=prepared) for code in codes])
    return 'snapshot-' + _digest(payload)[:16]


def _blank_row(code, as_of=None, reason='no-saved-frame', status='missing'):
    return dict(symbol=code, status=status, expectedDate=as_of,
                frame=None, reason=reason)


def _read_rows(codes, provider, now, as_of, shared=None):
    try:
        saved = screener_data.frames(codes, provider=provider, now=now, shared=shared)
    except Exception:
        return {code: _blank_row(code, as_of, 'saved-frame-unreadable', 'cache-error')
                for code in codes}
    rows = {}
    if isinstance(saved, dict):
        for item in saved.get('rows') or ():
            if not isinstance(item, dict) or item.get('symbol') not in codes:
                continue
            try:
                json.dumps(item, ensure_ascii=False, allow_nan=False)
            except (TypeError, ValueError, OverflowError):
                rows[item['symbol']] = _blank_row(item['symbol'], as_of,
                                                 'invalid-saved-frame', 'cache-error')
            else:
                rows[item['symbol']] = dict(item)
    for code in codes:
        rows.setdefault(code, _blank_row(code, as_of))
    return rows


@lru_cache(maxsize=8)
def _session_window(as_of):
    # 설치한 XNYS 달력의 과거 64개 라벨만 고정한다. 현재 기대일·장 상태는 매 요청 확인한다.
    return sector_screener._sessions(as_of)


def _calendar(now):
    try:
        as_of = screener_data.expected_date('IWM', now)
        sessions = _session_window(as_of)
        if len(sessions) != 64:
            raise ValueError('window-short')
        return as_of, sessions
    except Exception:
        return None, []


def _prepare_rows(rows, codes, as_of, sessions, etf_symbols,
                  member_limit=sector_screener.MEMBER_HISTORY):
    """ETF/IWM은 64거래일 창, 개별 주식은 전략용 이력을 검증해 엔진 입력을 만든다."""
    bars = {}
    for code in codes:
        row = rows[code]
        if as_of is None:
            row.update(status='calendar', reason='calendar-unavailable',
                       expectedDate=None, frame=None)
            bars[code] = []
            continue
        if row.get('status') == 'ready':
            frame = _verified_frame(row, as_of, owned=True)
            if frame is None:
                row.update(status='unconfirmed', reason='confirmed-frame-mismatch', frame=None)
                bars[code] = []
                continue
            row['frame'] = frame
        observation = code == sector_catalog.BENCHMARK or code in etf_symbols
        bars[code] = sector_screener._bars(
            row, as_of, sessions, observation=observation,
            limit=None if observation else member_limit)
    return bars


def _metric_status(data_status, value, engine_status, benchmark_status, as_of):
    """dataStatus와 별개로 비교 계산의 가용성만 판단한다.

    저장 자료가 아직 없거나 오래된 경우는 다시 준비하면 풀리는 `pending`이고,
    엔진 미설치·실행 실패·지원하지 않는 공급처처럼 이 요청으로 풀리지 않는
    경우만 `unavailable`이다. 둘을 `missing` 하나로 합치지 않는다.
    """
    if value is not None:
        if value.get('state') == 'insufficient':
            return 'pending', 'insufficient-window'
        return 'ready', None
    if as_of is None:
        return 'unavailable', 'calendar-unavailable'
    if data_status != 'ready':
        if data_status in ('missing', 'calendar', 'stale', 'unconfirmed',
                           'insufficient', 'calendar-gap'):
            return 'pending', None
        return 'unavailable', None
    if benchmark_status != 'ready':
        return 'pending', 'benchmark-unavailable'
    if engine_status in ('unavailable', 'error'):
        return 'unavailable', engine_status
    return 'pending', 'engine-not-run'


def _engine_stamp():
    try:
        return market_cache.file_stamp(sector_screener.ENGINE)
    except OSError:
        return None


def _execute(request, catalog):
    key = (catalog.revision, request['asOf'],
           sector_screener.ENGINE_VERSION, _engine_stamp(), _digest(request))
    with _CACHE_LOCK:
        hit = _CACHE.get(key)
        if hit is not None:
            _CACHE.move_to_end(key)
            return deepcopy(hit), None
    try:
        value = sector_screener._run(request)
    except sector_screener.EngineError as error:
        return None, error
    except sector_screener.RequestError as error:
        # 엔진 혼잡은 HTTP 429와 재시도 시점으로 전달한다. 다른 실행 오류와 섞지 않는다.
        raise RequestError(error.status, error.reason) from None
    with _CACHE_LOCK:
        _CACHE[key] = deepcopy(value)
        _CACHE.move_to_end(key)
        while len(_CACHE) > _CACHE_MAX:
            _CACHE.popitem(last=False)
    return value, None


def _overall_engine(requests, catalog):
    """요청별 결과를 합쳐 engineStatus와 관측값을 만든다."""
    if not requests:
        return 'not-needed', None, [], []
    values, statuses, errors, reason = [], [], [], None
    for request in requests:
        value, error = _execute(request, catalog)
        errors.append(error)
        if error is not None:
            statuses.append(error.status)
            reason = error.reason
            values.append(None)
        else:
            statuses.append('ready')
            values.append(value)
    if all(status == 'ready' for status in statuses):
        return 'ready', reason, values, errors
    if any(status == 'ready' for status in statuses):
        return 'partial', reason, values, errors
    status = statuses[0] if statuses else 'error'
    return status, reason, values, errors


def _node_summary(catalog, node):
    return dict(id=node.id, kind=node.kind, parentId=node.parent_id, name=node.name,
                etfSymbol=node.etf_symbol, aliases=list(node.aliases),
                memberCount=catalog.member_count(node.id))


def catalog_payload(catalog=None):
    catalog = catalog or sector_catalog.load()
    nodes = []
    for item in sorted(catalog.nodes, key=lambda node: node.order):
        entry = _node_summary(catalog, item)
        entry['order'] = item.order
        if item.parent_relation is not None:
            entry['parentRelation'] = item.parent_relation
        if item.identity_url is not None:
            entry['identitySource'] = dict(url=item.identity_url,
                                           checkedOn=item.identity_checked_on)
        nodes.append(entry)
    return dict(schema=SCHEMA, mode='catalog', catalogRevision=catalog.revision,
                benchmarkSymbol=catalog.benchmark, nodes=nodes)


def overview(provider='yfinance', now=None, *, catalog=None, shared=None, _reply_rows=None):
    catalog = catalog or sector_catalog.load()
    now = _aware(now)
    as_of, sessions = _calendar(now)
    sectors = catalog.sector_nodes()
    industries = catalog.etf_nodes()
    codes = [catalog.benchmark]
    for node in (*sectors, *industries):
        if node.etf_symbol not in codes:
            codes.append(node.etf_symbol)
    rows = _read_rows(codes, provider, now, as_of, shared)
    etf_symbols = {node.etf_symbol for node in (*sectors, *industries)}
    bars = _prepare_rows(rows, codes, as_of, sessions, etf_symbols)
    if _reply_rows is not None:
        _reply_rows.extend(rows.values())
    benchmark_status = rows[catalog.benchmark]['status']
    requests = []
    if as_of is not None and bars.get(catalog.benchmark):
        sector_codes = [node.etf_symbol for node in sectors if bars.get(node.etf_symbol)]
        if sector_codes:
            requests.append(dict(op='sectors', asOf=as_of, benchmark=catalog.benchmark,
                                 bars={catalog.benchmark: bars[catalog.benchmark],
                                       **{code: bars[code] for code in sector_codes}}))
        industry_codes = [node.etf_symbol for node in industries if bars.get(node.etf_symbol)]
        if industry_codes:
            requests.append(dict(op='sectors', asOf=as_of, benchmark=catalog.benchmark,
                                 bars={catalog.benchmark: bars[catalog.benchmark],
                                       **{code: bars[code] for code in industry_codes}}))
    engine_status, engine_reason, values, errors = _overall_engine(requests, catalog)
    observations = {}
    failed_symbols = {}
    for request, value, error in zip(requests, values, errors):
        if value is None:
            failed_symbols.update({code: error for code in request['bars']
                                   if code != catalog.benchmark})
            continue
        for item in value.get('sectors', ()):
            observations[item['symbol']] = item

    def entry(node, row):
        status = row.get('status') or 'missing'
        value = observations.get(node.etf_symbol)
        error = failed_symbols.get(node.etf_symbol)
        entry_engine = error.status if error else engine_status
        metric, metric_reason = _metric_status(status, value, entry_engine,
                                               benchmark_status, as_of)
        return dict(id=node.id, symbol=node.etf_symbol, name=node.name,
                    dataStatus=status, reason=row.get('reason') or (
                        error.reason if error else metric_reason),
                    fetchedAt=_fetched_at(row.get('frame'), now),
                    metricStatus=metric, value=value,
                    memberCount=catalog.member_count(node.id))

    payload = dict(
        schema=SCHEMA, mode='overview', catalogRevision=catalog.revision,
        snapshotRevision=_snapshot_revision(catalog, as_of, rows, codes, prepared=True),
        asOf=as_of, checkedAt=now.isoformat(), source='yfinance',
        benchmark=dict(symbol=catalog.benchmark, dataStatus=benchmark_status),
        sectors=[entry(node, rows[node.etf_symbol]) for node in sectors],
        industryEtfs=[entry(node, rows[node.etf_symbol]) for node in industries],
        engineStatus=engine_status)
    if engine_reason:
        payload['engineReason'] = engine_reason
    return payload


def _page_bounds(total, page):
    if type(page) is not int or page < 0 or page > MAX_PAGE:
        raise RequestError(400, 'invalid-page')
    if total == 0:
        if page != 0:
            raise RequestError(400, 'page-out-of-range')
        return 0, 0
    last = (total - 1) // PAGE_SIZE
    if page > last:
        raise RequestError(400, 'page-out-of-range')
    start = page * PAGE_SIZE
    return start, min(start + PAGE_SIZE, total)


def _node_assets(catalog, node):
    assets = list(catalog.assets(node.id))
    if node.kind == 'industry':
        members = catalog.members(node.id)
        groups = [dict(name=node.name, symbols=[item.symbol for item in members])] if members else []
    else:
        groups = list(catalog.groups(node.id))
    return assets, groups


def _etf_payload(symbol, row, observation, now, as_of, engine_status, benchmark_status,
                 engine_reason=None):
    if symbol is None:
        return dict(symbol=None, dataStatus='not-applicable',
                    reason='no-representative-etf', fetchedAt=None,
                    metricStatus='not-applicable', value=None, reviewFrame=None)
    status = (row or {}).get('status') or 'missing'
    reason = (row or {}).get('reason')
    # _prepare_rows를 통과해 최종 상태까지 ready인 행만 복기에 쓴다.
    frame = row.get('frame') if status == 'ready' else None
    metric, metric_reason = _metric_status(status, observation, engine_status,
                                           benchmark_status, as_of)
    if metric == 'unavailable' and engine_reason and status == 'ready':
        metric_reason = engine_reason
    return dict(symbol=symbol, dataStatus=status, reason=reason or metric_reason,
                fetchedAt=_fetched_at((row or {}).get('frame'), now),
                metricStatus=metric, value=observation, reviewFrame=frame)


def node_payload(node_id, page=0, provider='yfinance', now=None, *, catalog=None, shared=None, _reply_rows=None):
    catalog = catalog or sector_catalog.load()
    node = catalog.node(node_id)
    if node is None:
        raise RequestError(404, 'unknown-node')
    now = _aware(now)
    as_of, sessions = _calendar(now)
    assets, groups = _node_assets(catalog, node)
    total = len(assets)
    start, end = _page_bounds(total, page)
    page_assets = assets[start:end]
    node_etf = node.etf_symbol
    codes = [catalog.benchmark]
    if node_etf and node_etf not in codes:
        codes.append(node_etf)
    for asset in assets:
        if asset['symbol'] not in codes:
            codes.append(asset['symbol'])
    rows = _read_rows(codes, provider, now, as_of, shared)
    etf_symbols = {item.etf_symbol for item in catalog.sector_nodes()}
    etf_symbols.update(item.etf_symbol for item in catalog.etf_nodes())
    bars = _prepare_rows(rows, codes, as_of, sessions, etf_symbols,
                         sector_screener.member_history_limit(len(assets)))
    if _reply_rows is not None:
        _reply_rows.extend(rows.values())
    benchmark_status = rows[catalog.benchmark]['status']
    request = None
    bundle_sector = node_etf
    if bundle_sector is None and node.parent_id:
        parent = catalog.node(node.parent_id)
        bundle_sector = parent.etf_symbol if parent else None
    if as_of is not None and node_etf and bars.get(catalog.benchmark) and bars.get(node_etf):
        request = dict(op='observe', asOf=as_of, benchmark=catalog.benchmark,
                       sectorSymbols=[node_etf],
                       bars={catalog.benchmark: bars[catalog.benchmark],
                             node_etf: bars[node_etf]}, bundles={})
        if groups:
            request['bundles'][node_etf] = groups
            for asset in assets:
                request['bars'][asset['symbol']] = bars.get(asset['symbol'], [])
    elif (as_of is not None and groups and bundle_sector
          and any(bars.get(asset['symbol']) for asset in assets)):
        # 등록 표본이 하나도 준비되지 않았으면 빈 symbols 그룹을 보내지 않는다.
        request = dict(op='bundle', asOf=as_of, benchmark=catalog.benchmark,
                       sector=bundle_sector, groups=groups,
                       bars={asset['symbol']: bars.get(asset['symbol'], [])
                             for asset in assets})
    bundle_reason = None
    if request is not None and groups:
        request_size = len((json.dumps(request, ensure_ascii=False, allow_nan=False,
                                      separators=(',', ':')) + '\n').encode())
        if (len(groups) > 20 or total > sector_screener.MAX_MEMBERS
                or request_size > sector_screener.MAX_INPUT):
            bundle_reason = 'bundle-input-too-large'
            # 전체 참여도만 격리한다. ETF 비교 및 선택 페이지의 종목표는 유지한다.
            if request['op'] == 'observe':
                request = dict(request, bundles={}, bars={
                    code: request['bars'][code] for code in (catalog.benchmark, node_etf)})
            else:
                request = None
    engine_status, engine_reason, bundle, observation, focus = (
        'not-needed', None, None, None, False)
    if request is not None:
        try:
            value, error = _execute(request, catalog)
        except RequestError:
            raise
        if error is not None:
            engine_status, engine_reason = error.status, error.reason
        else:
            engine_status = 'ready'
            if request['op'] == 'observe':
                observation = dict(value['sectors'][0])
                bundle = observation.pop('bundle', None)
                focus = node_etf in value.get('focus', ())
            else:
                bundle = value
    summary = bundle.get('summary') if isinstance(bundle, dict) else None
    # 계산을 실행할 수 없었던 것과 실제로 평가할 등록 종목이 0개인 것은 다르다.
    evaluated = summary['evaluated'] if summary is not None else (
        None if total and (bundle_reason or engine_reason) else 0)
    members = dict(relation='editorial-sample', registered=total, evaluated=evaluated,
                   breadth=(summary or {}).get('breadth') if summary else None,
                   breadthChange=(summary or {}).get('breadthChange') if summary else None,
                   spread=(summary or {}).get('spread') if summary else None)
    parent = catalog.node(node.parent_id) if node.parent_id else None
    path = ([parent.id] if parent else []) + [node.id]
    payload = dict(
        schema=SCHEMA, mode='node', catalogRevision=catalog.revision,
        snapshotRevision=_snapshot_revision(catalog, as_of, rows, codes, prepared=True),
        asOf=as_of, checkedAt=now.isoformat(), source='yfinance',
        node=dict(id=node.id, parentId=node.parent_id, kind=node.kind,
                  name=node.name, etfSymbol=node.etf_symbol),
        path=path,
        benchmark=dict(symbol=catalog.benchmark, dataStatus=benchmark_status),
        engineStatus=engine_status,
        etf=_etf_payload(node_etf, rows.get(node_etf), observation, now, as_of,
                         engine_status, benchmark_status, engine_reason),
        children=[_node_summary(catalog, child) for child in catalog.children(node.id)]
                 if node.kind == 'sector' else [],
        groups=groups, assets=page_assets,
        rows=[rows[asset['symbol']] for asset in page_assets],
        members=members,
        page=dict(index=page, size=PAGE_SIZE, total=total),
        bundle=bundle, focus=bool(focus))
    if bundle_reason:
        payload.update(bundleStatus='unavailable', bundleReason=bundle_reason)
    if engine_reason:
        payload['engineReason'] = engine_reason
    return payload


def _parse_node_query(query):
    if not query:
        raise RequestError(400, 'invalid-query')
    args = parse_qs(query, keep_blank_values=True)
    if set(args) - {'id', 'page'} or 'id' not in args or len(args['id']) != 1:
        raise RequestError(400, 'invalid-query')
    node_id = args['id'][0]
    if not isinstance(node_id, str) or not 1 <= len(node_id) <= MAX_NODE_ID \
            or not _NODE_ID.fullmatch(node_id):
        raise RequestError(400, 'invalid-node-id')
    pages = args.get('page', ['0'])
    if len(pages) != 1 or not isinstance(pages[0], str) or not _PAGE.fullmatch(pages[0]):
        raise RequestError(400, 'invalid-page')
    page = int(pages[0])
    if page > MAX_PAGE:
        raise RequestError(400, 'invalid-page')
    return node_id, page


def _reply_key(node_id, page, provider, now, catalog, shared):
    """고정 TTL이 아니라 이번 요청의 출처·달력·장 경계·관련 저장본을 다시 확인한다."""
    if provider != 'yfinance':
        return None
    if node_id is None:
        codes = [catalog.benchmark, *(n.etf_symbol for n in (*catalog.sector_nodes(), *catalog.etf_nodes()))]
    else:
        node = catalog.node(node_id)
        if node is None:
            return None
        codes = [catalog.benchmark, *([node.etf_symbol] if node.etf_symbol else []),
                 *catalog.member_symbols(node_id)]
    as_of, sessions = _calendar(now)
    if not as_of:
        return None
    session = screener_data.market_session('IWM', now=now, source=provider)
    if session['state'] == 'unknown' or any(screener_data._market(code)[0] != 'US' for code in codes):
        return None
    try:
        stamp = screener_data.publication_stamp(codes, shared=shared)
    except Exception:
        # 확인용 연결 오류를 비어 있는 저장소와 혼동하지 않는다. 정식 읽기 경로로 복귀한다.
        return None
    return (catalog.revision, catalog.digest, node_id, page, provider, as_of, tuple(sessions),
            tuple(sorted((k, v) for k, v in session.items() if k != 'checkedAt')),
            sector_screener.ENGINE_VERSION, _engine_stamp(), stamp)


def _reusable(payload, rows):
    # 요약 응답에는 IWM 사유·다른 페이지의 종목 상태가 없으므로 실제 검사한 행을 본다.
    if not payload.get('asOf') or payload.get('engineStatus') not in ('ready', 'not-needed'):
        return False
    if payload.get('bundleReason') or (payload['mode'] == 'node' and
                                      payload['page']['total'] != len(payload['rows'])):
        return False
    return bool(rows) and all(row.get('status') == 'ready' or (
        row.get('status') == 'missing' and row.get('reason') == 'no-saved-frame'
        and row.get('frame') is None) for row in rows)


def handle(handler, provider_choice):
    target = urlsplit(handler.path)
    if target.path not in ROUTES:
        return False
    headers = [('Cache-Control', 'no-store')]
    try:
        if handler.command != 'GET':
            raise RequestError(405, 'method-not-allowed')
        if len(target.query) > MAX_QUERY:
            raise RequestError(414, 'query-too-long')
        send_bytes = getattr(handler, '_send_json_bytes', None)
        key = body = parts = payload = None
        if target.path == ROUTES[0]:
            if target.query:
                raise RequestError(400, 'invalid-query')
            payload = catalog_payload()
        else:
            if target.path == ROUTES[1]:
                if target.query:
                    raise RequestError(400, 'invalid-query')
                node_id, page = None, 0
            else:
                node_id, page = _parse_node_query(target.query)
            provider, now = provider_choice('D'), _aware()
            catalog = sector_catalog.load()
            # 키 검사 때와 실제 행을 읽을 때에 같은 목록·저장소를 쓴다.
            shared = (provider == 'yfinance' and market_cache.enabled()) if send_bytes else None
            if send_bytes:
                key = _reply_key(node_id, page, provider, now, catalog, shared)
                if key is not None:
                    body = _REPLIES.get(key, now)
            if body is None:
                rows = [] if key is not None else None
                opts = dict(provider=provider, now=now, catalog=catalog, shared=shared, _reply_rows=rows)
                payload = overview(**opts) if node_id is None else node_payload(node_id, page, **opts)
                if key is not None and _reusable(payload, rows):
                    # 읽는 동안 바뀐 저장본으로 이전 키를 채우지 않는다. 목록·저장 모드는 요청에 고정했다.
                    if key == _reply_key(node_id, page, provider, now, catalog, shared):
                        try:
                            parts = clock_parts(payload)
                        except ValueError:
                            pass
                        else:
                            body = now.isoformat().encode('ascii').join(parts)
        if body is None:
            body = json.dumps(payload, ensure_ascii=False, allow_nan=False).encode()
        if len(body) > MAX_RESPONSE:
            raise RequestError(503, 'response-too-large')
        if parts is not None:
            _REPLIES.put(key, now, parts)
        if send_bytes:
            send_bytes(200, body, headers)
        else:
            handler._send_json(200, payload, headers)
    except sector_catalog.CatalogError as error:
        handler._send_json(503, dict(error='catalog-invalid', kind='catalog-invalid',
                                     reason=error.reason), headers)
    except RequestError as error:
        if error.status == 429:
            headers.append(('Retry-After', '3'))
        handler._send_json(error.status, dict(error=error.reason, kind=error.reason),
                           headers)
    except Exception:
        handler._send_json(503, dict(error='sector-explorer-unavailable',
                                     kind='sector-explorer-unavailable'), headers)
    return True
