"""일봉 가격 비교 기준(dailyBasisMeta) 계약: 순수 함수와 응답 경로를 검사한다.

모든 자료는 모의 값이며 네트워크·실서버·Toss/Yahoo 실호출을 하지 않는다.
"""
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
from types import SimpleNamespace
import sys

import pandas as pd
import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import serve_dashboard as server
import time_contract as timing


def candles(*days):
    return [{'time': day} for day in days]


def session(state='closed', scope='regular', source='exchange-calendar',
            session_date='2026-09-09', market='US'):
    return {'state': state, 'market': market, 'sessionDate': session_date,
            'checkedAt': '2026-09-10T00:31:00+00:00', 'nextTransitionAt': None,
            'lastSessionEnd': '2026-09-09T20:00:00+00:00', 'source': source,
            'scope': scope}


def fixed_calendar(market, query_date, source=None):
    """exchange_sessions.calendar_days 대체: 조회일 하루만 돌려주는 순수 달력."""
    day = datetime.fromisoformat(query_date)
    if day.weekday() >= 5:
        return {query_date: ()}
    zone = timezone(timedelta(hours=9)) if market == 'KR' else timezone(timedelta(hours=-4))
    start = day.replace(hour=9, minute=30, tzinfo=zone)
    end = day.replace(hour=16, minute=0, tzinfo=zone)
    return {query_date: ((start, end),)}


def test_verified_basis_uses_data_derived_previous_session():
    current = session()
    result = timing.daily_basis_meta(
        'AAPL', 'America/New_York', candles('2026-09-08', '2026-09-09'),
        factors=[1.0, 1.0], actions=[], session=current, source='yfinance')
    assert result == {
        'version': 1,
        'basisTime': '2026-09-09',
        'previousSessionDate': '2026-09-08',
        'currency': 'USD',
        'session': {'calendar': 'regular', 'tz': 'America/New_York',
                    'state': 'closed', 'sessionDate': '2026-09-09'},
        'adjustment': {'method': 'adj_close', 'basisFactor': 1.0, 'actionsSince': []},
        'priceScaleVerified': True,
        'reason': None,
    }
    # 입력 세션은 복사만 하고 달력/dict 를 변형하지 않는다.
    assert result['session'] is not current
    assert current['state'] == 'closed' and current['source'] == 'exchange-calendar'


def test_korean_daily_basis_uses_krw_and_seoul_session():
    result = timing.daily_basis_meta(
        '005930.KS', 'Asia/Seoul', candles('2026-09-08', '2026-09-09'),
        factors=[1.0, 1.0], session=session(market='KR'), source='yfinance')
    assert result['currency'] == 'KRW'
    assert result['session']['tz'] == 'Asia/Seoul'
    assert result['priceScaleVerified'] is True


@pytest.mark.parametrize('rows', [candles('2026-09-09'), []])
def test_fewer_than_two_bars_is_insufficient_history(rows):
    result = timing.daily_basis_meta(
        'AAPL', 'America/New_York', rows, factors=[1.0] * len(rows),
        session=session(), source='yfinance')
    assert result['basisTime'] == ('2026-09-09' if rows else None)
    assert result['previousSessionDate'] is None
    assert result['priceScaleVerified'] is False
    assert result['reason'] == 'insufficient-history'


def test_adjusted_factor_other_than_one_is_preserved_not_corrected():
    result = timing.daily_basis_meta(
        'KO', 'America/New_York', candles('2026-09-08', '2026-09-09'),
        factors=[0.9, 0.985], session=session(), source='yfinance')
    assert result['adjustment'] == {'method': 'adj_close', 'basisFactor': 0.985,
                                    'actionsSince': []}
    assert result['priceScaleVerified'] is False
    assert result['reason'] == 'adjustment-unverified'


def test_factor_within_tolerance_still_verifies():
    result = timing.daily_basis_meta(
        'AAPL', 'America/New_York', candles('2026-09-08', '2026-09-09'),
        factors=[1.0, 1.0 + 5e-10], session=session(), source='yfinance')
    assert result['adjustment']['basisFactor'] == 1.0 + 5e-10
    assert result['priceScaleVerified'] is True and result['reason'] is None


def test_actions_after_basis_time_block_verification():
    actions = [('2026-09-08', 'dividend'), ('2026-09-09', 'split'),
               ('2026-09-10', 'dividend'), ('2026-09-12', 'split'),
               ('2026-09-11', 'other'), (None, 'dividend')]
    result = timing.daily_basis_meta(
        'KO', 'America/New_York', candles('2026-09-08', '2026-09-09'),
        factors=[1.0, 1.0], actions=actions, session=session(), source='yfinance')
    assert result['adjustment']['actionsSince'] == [
        {'date': '2026-09-10', 'type': 'dividend'},
        {'date': '2026-09-12', 'type': 'split'},
    ]
    assert result['priceScaleVerified'] is False
    assert result['reason'] == 'adjustment-unverified'


