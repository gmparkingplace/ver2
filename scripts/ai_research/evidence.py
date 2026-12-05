"""근거 묶음 계산. 숫자는 코드가 계산하고 AI는 의미를 해석한다.

누락 지표를 0으로 채우지 않는다. 모든 파생값은 사용한 사실 식별자와 계산 방법,
대상 기간을 함께 남긴다.
"""
from datetime import date

PERCENT = '%'
MONEY = 'USD'

DERIVED_LABELS = {
    'revenue-quarter': '최근 분기 매출',
    'revenue-yoy': '분기 매출 전년 대비',
    'revenue-ttm': '최근 4분기 매출',
    'revenue-ttm-yoy': '최근 4분기 매출 전년 대비',
    'gross-margin-ttm': '최근 4분기 매출총이익률',
    'operating-margin-ttm': '최근 4분기 영업이익률',
    'net-margin-ttm': '최근 4분기 순이익률',
    'operating-cash-flow-ttm': '최근 4분기 영업현금흐름',
    'capex-ttm': '최근 4분기 설비투자',
    'free-cash-flow-ttm': '최근 4분기 잉여현금흐름(영업현금흐름-설비투자)',
    'free-cash-flow-margin-ttm': '최근 4분기 잉여현금흐름률',
    'eps-diluted-ttm': '최근 4분기 희석주당이익 합계',
    'shares-diluted-yoy': '희석주식수 전년 대비',
    'cash-latest': '최근 현금성자산',
    'debt-latest': '최근 장기부채',
    'equity-latest': '최근 자본',
}


def _span(item):
    if not item.get('period_start'):
        return None
    try:
        return (date.fromisoformat(item['period_end']) - date.fromisoformat(item['period_start'])).days
    except (TypeError, ValueError):
        return None


def quarters(facts, metric):
    rows = [item for item in facts if item['metric'] == metric and item.get('period_start')]
    rows = [item for item in rows if (_span(item) or 0) and 70 <= _span(item) <= 110]
    return sorted(rows, key=lambda item: item['period_end'])


def annuals(facts, metric):
    rows = [item for item in facts if item['metric'] == metric and item.get('period_start')]
    rows = [item for item in rows if (_span(item) or 0) and 330 <= _span(item) <= 400]
    return sorted(rows, key=lambda item: item['period_end'])


def instants(facts, metric):
    rows = [item for item in facts if item['metric'] == metric and not item.get('period_start')]
    return sorted(rows, key=lambda item: item['period_end'])


def _value(records, metric=None):
    if not records:
        return None
    return records[-1]['value']


def _sum(records):
    return sum(item['value'] for item in records)


def _ids(records):
    return [item['fact_id'] for item in records]


def _entry(derived_id, value, unit, method, sources, period=None, note=None):
    return {'id': derived_id, 'label': DERIVED_LABELS.get(derived_id, derived_id),
            'value': value, 'unit': unit, 'method': method, 'sources': sources,
            'period': period, 'note': note}


def _period(records):
    if not records:
        return None
    return {'start': records[0].get('period_start'), 'end': records[-1]['period_end']}


def _four_quarters(rows):
    if len(rows) < 4:
        return None
    last = rows[-4:]
    try:
        span = (date.fromisoformat(last[-1]['period_end']) - date.fromisoformat(last[0]['period_start'])).days
    except (TypeError, ValueError):
        return None
    if not 300 <= span <= 430:
        return None
    gaps = []
    for earlier, later in zip(last, last[1:]):
        try:
            gaps.append((date.fromisoformat(later['period_start'])
                         - date.fromisoformat(earlier['period_end'])).days)
        except (TypeError, ValueError):
            return None
    if any(gap > 30 or gap < -30 for gap in gaps):
        return None
    return last


def _year_ago(rows, latest):
    try:
        target = date.fromisoformat(latest['period_start'])
    except (TypeError, ValueError):
        return None
    for item in reversed(rows[:-1]):
        try:
            delta = abs((date.fromisoformat(item['period_start']) - target).days)
        except (TypeError, ValueError):
            continue
        if 330 <= delta <= 400:
            return item
    return None


