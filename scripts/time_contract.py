"""Source collection times and official market-session judgment metadata."""
import math
from time import time as _now

CONFIRM_BUFFER_MIN = 30

from calendar import monthrange
from datetime import date, datetime, timedelta, timezone
from zoneinfo import ZoneInfo
from threading import RLock
import toss_market
from intraday_timeframes import is_intraday, minutes as intraday_minutes

_CALENDAR_CACHE = {}
_CALENDAR_LOCK = RLock()
_CALENDAR_TZ = {'KR': 'Asia/Seoul', 'US': 'America/New_York'}


def _aware(value):
    result = datetime.fromisoformat(value.replace("Z", "+00:00")) if isinstance(value, str) else value
    if not isinstance(result, datetime) or result.tzinfo is None:
        raise ValueError("timezone-required")
    return result.astimezone(timezone.utc)


def _market(code):
    if code.endswith("-USD"):
        return "continuous", "UTC"
    if code.endswith((".KS", ".KQ")) or code in ("^KS11", "^KQ11"):
        return "KR", "Asia/Seoul"
    return "US", "America/New_York"


def _calendar_ttl(market, query_date):
    # Historical exchange sessions are immutable; keep them much longer than the
    # live "today" window so H4 backfill annotation does not refetch every day.
    today = datetime.fromtimestamp(_now(), timezone.utc).astimezone(ZoneInfo(_CALENDAR_TZ[market])).date().isoformat()
    return 60 if query_date >= today else 86400


def _calendar_source(source=None):
    """명시 원천을 우선하고 생략한 기존 호출만 설정 기반으로 선택한다."""
    if source is None:
        return 'toss' if toss_market.enabled() else 'exchange-calendar'
    if source in ('yfinance', 'yahoo', 'exchange-calendar'):
        return 'exchange-calendar'
    if source == 'toss':
        return 'toss'
    raise ValueError('unsupported-session-source')


def calendar_days(market, query_date, source=None):
    """Yahoo는 정규장, Toss는 통합 세션이며 원천 간 대체하지 않는다."""
    date.fromisoformat(query_date)
    selected = _calendar_source(source)
    with _CALENDAR_LOCK:
        # 명시 Toss 요청은 미설정 상태에서 이전 캐시나 정규장을 재사용하지 않는다.
        if selected == 'toss' and not toss_market.enabled():
            raise ValueError('toss-calendar-unconfigured')
        key = (market, query_date, selected)
        hit = _CALENDAR_CACHE.get(key)
        if hit and 0 <= _now() - hit[0] < _calendar_ttl(market, query_date):
            return hit[1]
        if selected == 'exchange-calendar':
            from exchange_sessions import calendar_days as regular_days
            days = regular_days(market, query_date)
            if len(_CALENDAR_CACHE) >= 1024:
                _CALENDAR_CACHE.pop(next(iter(_CALENDAR_CACHE)))
            _CALENDAR_CACHE[key] = (_now(), days)
            return days
        reply = toss_market.CLIENT.get("/api/v1/market-calendar/" + market, date=query_date)
        days = {}
        for role in ("today", "previousBusinessDay", "nextBusinessDay"):
            day = reply[role]
            day_date = date.fromisoformat(day["date"]).isoformat()
            sessions = day["integrated"] if market == "KR" else day
            intervals = []
            if sessions is not None:
                names = ("preMarket", "regularMarket", "afterMarket")
                if market == "US":
                    names = ("dayMarket",) + names
                for name in names:
                    item = sessions[name]
                    if item is None:
                        continue
                    start, end = _aware(item["startTime"]), _aware(item["endTime"])
                    if start >= end:
                        raise ValueError("invalid-calendar-interval")
                    intervals.append((start, end))
            if day_date in days:
                raise ValueError("duplicate-calendar-date")
            days[day_date] = tuple(sorted(intervals))
        if reply["today"]["date"] != query_date:
            raise ValueError("calendar-date-mismatch")
        if not reply["previousBusinessDay"]["date"] < query_date < reply["nextBusinessDay"]["date"]:
            raise ValueError("calendar-date-order")
        if len(_CALENDAR_CACHE) >= 1024:
            _CALENDAR_CACHE.pop(next(iter(_CALENDAR_CACHE)))
        _CALENDAR_CACHE[key] = (_now(), days)
        return days