@pytest.mark.parametrize('value', [
    session(state='unknown', scope='unknown', source='unknown'), None])
def test_unknown_calendar_blocks_verification(value):
    result = timing.daily_basis_meta(
        'AAPL', 'America/New_York', candles('2026-09-08', '2026-09-09'),
        factors=[1.0, 1.0], session=value, source='yfinance')
    assert result['session']['state'] == 'unknown'
    assert result['priceScaleVerified'] is False
    assert result['reason'] == 'calendar-unavailable'


def test_toss_basis_is_explicitly_unsupported():
    result = timing.daily_basis_meta(
        '005930.KS', 'Asia/Seoul', candles('2026-09-08', '2026-09-09'),
        factors=None, actions=None,
        session=session(state='open', scope='integrated', source='toss', market='KR'),
        source='toss')
    assert result['adjustment'] == {'method': 'unknown', 'basisFactor': None,
                                    'actionsSince': []}
    assert result['session'] == {'calendar': 'integrated', 'tz': 'Asia/Seoul',
                                 'state': 'open', 'sessionDate': '2026-09-09'}
    assert result['priceScaleVerified'] is False
    assert result['reason'] == 'toss-basis-not-supported'


@pytest.mark.parametrize('rows,factors,reason', [
    (None, [1.0], 'insufficient-history'),
    ([], [1.0], 'insufficient-history'),
    (5, [1.0], 'insufficient-history'),
    (candles('2026-09-09'), [1.0], 'insufficient-history'),
    ([None, {}], [1.0, 1.0], 'insufficient-history'),
    (candles('2026-09-08', '2026-09-09'), [1.0, float('nan')], 'adjustment-unverified'),
    (candles('2026-09-08', '2026-09-09'), [1.0, float('inf')], 'adjustment-unverified'),
    (candles('2026-09-08', '2026-09-09'), [], 'adjustment-unverified'),
    (candles('2026-09-08', '2026-09-09'), object(), 'adjustment-unverified'),
    (candles('2026-09-09', '2026-09-08'), [1.0, 1.0], 'insufficient-history'),
    (candles('2026-09-08', 'not-a-date'), [1.0, 1.0], 'insufficient-history'),
])
def test_malformed_inputs_never_raise(rows, factors, reason):
    result = timing.daily_basis_meta(
        'AAPL', 'America/New_York', rows, factors=factors, actions=None,
        session=session(), source='yfinance')
    assert result['priceScaleVerified'] is False
    assert result['reason'] == reason
    # market_store 와 같은 JSON 계약(allow_nan=False)을 만족해야 한다.
    assert json.loads(json.dumps(result, allow_nan=False)) == result


def test_daily_actions_extracts_only_nonzero_dates():
    d = pd.DataFrame({'t': ['2026-09-08', '2026-09-09', '2026-09-10'],
                      'dividends': [0.0, 0.24, float('nan')],
                      'split': [0.0, 0.0, 2.0]})
    assert server._daily_actions(d) == [('2026-09-09', 'dividend'),
                                        ('2026-09-10', 'split')]


def test_cached_daily_payload_keeps_basis_meta(monkeypatch):
    monkeypatch.setattr(timing, 'calendar_days', fixed_calendar)
    monkeypatch.setattr(server, 'market_session', lambda *a, **k: dict(session()))
    meta = timing.daily_basis_meta(
        'AAPL', 'America/New_York', candles('2026-09-08', '2026-09-09'),
        factors=[1.0, 1.0], actions=[], session=session(), source='yfinance')
    payload = {'symbol': 'AAPL', 'source': 'yfinance',
               'fetchedAt': '2026-09-09T21:00:00+00:00',
               'candles': candles('2026-09-08', '2026-09-09'),
               'weekly': {'candles': candles('2026-09-04')},
               'monthly': {'candles': candles('2026-08-31')},
               'dailyBasisMeta': meta}
    result = server._with_meta(payload, {'cacheHit': True, 'cacheAge': 1.5,
                                         'stale': False})
    assert result['dailyBasisMeta'] == meta
    assert result['cacheHit'] is True and result['cacheAge'] == 1.5
    assert 'dailyBasisMeta' not in result['weekly']
    assert 'dailyBasisMeta' not in result['monthly']