def _growth(current, previous):
    if current is None or previous is None or previous <= 0:
        return None
    return round((current - previous) / previous * 100, 2)


def _ratio(numerator, denominator):
    if numerator is None or denominator in (None, 0):
        return None
    return round(numerator / denominator * 100, 2)


def _dedupe(facts):
    """같은 기간의 재보고 값은 나중에 공개된 것으로 하나만 남긴다."""
    latest = {}
    for item in facts:
        key = (item['metric'], item.get('period_start'), item['period_end'])
        latest[key] = item
    return list(latest.values())


def ttm(facts, metric):
    """최근 12개월 값을 4개 분기 합계 또는 최신 회계연도로 만든다.

    최신 회계연도가 마지막 분기보다 최신이면 그 연도가 곧 직전 12개월이다.
    두 기준을 섞지 않기 위해 basis를 함께 돌려준다.
    """
    q = quarters(facts, metric)
    a = annuals(facts, metric)
    four = _four_quarters(q)
    if four and (not a or four[-1]['period_end'] >= a[-1]['period_end']):
        return {'records': four, 'value': _sum(four), 'basis': 'quarters',
                'method': 'sum-last-4-quarters', 'period': _period(four)}
    if a:
        return {'records': [a[-1]], 'value': a[-1]['value'], 'basis': 'annual',
                'method': 'latest-fiscal-year', 'period': _period([a[-1]])}
    return None


def _prior_ttm(facts, metric, current):
    q = quarters(facts, metric)
    a = annuals(facts, metric)
    if current['basis'] == 'quarters':
        prior = q[-8:-4] if len(q) >= 8 else None
        return _sum(prior) if prior and _four_quarters(prior) else None
    if len(a) >= 2:
        return a[-2]['value']
    return None


def _aligned(block, reference):
    if not block:
        return None
    if block['basis'] != reference['basis']:
        return None
    try:
        delta = abs((date.fromisoformat(block['period']['end'])
                     - date.fromisoformat(reference['period']['end'])).days)
    except (TypeError, ValueError):
        return None
    return block if delta <= 12 else None