def market_session(code, now=None, source=None):
    """원천별 시장 상태. source 생략 시에만 기존 설정 기반 동작을 유지한다."""
    now = _aware(now or datetime.now(timezone.utc))
    market, tz = _market(code)
    today = now.astimezone(ZoneInfo(tz)).date().isoformat()
    result = dict(state="unknown", market=market, sessionDate=None,
                  checkedAt=now.isoformat(), nextTransitionAt=None, lastSessionEnd=None,
                  source='unknown', scope='unknown')
    if market == "continuous":
        return {**result, "state": "open", "sessionDate": today,
                "source": "continuous", "scope": "continuous"}
    try:
        selected = _calendar_source(source)
        result.update(source=selected, scope='integrated' if selected == 'toss' else 'regular')
        days = calendar_days(market, today, source=selected)
        boundaries = sorted({t for intervals in days.values() for pair in intervals for t in pair})
        result["nextTransitionAt"] = next((t.isoformat() for t in boundaries if t > now), None)
        completed = [max(end for _, end in intervals) for intervals in days.values()
                     if intervals and max(end for _, end in intervals) <= now]
        result["lastSessionEnd"] = max(completed).isoformat() if completed else None
        for session_date, intervals in sorted(days.items()):
            if any(start <= now < end for start, end in intervals):
                return {**result, "state": "open", "sessionDate": session_date}
        for session_date, intervals in sorted(days.items()):
            if intervals and min(start for start, _ in intervals) <= now < max(end for _, end in intervals):
                return {**result, "state": "break", "sessionDate": session_date}
        previous = [d for d, intervals in days.items() if intervals and max(e for _, e in intervals) <= now]
        return {**result, "state": "closed", "sessionDate": max(previous) if previous else today}
    except (ValueError, TypeError, KeyError, AttributeError, toss_market.TossError):
        return result


def ttl_cache(ttl: float, maxsize: int = 64):
    """(값, 캐시메타) 반환. force=True면 TTL 무시하고 원천 재조회.
    메타: cacheHit/cacheAge(초)/expiresAt(서버 epoch초)."""
    def deco(fn):
        store = {}

        def wrap(code, force=False):
            t = _now()
            hit = store.get(code)
            if hit and not force and t - hit[0] < ttl:
                return hit[1], {"cacheHit": True, "cacheAge": round(t - hit[0], 1),
                                "expiresAt": hit[0] + ttl}
            v = fn(code)
            if len(store) >= maxsize:
                store.pop(next(iter(store)))
            store[code] = (t, v)
            return v, {"cacheHit": False, "cacheAge": 0.0, "expiresAt": t + ttl}

        wrap.ttl = ttl
        return wrap

    return deco


def _utcnow_iso() -> str:
    from datetime import datetime, timezone
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def confirmation_at(code, tz, candle_time, tf, source=None):
    """Earliest time candidate may be used, subject to a later source fetch."""
    market, _ = _market(code)
    if is_intraday(tf):
        start = datetime.fromtimestamp(float(candle_time), timezone.utc)
        end = start + timedelta(minutes=intraday_minutes(tf))
        day = start.astimezone(ZoneInfo(tz)).date()
    else:
        day = date.fromisoformat(str(candle_time)[:10])
        if tf == "W" and day.weekday() != 4:
            raise ValueError("weekly-label-must-be-friday")
        if tf == "M":
            # 월봉 라벨은 해당 월의 마지막 달력일로 고정한다. 실제 봉 종료 시각
            # (마지막 거래 세션 종료)은 아래에서 따로 구하며 라벨과 구분한다.
            if monthrange(day.year, day.month)[1] != day.day:
                raise ValueError("monthly-label-must-be-month-end")
            if market == "continuous":
                first = (day.replace(day=1) + timedelta(days=32)).replace(day=1)
                end = datetime.combine(first, datetime.min.time(), timezone.utc)
        if not (tf == "M" and market == "continuous"):
            end = datetime.combine(day + timedelta(days=1), datetime.min.time(), timezone.utc)
    if market != "continuous":
        days = calendar_days(market, day.isoformat(), source=source)
        if tf == "W":
            monday = day - timedelta(days=4)
            candidates = [d for d, intervals in days.items()
                          if monday.isoformat() <= d <= day.isoformat() and intervals]
            if not candidates:
                raise ValueError("weekly-session-unknown")
            intervals = days[max(candidates)]
        elif is_intraday(tf):
            # Extended sessions may cross midnight; use the containing trading day.
            matching = [v for v in days.values() if any(s <= start < e for s, e in v)]
            if not matching:
                raise ValueError("bucket-session-unknown")
            intervals = matching[0]
        elif tf == "M":
            # 해당 월의 마지막 거래 세션 종료를 사용한다. 조회 창에 월말이 없어도
            # 같은 달·라벨 이전 거래일 중 가장 늦은 종료를 쓴다. 없으면 보류다.
            # 아래 공유 꼬리가 session_end만 읽으므로 (라벨, 종료) 형태로 전달한다.
            month = day.isoformat()[:7]
            ends = [e for d, intervals in days.items()
                    if d[:7] == month and d <= day.isoformat() for _, e in intervals]
            if not ends:
                raise ValueError("monthly-session-unknown")
            intervals = [(day.isoformat(), max(ends))]
        else:
            intervals = days[day.isoformat()]
        if not intervals:
            raise ValueError("no-trading-session")
        session_end = max(e for _, e in intervals)
        end = min(end, session_end) if is_intraday(tf) else session_end
    return end + timedelta(minutes=CONFIRM_BUFFER_MIN)


