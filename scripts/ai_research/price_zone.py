"""가격대 참고: 기술적 지지와 가정 기반 가치 구간을 함께 보여준다.

목표가·적정가를 만들지 않는다. 서로 다른 두 기준을 각각 제시하고, 겹치는
구간이 있으면 조건부로 표시한다. 모든 가정과 무효화 조건을 함께 남긴다.
"""
import math

P_E_BANDS = (15, 20, 25)
PSR_MULTIPLES = (1, 2, 3, 5, 10)
PSR_RANGE = (1, 5)
FCF_YIELDS = (0.05, 0.04, 0.03)
SUPPORT_SPREAD = 0.15


def _num(value):
    return value if isinstance(value, (int, float)) and math.isfinite(value) else None


def _round(value):
    return round(value, 2) if value is not None else None


def _technical(levels):
    if not isinstance(levels, dict):
        return None
    low10, sma20, sma60 = _num(levels.get('low10')), _num(levels.get('sma20')), _num(levels.get('sma60'))
    supports = [value for value in (low10, sma20, sma60) if value is not None and value > 0]
    if not supports:
        return None
    low, high = min(supports), max(supports)
    if high > low * (1 + SUPPORT_SPREAD):
        band = sorted(supports)[:2]
        low, high = min(band), max(band)
    return {'low': _round(low), 'high': _round(high), 'low10': _round(low10),
            'sma20': _round(sma20), 'sma60': _round(sma60),
            'high20': _round(_num(levels.get('high20'))),
            'atr14': _round(_num(levels.get('atr14')))}


def _psr_table(price, revenue_per_share):
    if not revenue_per_share or revenue_per_share <= 0:
        return None
    return {'revenuePerShare': _round(revenue_per_share),
            'current': _round(price / revenue_per_share) if price else None,
            'table': [{'multiple': multiple, 'price': _round(revenue_per_share * multiple)}
                      for multiple in PSR_MULTIPLES]}


def _valuation(eps, fcf_per_share, book_per_share=None, cash_per_share=None,
               revenue_per_share=None):
    prices, methods = [], []
    if eps and eps > 0:
        prices += [eps * multiple for multiple in P_E_BANDS]
        methods.append(f'P/E {min(P_E_BANDS)}~{max(P_E_BANDS)}배')
    if fcf_per_share and fcf_per_share > 0:
        prices += [fcf_per_share / rate for rate in FCF_YIELDS]
        methods.append(f'FCF 수익률 {min(FCF_YIELDS) * 100:.0f}~{max(FCF_YIELDS) * 100:.0f}%')
    if not prices and revenue_per_share and revenue_per_share > 0:
        prices += [revenue_per_share * multiple for multiple in PSR_RANGE]
        methods.append(f'PSR {PSR_RANGE[0]}~{PSR_RANGE[1]}배')
    if not prices:
        if book_per_share and book_per_share > 0:
            prices += [book_per_share * multiple for multiple in (1, 2, 3)]
            methods.append('자본 1~3배')
        if cash_per_share and cash_per_share > 0:
            prices.append(cash_per_share)
            methods.append('주당 현금')
    if not prices:
        return None
    return {'low': _round(min(prices)), 'high': _round(max(prices)),
            'eps': _round(eps), 'fcfPerShare': _round(fcf_per_share),
            'bookPerShare': _round(book_per_share), 'cashPerShare': _round(cash_per_share),
            'methods': methods}


def build(signal, valuation, derived, business_facts):
    result = {'price': None, 'technical': None, 'valuation': None, 'overlap': None,
              'invalidation': None, 'assumptions': [], 'limitations': []}
    if signal and signal.get('available') and signal.get('price'):
        result['price'] = _round(signal['price'].get('value'))
        result['technical'] = _technical(signal.get('levels'))
    else:
        result['limitations'].append('차트 지지·저항 수준을 받지 못해 기술적 가격대를 계산하지 않았습니다.')

    if result['price'] is None:
        result['price'] = _round(_num(((valuation or {}).get('price') or {}).get('close')))
    metrics = {item['id']: item for item in (valuation or {}).get('metrics', [])}
    eps = None
    for item in derived or []:
        if item.get('id') == 'eps-diluted-ttm':
            eps = _num(item.get('value'))
    def latest(metric):
        rows = [item for item in business_facts or [] if item.get('metric') == metric]
        return max(rows, key=lambda item: (item.get('period_end') or '', item.get('fact_id') or '')) if rows else None
    share_fact = latest('shares_outstanding') or latest('shares_diluted')
    shares = _num(share_fact.get('value')) if share_fact else None
    fcf = None
    for item in derived or []:
        if item.get('id') == 'free-cash-flow-ttm':
            fcf = _num(item.get('value'))
    fcf_per_share = (fcf / shares) if fcf and shares and shares > 0 else None
    equity_fact, cash_fact = latest('equity'), latest('cash')
    equity = _num(equity_fact.get('value')) if equity_fact else None
    cash = _num(cash_fact.get('value')) if cash_fact else None
    revenue = None
    for item in derived or []:
        if item.get('id') == 'revenue-ttm':
            revenue = _num(item.get('value'))
    revenue_per_share = (revenue / shares) if revenue and shares and shares > 0 else None
    book_per_share = (equity / shares) if equity and shares and shares > 0 else None
    cash_per_share = (cash / shares) if cash and shares and shares > 0 else None
    result['psr'] = _psr_table(result['price'], revenue_per_share)
    result['valuation'] = _valuation(eps, fcf_per_share, book_per_share, cash_per_share,
                                     revenue_per_share)
    if result['valuation'] is None:
        result['limitations'].append('주당이익·현금흐름·자본·현금이 부족해 가치 기준 가격대를 만들지 못했습니다.')

    if result['technical'] and result['valuation']:
        low = max(result['technical']['low'], result['valuation']['low'])
        high = min(result['technical']['high'], result['valuation']['high'])
        if low <= high:
            result['overlap'] = {'low': _round(low), 'high': _round(high)}
        else:
            result['limitations'].append('기술적 지지 구간과 가치 기준 구간이 겹치지 않습니다.')
    if result['technical'] and result['technical'].get('low10'):
        result['invalidation'] = result['technical']['low10']
    result['assumptions'] = [
        f"이익이 나는 기업은 P/E {min(P_E_BANDS)}~{max(P_E_BANDS)}배, FCF 수익률 "
        f"{min(FCF_YIELDS) * 100:.0f}~{max(FCF_YIELDS) * 100:.0f}%를 가정했습니다.",
        f"적자·초기 기업은 PSR {PSR_RANGE[0]}~{PSR_RANGE[1]}배를 가정하고, PSR 배수표를 함께 표시합니다.",
        '기술적 구간은 최근 10봉 저점과 20·60봉 평균을 지지 후보로 사용했습니다.']
    result['limitations'] += [
        '가정을 바꾸면 값이 달라집니다.',
        '과거 배수 범위·성장률·할인율을 반영하지 않았습니다.',
        '최근 10봉 저점 아래로 종가가 이탈하면 기술적 지지 가정을 다시 검토해야 합니다.']
    return result


def limitation_notes(result):
    return list((result or {}).get('limitations') or [])