def build(facts, events, as_of):
    """저장소 스냅샷에서 파생 지표와 한계를 만든다."""
    facts = _dedupe(list(facts))
    derived, limitations = [], []

    revenue_q = quarters(facts, 'revenue')
    revenue_ttm = ttm(facts, 'revenue')
    latest_revenue = revenue_q[-1] if revenue_q else None
    if latest_revenue:
        derived.append(_entry('revenue-quarter', latest_revenue['value'], MONEY,
                              'latest-quarter', [latest_revenue['fact_id']],
                              {'start': latest_revenue['period_start'],
                               'end': latest_revenue['period_end']}))
        year_ago = _year_ago(revenue_q, latest_revenue)
        growth = _growth(latest_revenue['value'], year_ago['value'] if year_ago else None)
        if growth is not None:
            derived.append(_entry('revenue-yoy', growth, PERCENT, 'quarter-year-over-year',
                                  [latest_revenue['fact_id'], year_ago['fact_id']]))
        else:
            limitations.append('분기 매출의 전년 동기 비교값을 확인하지 못했습니다.')
    if revenue_ttm:
        derived.append(_entry('revenue-ttm', revenue_ttm['value'], MONEY,
                              revenue_ttm['method'], _ids(revenue_ttm['records']),
                              revenue_ttm['period'],
                              note='최신 회계연도를 직전 12개월로 사용했습니다.'
                              if revenue_ttm['basis'] == 'annual' else None))
        prior = _prior_ttm(facts, 'revenue', revenue_ttm)
        growth = _growth(revenue_ttm['value'], prior)
        if growth is not None:
            derived.append(_entry('revenue-ttm-yoy', growth, PERCENT, 'ttm-year-over-year',
                                  _ids(revenue_ttm['records'])))
        else:
            limitations.append('직전 12개월 매출의 전년 비교값을 확인하지 못했습니다.')
    else:
        limitations.append('최근 12개월 매출을 만들 분기 또는 회계연도 자료가 부족합니다.')

    for metric, label in (('gross_profit', 'gross-margin-ttm'),
                          ('operating_income', 'operating-margin-ttm'),
                          ('net_income', 'net-margin-ttm')):
        block = _aligned(ttm(facts, metric), revenue_ttm) if revenue_ttm else None
        if block:
            value = _ratio(block['value'], revenue_ttm['value'])
            if value is not None:
                derived.append(_entry(label, value, PERCENT, f"{block['method']}-ratio",
                                      _ids(block['records']) + _ids(revenue_ttm['records']),
                                      revenue_ttm['period']))

    ocf = ttm(facts, 'operating_cash_flow')
    capex = ttm(facts, 'capex')
    if ocf:
        derived.append(_entry('operating-cash-flow-ttm', ocf['value'], MONEY, ocf['method'],
                              _ids(ocf['records']), ocf['period']))
    if capex:
        derived.append(_entry('capex-ttm', capex['value'], MONEY, capex['method'],
                              _ids(capex['records']), capex['period']))
    aligned_capex = _aligned(capex, ocf) if ocf else None
    if ocf and aligned_capex:
        free = ocf['value'] - aligned_capex['value']
        derived.append(_entry('free-cash-flow-ttm', free, MONEY,
                              'operating-cash-flow-minus-capex',
                              _ids(ocf['records']) + _ids(aligned_capex['records']),
                              ocf['period']))
        revenue_aligned = _aligned(revenue_ttm, ocf) if revenue_ttm else None
        if revenue_aligned:
            margin = _ratio(free, revenue_aligned['value'])
            if margin is not None:
                derived.append(_entry('free-cash-flow-margin-ttm', margin, PERCENT, 'ttm-ratio',
                                      _ids(ocf['records']) + _ids(aligned_capex['records'])
                                      + _ids(revenue_aligned['records']), ocf['period']))
    else:
        if not ocf:
            limitations.append('최근 12개월 영업현금흐름을 확보하지 못해 잉여현금흐름을 계산하지 않았습니다.')
        elif not capex:
            limitations.append('최근 12개월 설비투자를 확보하지 못해 잉여현금흐름을 계산하지 않았습니다.')
        else:
            limitations.append('영업현금흐름과 설비투자의 기준 기간이 달라 잉여현금흐름을 계산하지 않았습니다.')

    eps = ttm(facts, 'eps_diluted')
    if eps:
        derived.append(_entry('eps-diluted-ttm', round(eps['value'], 4), 'USD/shares',
                              eps['method'], _ids(eps['records']), eps['period'],
                              note='분기 주당이익 합계 또는 회계연도 값이며 희석 효과가 변하면 근사값입니다.'
                              if eps['basis'] == 'quarters' else None))

    shares = quarters(facts, 'shares_diluted')
    if shares:
        latest, year_ago = shares[-1], _year_ago(shares, shares[-1])
        growth = _growth(latest['value'], year_ago['value'] if year_ago else None)
        if growth is not None:
            derived.append(_entry('shares-diluted-yoy', growth, PERCENT, 'quarter-year-over-year',
                                  [latest['fact_id'], year_ago['fact_id']]))

    for metric, label in (('cash', 'cash-latest'), ('debt_long_term', 'debt-latest'),
                          ('equity', 'equity-latest')):
        rows = instants(facts, metric)
        if rows:
            derived.append(_entry(label, rows[-1]['value'], MONEY, 'latest-balance',
                                  [rows[-1]['fact_id']],
                                  {'start': None, 'end': rows[-1]['period_end']}))

    present = {item['metric'] for item in facts}
    wanted = {'revenue', 'net_income', 'operating_cash_flow', 'capex', 'cash', 'debt_long_term',
              'shares_diluted'}
    absent = sorted(wanted - present)
    for metric in absent:
        limitations.append(f'{metric} 자료가 없어 해당 계산을 생략했습니다.')

    return {'derived': derived, 'limitations': limitations,
            'metrics_present': sorted(present), 'missing': absent,
            'event_count': len(events)}