def bar_confirmed(code: str, tz: str, last_t, tf: str, now=None, source=None) -> bool:
    """Time candidate only; judgment_metadata additionally requires source refresh."""
    try:
        return _aware(now or datetime.now(timezone.utc)) >= confirmation_at(code, tz, last_t, tf, source=source)
    except (ValueError, TypeError, KeyError, OverflowError, OSError, toss_market.TossError):
        return False


def judgment_metadata(out, code, tz, tf, now=None, session=None):
    """Shallow-copy frame metadata; never mutate cached payload or candle arrays."""
    result = dict(out)
    now = _aware(now or datetime.now(timezone.utc))
    source = out.get('source')
    if session is not None and source is not None:
        # 외부에서 재사용한 세션도 명시 원천과 일치해야 한다.
        try:
            expected = 'continuous' if _market(code)[0] == 'continuous' else _calendar_source(source)
        except ValueError:
            expected = None
        if expected is None or session.get('source') != expected:
            session = None
    session = session if session is not None else market_session(code, now, source=source)
    candles = out.get("candles", [])
    last = candles[-1]["time"] if candles else None
    result.update(marketSession=session, snapshotEligible=False, lastConfirmedTime=None,
                  confirmed=False, nextConfirmationAt=None, confirmedPolicy="market-calendar")
    try:
        fetched = _aware(out.get("fetchedAt"))
        if fetched > now:
            return result
        data_date = out.get("sourceDate", last)
        if is_intraday(tf) and last is not None:
            data_date = datetime.fromtimestamp(float(last), timezone.utc).astimezone(ZoneInfo(tz)).date().isoformat()
        result["snapshotEligible"] = bool(candles and session["state"] in ("open", "break")
                                          and str(data_date)[:10] == session["sessionDate"]
                                          and not out.get("lastError") and not out.get("stale"))
        if session["state"] == "unknown" or out.get("lastError"):
            return result
        for candle in reversed(candles):
            try:
                threshold = confirmation_at(code, tz, candle["time"], tf, source=source)
            except (ValueError, TypeError, KeyError, toss_market.TossError):
                # Do not fan a failed calendar request out across the entire history.
                break
            if candle["time"] == last:
                result["nextConfirmationAt"] = threshold.isoformat()
            if threshold <= now and threshold <= fetched:
                result["lastConfirmedTime"] = candle["time"]
                result["confirmed"] = candle["time"] == last
                break
    except (ValueError, TypeError, KeyError, OverflowError, OSError):
        pass
    return result


def _fresh(out: dict, code: str, tz: str, last_t, tf: str, cache: dict) -> dict:
    result = {**out, "marketAsOf": last_t, "source": "yfinance",
              "delayStatus": "unknown", "barAsOf": None, **cache}
    return judgment_metadata(result, code, tz, tf)


# --- Daily price-basis metadata (additive; pure, no network or calendar calls) ---
BASIS_META_VERSION = 1
BASIS_FACTOR_TOLERANCE = 1e-9
_BASIS_YAHOO_SOURCES = ('yfinance', 'yahoo')


def _basis_day(value):
    """Return YYYY-MM-DD only; unusable stamps stay None instead of being guessed."""
    try:
        return date.fromisoformat(str(value)[:10]).isoformat()
    except (TypeError, ValueError, AttributeError, IndexError):
        return None


def _basis_factor(factors):
    """Last bar's adj_factor. Missing, non-finite or non-positive means unknown."""
    try:
        if factors is None or isinstance(factors, bool):
            return None
        if isinstance(factors, (int, float)):
            value = factors
        elif hasattr(factors, 'iloc'):  # pandas Series without importing pandas here
            if len(factors) == 0:
                return None
            value = factors.iloc[-1]
        else:
            values = list(factors)
            if not values:
                return None
            value = values[-1]
        number = float(value)
        return number if math.isfinite(number) and number > 0 else None
    except (TypeError, ValueError, IndexError, KeyError, AttributeError):
        return None


