"""현재 가격과 공시 재무를 비교하는 가치 지표.

목표가·확률·적정가를 만들지 않는다. 계산 가능한 배수와 수익률만 제시하고,
주식수·기간 불일치 같은 한계를 함께 남긴다. 적자·음수 현금흐름은 배수를
만들지 않으며 0으로 대체하지 않는다.
"""
from datetime import date

MONEY = 'USD'


def _latest(facts, metric):
    rows = sorted((item for item in facts if item['metric'] == metric),
                  key=lambda item: item['period_end'])
    return rows[-1] if rows else None


def _round(value, digits=2):
    return round(value, digits) if value is not None else None


def _price_point(facts):
    rows = sorted((item for item in facts if item['metric'] == 'close'
                   and item.get('scope') == 'market-price'),
                  key=lambda item: item['period_end'])
    return rows[-1] if rows else None


def build(business_facts, price_facts, derived):
    """가치 지표와 한계를 계산한다. 모든 값은 출처 식별자를 동반한다."""
    derived_map = {item['id']: item for item in derived}
    result = {'price': None, 'metrics': [], 'limitations': [], 'sources': []}

    price = _price_point(price_facts)
    if not price:
        result['limitations'].append('가격 자료가 없어 가격 대비 지표를 계산하지 않았습니다.')
        return result
    result['price'] = {'date': price['period_end'], 'close': price['value'],
                       'fact_id': price['fact_id'], 'source_doc_id': price['source_doc_id']}
    result['sources'] += [price['fact_id'], price['source_doc_id']]

    shares = _latest(business_facts, 'shares_outstanding') or _latest(business_facts, 'shares_diluted')
    if not shares:
        result['limitations'].append('주식수 자료가 없어 시가총액을 계산하지 않았습니다.')
        return result
    source_note = '발행주식수' if shares['metric'] == 'shares_outstanding' else '희석주식수(가중평균)'
    if shares['metric'] != 'shares_outstanding':
        result['limitations'].append('발행주식수 대신 희석주식수 가중평균을 사용해 시가총액이 근사값입니다.')
    market_cap = price['value'] * shares['value']
    result['sources'] += [shares['fact_id'], shares['source_doc_id']]
    result['metrics'].append({'id': 'market-cap', 'label': '시가총액(근사)',
                              'value': market_cap, 'unit': MONEY, 'method': f'price×{source_note}',
                              'sources': [price['fact_id'], shares['fact_id']]})

    eps = derived_map.get('eps-diluted-ttm')
    if eps and eps['value'] and eps['value'] > 0:
        pe = _round(price['value'] / eps['value'], 1)
        result['metrics'].append({'id': 'pe-ttm', 'label': '주가수익비율(최근 12개월)',
                                  'value': pe, 'unit': 'ratio', 'method': 'price/eps-ttm',
                                  'sources': [price['fact_id']] + eps['sources']})
        result['metrics'].append({'id': 'earnings-yield-ttm', 'label': '이익수익률(최근 12개월)',
                                  'value': _round(eps['value'] / price['value'] * 100, 2),
                                  'unit': '%', 'method': 'eps-ttm/price',
                                  'sources': [price['fact_id']] + eps['sources']})
    elif eps:
        result['limitations'].append('최근 12개월 주당이익이 0 이하라 주가수익비율을 계산하지 않았습니다.')

    fcf = derived_map.get('free-cash-flow-ttm')
    if fcf and market_cap:
        result['metrics'].append({'id': 'fcf-yield-ttm', 'label': '잉여현금흐름 수익률',
                                  'value': _round(fcf['value'] / market_cap * 100, 2),
                                  'unit': '%', 'method': 'fcf-ttm/market-cap',
                                  'sources': [price['fact_id'], shares['fact_id']] + fcf['sources']})
        if fcf['value'] <= 0:
            result['limitations'].append('최근 12개월 잉여현금흐름이 0 이하라 수익률 해석에 주의해야 합니다.')

    cash = _latest(business_facts, 'cash')
    debt = _latest(business_facts, 'debt_long_term')
    if cash and debt:
        enterprise = market_cap + debt['value'] - cash['value']
        result['metrics'].append({'id': 'enterprise-value', 'label': '기업가치(근사)',
                                  'value': enterprise, 'unit': MONEY,
                                  'method': 'market-cap+debt-cash',
                                  'sources': [price['fact_id'], shares['fact_id'],
                                              cash['fact_id'], debt['fact_id']]})
        result['sources'] += [cash['fact_id'], debt['fact_id']]
        if fcf and fcf['value'] > 0 and enterprise > 0:
            result['metrics'].append({'id': 'ev-fcf', 'label': '기업가치/잉여현금흐름',
                                      'value': _round(enterprise / fcf['value'], 1),
                                      'unit': 'ratio', 'method': 'enterprise-value/fcf-ttm',
                                      'sources': [price['fact_id'], shares['fact_id'],
                                                  cash['fact_id'], debt['fact_id']] + fcf['sources']})
    else:
        result['limitations'].append('현금·부채 자료가 함께 있지 않아 기업가치를 계산하지 않았습니다.')

    equity = _latest(business_facts, 'equity')
    if equity and equity['value'] > 0:
        book_per_share = equity['value'] / shares['value']
        result['metrics'].append({'id': 'price-to-book', 'label': '주가순자산비율',
                                  'value': _round(price['value'] / book_per_share, 1),
                                  'unit': 'ratio', 'method': 'price/book-value-per-share',
                                  'sources': [price['fact_id'], equity['fact_id'], shares['fact_id']]})
        result['sources'] += [equity['fact_id'], equity['source_doc_id']]
    else:
        result['limitations'].append('자본이 0 이하라 주가순자산비율을 계산하지 않았습니다.')

    try:
        price_day = date.fromisoformat(price['period_end'])
        share_day = date.fromisoformat(shares['period_end'])
        if abs((price_day - share_day).days) > 120:
            result['limitations'].append(
                f"가격 기준일({price['period_end']})과 주식수 기준일({shares['period_end']})이 달라 시가총액이 근사값입니다.")
    except (TypeError, ValueError):
        pass
    result['limitations'].append('배수는 현재 가격과 과거 공시 실적의 비교이며 미래 성장·할인율을 반영하지 않습니다.')
    result['limitations'].append('배수는 과거 실적과 현재 가격의 비교입니다.')
    return result


def limitation_notes(result):
    return list(result.get('limitations') or [])