def packet(store, ticker, as_of, chart=None):
    """AI에 전달할 근거 묶음. 시점 이후 자료는 포함하지 않는다."""
    from . import market
    snap = store.snapshot(ticker, as_of)
    company = {'ticker': ticker, 'as_of': snap['as_of']}
    # 가격 시계열은 상대 성과 계산에만 쓰고, 사업 근거 목록에는 넣지 않는다.
    price_facts = [item for item in snap['facts'] if item.get('scope') == 'market-price']
    business_facts = [item for item in snap['facts'] if item.get('scope') != 'market-price']
    calculation = build(business_facts, snap['events'], snap['as_of'])
    from . import price_zone, relative, valuation
    vix = store.snapshot('VIX', snap['as_of'])['facts']
    market_view = market.summary(vix, [item for item in snap['facts']
                                       if item['metric'] in ('short_interest_shares', 'days_to_cover')])
    spy = store.snapshot('SPY', snap['as_of'])['facts']
    sector_etf = store.get_meta(f'sector:{ticker}') or None
    sector = store.snapshot(sector_etf, snap['as_of'])['facts'] if sector_etf else []
    relative_view = relative.summary(price_facts, spy, sector, sector_etf)
    market_view['relative'] = relative_view
    valuation_view = valuation.build(business_facts, price_facts, calculation['derived'])
    zone_view = price_zone.build(chart, valuation_view, calculation['derived'], business_facts)
    market_view['valuation'] = valuation_view
    calculation['limitations'].extend(market.limitation_notes(market_view))
    calculation['limitations'].extend(relative.limitation_notes(relative_view))
    calculation['limitations'].extend(valuation.limitation_notes(valuation_view))
    calculation['limitations'].extend(price_zone.limitation_notes(zone_view))
    if not snap.get('excerpts'):
        calculation['limitations'].append('8-K 발표 자료 문단 근거가 없어 경영진 설명을 직접 인용하지 못했습니다.')
    if chart is not None:
        from . import chart_bridge
        calculation['limitations'].extend(chart_bridge.limitation(chart))
    recent_events = sorted(snap['events'], key=lambda item: (item['published_at'], item['event_id']),
                           reverse=True)[:15]
    citations = [item['fact_id'] for item in business_facts]
    citations += [item['event_id'] for item in snap['events']]
    citations += [item['source_doc_id'] for item in business_facts]
    # 가격·변동성 시계열은 문서 단위로만 인용한다. 모든 일별 값을 허용 목록에 넣지 않는다.
    for item in vix + spy + sector:
        citations.append(item['source_doc_id'])
    citations += [item['fact_id'] for item in snap['facts']
                  if item['metric'] in ('short_interest_shares', 'days_to_cover')]
    citations += valuation_view['sources']
    citations += [item['excerpt_id'] for item in snap.get('excerpts', [])]
    if any(item.get('publisher') == '사용자 자료' for item in snap.get('excerpts', [])):
        calculation['limitations'].append(
            '사용자 제공 자료가 포함되어 있습니다. 원문 출처·시점·정확성은 직접 확인해야 합니다.')
    for event in snap['events']:
        citations += list(event['source_doc_ids'])
    return {
        'company': company,
        'as_of': snap['as_of'],
        'derived': calculation['derived'],
        'facts': business_facts,
        'events': recent_events,
        'excerpts': snap.get('excerpts', [])[:12],
        'market': market_view,
        'priceZone': zone_view,
        'chart': chart,
        'coverage': {'present': calculation['metrics_present'],
                     'missing': calculation['missing'],
                     'limitations': calculation['limitations']},
        'citations': sorted(set(citations)),
        'hypotheses': snap['hypotheses'],
    }