def _basis_actions(actions, basis_time):
    """Corporate actions strictly after the basis date; NaT and zero rows are dropped."""
    try:
        rows = list(actions) if actions is not None else []
    except TypeError:
        return []
    found = set()
    for item in rows:
        try:
            stamp, kind = item
        except (TypeError, ValueError):
            continue
        day = _basis_day(stamp)
        name = str(kind).strip().lower()
        if day is None or name not in ('dividend', 'split'):
            continue
        # 배타 비교: 기준일 당일 기업행동은 기준 봉 자체에 이미 반영된 것으로 본다.
        if basis_time is not None and day > basis_time:
            found.add((day, name))
    return [{'date': day, 'type': name} for day, name in sorted(found)]


def _basis_currency(code, tz):
    try:
        market = _market(code)[0]
    except (TypeError, ValueError, AttributeError):
        market = None
    if market == 'KR' or tz == 'Asia/Seoul':
        return 'KRW'
    if market in ('US', 'continuous') or tz == 'America/New_York':
        return 'USD'
    return None


def _basis_session(tz, session):
    """Copy the already-computed session; never consult a calendar from here."""
    data = session if isinstance(session, dict) else {}
    state = data.get('state')
    scope = data.get('scope')
    calendar = 'integrated' if scope == 'integrated' or data.get('source') == 'toss' else 'regular'
    session_date = data.get('sessionDate')
    return {'calendar': calendar,
            'tz': tz if isinstance(tz, str) else None,
            'state': state if isinstance(state, str) and state else 'unknown',
            'sessionDate': session_date if isinstance(session_date, str) else None}


def _basis_shell(tz, source):
    """Safe default for malformed input: verified is never implied."""
    return {'version': BASIS_META_VERSION, 'basisTime': None, 'previousSessionDate': None,
            'currency': _basis_currency('', tz), 'session': _basis_session(tz, None),
            'adjustment': {'method': 'adj_close' if source in _BASIS_YAHOO_SOURCES else 'unknown',
                           'basisFactor': None, 'actionsSince': []},
            'priceScaleVerified': False, 'reason': 'insufficient-history'}


def daily_basis_meta(code, tz, candles, factors=None, actions=None,
                     session=None, source=None) -> dict:
    """일봉 가격 비교 기준 메타. 시각·달력·조정 근거는 인자로만 받는다.

    가격 척도가 같다고 보증하려면 Yahoo 조정계열, 마지막 봉의 adj_factor가
    유한한 양수이면서 1(±1e-9), 기준일 이후 기업행동 없음, 기준일/직전 봉 유효,
    이미 계산된 세션이 unknown 아님을 모두 만족해야 한다. 하나라도 빠지면
    priceScaleVerified=False와 기계 판독용 reason을 돌려주며 값을 추정하지 않는다.
    어떤 입력 오류도 예외로 올리지 않는다.
    """
    try:
        rows = list(candles) if candles is not None else []
        basis_time = _basis_day(rows[-1].get('time')) if rows and isinstance(rows[-1], dict) else None
        previous = (_basis_day(rows[-2].get('time'))
                    if len(rows) >= 2 and isinstance(rows[-2], dict) else None)
        if previous is not None and basis_time is not None and previous >= basis_time:
            previous = None  # 역순·중복 날짜는 직전 세션 근거로 쓰지 않는다.
        actions_since = _basis_actions(actions, basis_time)
        factor = _basis_factor(factors)
        result = {'version': BASIS_META_VERSION,
                  'basisTime': basis_time,
                  'previousSessionDate': previous,
                  'currency': _basis_currency(code, tz),
                  'session': _basis_session(tz, session),
                  'adjustment': {'method': 'adj_close' if source in _BASIS_YAHOO_SOURCES else 'unknown',
                                 'basisFactor': factor,
                                 'actionsSince': actions_since},
                  'priceScaleVerified': False, 'reason': None}
        if basis_time is None or previous is None:
            result['reason'] = 'insufficient-history'
        elif source == 'toss':
            result['reason'] = 'toss-basis-not-supported'
        elif source not in _BASIS_YAHOO_SOURCES:
            result['reason'] = 'adjustment-unverified'
        elif result['session']['state'] == 'unknown':
            result['reason'] = 'calendar-unavailable'
        elif factor is None or abs(factor - 1.0) > BASIS_FACTOR_TOLERANCE or actions_since:
            result['reason'] = 'adjustment-unverified'
        else:
            result['priceScaleVerified'] = True
        return result
    except (TypeError, ValueError, KeyError, AttributeError, IndexError, OverflowError):
        return _basis_shell(tz, source)