def test_toss_daily_payload_marks_unsupported_basis(monkeypatch):
    monkeypatch.setattr(timing, 'calendar_days', fixed_calendar)
    monkeypatch.setattr(server, 'market_session', lambda *a, **k: dict(
        session(state='open', scope='integrated', source='toss', market='KR')))
    payload = {'symbol': '005930.KS', 'source': 'toss',
               'fetchedAt': '2026-09-09T21:00:00+09:00',
               'candles': candles('2026-09-08', '2026-09-09'),
               'weekly': {'candles': candles('2026-09-04')}}
    result = server._with_meta(payload, {})
    meta = result['dailyBasisMeta']
    assert meta['priceScaleVerified'] is False
    assert meta['reason'] == 'toss-basis-not-supported'
    assert meta['adjustment'] == {'method': 'unknown', 'basisFactor': None,
                                  'actionsSince': []}
    assert meta['session'] == {'calendar': 'integrated', 'tz': 'Asia/Seoul',
                               'state': 'open', 'sessionDate': '2026-09-09'}
    assert 'dailyBasisMeta' not in result['weekly']


def test_intraday_payload_is_not_given_daily_basis(monkeypatch):
    monkeypatch.setattr(timing, 'calendar_days', fixed_calendar)
    monkeypatch.setattr(server, 'market_session', lambda *a, **k: dict(
        session(state='open', scope='integrated', source='toss', market='KR')))
    payload = {'symbol': '005930.KS', 'source': 'toss', 'tf': 'H4',
               'fetchedAt': '2026-09-09T21:00:00+09:00',
               'candles': candles('2026-09-08', '2026-09-09')}
    result = server._with_meta(payload, {})
    assert 'dailyBasisMeta' not in result


def yahoo_history(rows=140):
    index = pd.date_range('2026-01-01', periods=rows, tz='America/New_York')
    close = pd.Series([100.0 + i * 0.1 for i in range(rows)],
                      index=index, dtype='float64')
    return pd.DataFrame({'Open': close, 'High': close + 1.0, 'Low': close - 1.0,
                         'Close': close, 'Adj Close': close,
                         'Volume': 1000, 'Dividends': 0.0,
                         'Stock Splits': 0.0}, index=index)


def test_yahoo_lookup_attaches_basis_meta_only_at_top_level(monkeypatch):
    source = yahoo_history()
    monkeypatch.setattr(server.yf, 'Ticker',
                        lambda symbol: SimpleNamespace(history=lambda **kw: source.copy()))
    monkeypatch.setattr(market_cache, 'enabled', lambda: False)
    monkeypatch.setattr(timing, 'calendar_days', fixed_calendar)
    monkeypatch.setattr(timing, 'market_session', lambda *a, **k: dict(session()))
    monkeypatch.setattr(server, 'market_session', lambda *a, **k: dict(session()))
    payload = server.market_lookup('ZZBASIS', force=True)
    meta = payload['dailyBasisMeta']
    assert meta['basisTime'] == payload['candles'][-1]['time']
    assert meta['previousSessionDate'] == payload['candles'][-2]['time']
    assert meta['currency'] == 'USD'
    assert meta['priceScaleVerified'] is True and meta['reason'] is None
    assert 'dailyBasisMeta' not in payload['weekly']
    assert 'dailyBasisMeta' not in payload['monthly']


def test_yahoo_lookup_without_adj_close_is_not_used_as_evidence(monkeypatch):
    """Adj Close 결측은 factor=1.0 기본값과 구분할 수 없으므로 검증하지 않는다."""
    source = yahoo_history().drop(columns=['Adj Close'])
    monkeypatch.setattr(server.yf, 'Ticker',
                        lambda symbol: SimpleNamespace(history=lambda **kw: source.copy()))
    monkeypatch.setattr(market_cache, 'enabled', lambda: False)
    monkeypatch.setattr(timing, 'calendar_days', fixed_calendar)
    monkeypatch.setattr(timing, 'market_session', lambda *a, **k: dict(session()))
    monkeypatch.setattr(server, 'market_session', lambda *a, **k: dict(session()))
    payload = server.market_lookup('ZZNOADJ', force=True)
    meta = payload['dailyBasisMeta']
    assert meta['adjustment']['basisFactor'] is None
    assert meta['priceScaleVerified'] is False
    assert meta['reason'] == 'adjustment-unverified'


def test_coin_daily_payload_has_no_stock_basis_meta(monkeypatch):
    """연속 세션(UTC)은 정규장 달력·KRW/USD enum 밖이라 메타를 붙이지 않는다."""
    source = yahoo_history()
    source.index = pd.date_range('2026-01-01', periods=len(source), tz='UTC')
    monkeypatch.setattr(server.yf, 'Ticker',
                        lambda symbol: SimpleNamespace(history=lambda **kw: source.copy()))
    monkeypatch.setattr(market_cache, 'enabled', lambda: False)
    payload = server.market_lookup('BTC-USD', force=True)
    assert payload['source'] == 'yfinance'
    assert 'dailyBasisMeta' not in payload
