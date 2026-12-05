"""기업별 미래 가정을 검증하고 조건부 금액 시나리오를 계산한다.

인용 검사는 근거 묶음 안의 식별자 존재 확인일 뿐 사실성 보증이 아니다.
관측된 기준 수치·기간과 예상치의 연결은 가정의 rationale/evidence로 남긴다.
미래 주식수는 자사주 매입 등으로 감소할 수 있어 현재 주식수 하한을 강제하지
않는다. 모든 예상 입력에는 설명과 근거가 있는 assumed 가정이 필요하다.
예측 확률·매매 판단은 생성하지 않으며 AI가 계산한 금액은 사용하지 않는다.
"""
from datetime import date
import math
import re


CASE_IDS = ('bear', 'base', 'bull')
INPUTS = {
    'equity-sales': {'revenue', 'multiple', 'shares'},
    'ev-sales': {'revenue', 'multiple', 'shares', 'net_cash'},
    'earnings': {'net_income', 'multiple', 'shares'},
}
INPUT_UNITS = {'revenue': 'USD', 'multiple': 'ratio', 'shares': 'shares',
               'net_cash': 'USD', 'net_income': 'USD'}
LEGACY_REASON = '이전 분석에는 금액 시나리오가 없습니다.'
DAY = re.compile(r'^\d{4}-\d{2}-\d{2}$')
MAX_ASSUMPTIONS = 30
MAX_EVIDENCE = 30
MAX_DRIVERS = 12
# 계산 결과처럼 보이는 모델 필드는 받아도 폐기하고 Python으로 다시 계산한다.
MODEL_AMOUNTS = {'computed', 'price', 'equity_value', 'enterprise_value', 'upside_pct'}
CASE_FIELDS = {'id', 'title', 'horizon', 'narrative', 'drivers', 'assumptions',
               'evidence', 'invalidation', 'method', 'inputs', 'rerating'} | MODEL_AMOUNTS


def _error(field, reason):
    raise ValueError(f'scenario-{reason}:{field}')


def _object(value, field):
    if not isinstance(value, dict):
        _error(field, 'not-object')
    return value


def _fields(value, allowed, field):
    if any(key not in allowed for key in value):
        _error(field, 'unknown-field')


def _text(value, field, maximum, empty=False):
    if not isinstance(value, str):
        _error(field, 'not-text')
    # 공백으로 제한을 우회하거나 원문을 조용히 자르지 않는다.
    if len(value) > maximum:
        _error(field, 'text-too-long')
    value = value.strip()
    if not value and not empty:
        _error(field, 'text-required')
    return value


def _number(value, field):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        _error(field, 'not-number')
    try:
        value = float(value)
    except (OverflowError, ValueError):
        _error(field, 'number-not-finite')
    if not math.isfinite(value):
        _error(field, 'number-not-finite')
    return value


def _list(value, field, maximum, minimum=1):
    if not isinstance(value, list) or not minimum <= len(value) <= maximum:
        _error(field, 'list-invalid')
    return value


def _citations(value, allowed, field):
    rows = _list(value, field, MAX_EVIDENCE)
    clean = []
    for item in rows:
        item = _text(item, field, 240)
        if item not in allowed:
            _error(field, 'evidence-not-allowed')
        if item not in clean:
            clean.append(item)
    return clean


def _horizon(value, as_of, limit, field):
    value = _text(value, field, 10)
    if not DAY.fullmatch(value):
        _error(field, 'date-invalid')
    try:
        day = date.fromisoformat(value)
    except ValueError:
        _error(field, 'date-invalid')
    if not as_of < day <= limit:
        _error(field, 'horizon-out-of-range')
    return value


def _current_price(packet):
    zone = packet.get('priceZone')
    market = packet.get('market')
    valuation = market.get('valuation') if isinstance(market, dict) else None
    price = valuation.get('price') if isinstance(valuation, dict) else None
    candidates = [zone.get('price') if isinstance(zone, dict) else None,
                  price.get('close') if isinstance(price, dict) else None]
    for candidate in candidates:
        try:
            number = _number(candidate, 'current-price')
        except ValueError:
            continue
        if number > 0:
            return number
    return None


def _positive(value):
    try:
        value = _number(value, 'observed')
    except ValueError:
        return None
    return value if value > 0 else None


def _period(row):
    period = row.get('period')
    if isinstance(period, dict):
        return {'start': period.get('start'), 'end': period.get('end')}
    return {'start': row.get('period_start'), 'end': row.get('period_end', row.get('date'))}


def _observed(row, name, value=None):
    return {'id': name, 'value': row.get('value') if value is None else value,
            'sources': list(dict.fromkeys(row.get('sources') or [
                item for item in (row.get('fact_id'), row.get('source_doc_id')) if item])),
            'period': _period(row)}


def current_multiple(packet, method):
    """모델 입력과 가격 참고표를 쓰지 않고 서버 관측 묶음에서 비교 배수를 만든다."""
    market = packet.get('market') or {}
    valuation = market.get('valuation') or {}
    metrics = {row.get('id'): row for row in valuation.get('metrics', []) if isinstance(row, dict)}
    derived = {row.get('id'): row for row in packet.get('derived', []) if isinstance(row, dict)}
    facts = [row for row in packet.get('facts', []) if isinstance(row, dict)]
    if method == 'earnings':
        pe = metrics.get('pe-ttm') or {}
        value = _positive(pe.get('value'))
        if value is None:
            return None
        eps = derived.get('eps-diluted-ttm') or {}
        if (_positive(eps.get('value')) is None
                or _positive((valuation.get('price') or {}).get('close')) is None):
            return None
        # P/E는 서버의 price/eps-ttm 값이다. 미래 입력의 순이익과 같은 관측 분모가 아니다.
        basis = {'id': 'pe-ttm', 'method': pe.get('method', 'price/eps-ttm'),
                 'numerator': _observed(valuation.get('price') or {}, 'price',
                                        (valuation.get('price') or {}).get('close')),
                 'denominator': _observed(eps, 'eps-diluted-ttm'),
                 'sources': list(pe.get('sources') or []), 'period': _period(eps)}
    else:
        revenue = derived.get('revenue-ttm') or {}
        denominator = _positive(revenue.get('value'))
        if denominator is None:
            return None
        if method == 'ev-sales':
            enterprise = metrics.get('enterprise-value') or {}
            numerator = _positive(enterprise.get('value'))
            if numerator is None:
                return None
            numerator_basis = _observed(enterprise, 'enterprise-value', numerator)
            source_rows = {row.get('fact_id'): row for row in facts}
            price_row = valuation.get('price') or {}
            if price_row.get('fact_id'):
                source_rows[price_row['fact_id']] = price_row
            numerator_basis['period'] = {
                source: _period(source_rows[source]) for source in numerator_basis['sources']
                if source in source_rows}
            formula, name = 'enterprise-value/revenue-ttm', 'ev-sales-ttm'
        else:
            # 가중평균 희석주식수나 과거 주식수로 대체하지 않는다. 최신 관측이 무효면 미확인이다.
            shares = [row for row in facts if row.get('metric') == 'shares_outstanding']
            if not shares:
                return None
            share = max(shares, key=lambda row: (row.get('period_end') or '', row.get('fact_id') or ''))
            price = valuation.get('price') or {}
            share_value, price_value = _positive(share.get('value')), _positive(price.get('close'))
            if share_value is None or price_value is None:
                return None
            numerator = _positive(price_value * share_value)
            if numerator is None:
                return None
            price_basis = _observed(price, 'price', price_value)
            shares_basis = _observed(share, 'shares_outstanding', share_value)
            numerator_basis = {'id': 'market-cap', 'value': numerator,
                               'sources': list(dict.fromkeys(price_basis['sources'] + shares_basis['sources'])),
                               'period': {'price': price_basis['period'], 'shares': shares_basis['period']},
                               'price': price_basis, 'shares': shares_basis}
            formula, name = 'price*shares-outstanding/revenue-ttm', 'psr-ttm'
        value = _positive(numerator / denominator)
        if value is None:
            return None
        denominator_basis = _observed(revenue, 'revenue-ttm', denominator)
        basis = {'id': name, 'method': formula, 'numerator': numerator_basis,
                 'denominator': denominator_basis,
                 'sources': list(dict.fromkeys(numerator_basis['sources'] + denominator_basis['sources'])),
                 'period': {'numerator': numerator_basis['period'], 'denominator': denominator_basis['period']}}
    return {'value': value, 'basis': basis}


def _rerating(raw, allowed, required, current, future_multiple, field):
    if raw is None:
        if required:
            _error(field, 'rerating-required')
        return None
    raw = _object(raw, field)
    _fields(raw, {'direction', 'rationale', 'catalysts', 'risks', 'evidence'}, field)
    direction = raw.get('direction')
    if direction not in ('expand', 'flat', 'compress'):
        _error(field, 'rerating-direction-invalid')
    if current is not None:
        observed = current['value']
        expected = ('flat' if future_multiple == observed
                    else 'expand' if future_multiple > observed else 'compress')
        if direction != expected:
            _error(field, 'rerating-direction-mismatch')
    return {'direction': direction,
            'rationale': _text(raw.get('rationale'), f'{field}.rationale', 1200),
            'catalysts': [_text(row, f'{field}.catalysts', 500)
                          for row in _list(raw.get('catalysts'), f'{field}.catalysts', MAX_DRIVERS)],
            'risks': [_text(row, f'{field}.risks', 500)
                      for row in _list(raw.get('risks'), f'{field}.risks', MAX_DRIVERS)],
            'evidence': _citations(raw.get('evidence'), allowed, f'{field}.evidence')}


def _inputs(raw, method, field):
    raw = _object(raw, field)
    required = INPUTS[method]
    optional = {'revenue'} if method == 'earnings' else set()
    _fields(raw, required | optional, field)
    if not required <= raw.keys():
        _error(field, 'inputs-required')
    clean = {}
    for name, value in raw.items():
        number = _number(value, f'{field}.{name}')
        if name in ('multiple', 'shares', 'net_income') and number <= 0:
            _error(f'{field}.{name}', 'number-not-positive')
        if name == 'revenue' and number < 0:
            _error(f'{field}.{name}', 'number-negative')
        clean[name] = number
    return clean


def _assumptions(raw, inputs, allowed, field):
    rows = _list(raw, field, MAX_ASSUMPTIONS)
    clean, seen = [], set()
    for index, item in enumerate(rows):
        label = f'{field}[{index}]'
        item = _object(item, label)
        _fields(item, {'name', 'value', 'unit', 'rationale', 'evidence', 'kind'}, label)
        name = _text(item.get('name'), f'{label}.name', 100)
        if name in seen:
            _error(label, 'assumption-name-duplicate')
        seen.add(name)
        if item.get('kind') != 'assumed':
            _error(label, 'assumption-kind-invalid')
        value = _number(item.get('value'), f'{label}.value')
        unit = _text(item.get('unit'), f'{label}.unit', 60)
        if name in inputs:
            if value != inputs[name]:
                _error(label, 'assumption-value-mismatch')
            if unit != INPUT_UNITS[name]:
                _error(label, 'assumption-unit-mismatch')
        clean.append({'name': name, 'value': value, 'unit': unit,
                      'rationale': _text(item.get('rationale'), f'{label}.rationale', 1200),
                      'evidence': _citations(item.get('evidence'), allowed, f'{label}.evidence'),
                      'kind': 'assumed'})
    if not inputs.keys() <= seen:
        _error(field, 'input-assumptions-required')
    return clean


def _computed(inputs, method, current_price, field):
    enterprise = None
    if method == 'earnings':
        equity = inputs['net_income'] * inputs['multiple']
    elif method == 'ev-sales':
        enterprise = inputs['revenue'] * inputs['multiple']
        equity = enterprise + inputs['net_cash']
    else:
        equity = inputs['revenue'] * inputs['multiple']
    # 음수 순현금으로 주주가치가 음수여도 보존한다. 유한책임 주당가치 하한은 0.
    price = max(equity, 0.0) / inputs['shares']
    upside = ((price / current_price) - 1.0) * 100 if current_price is not None else None
    result = {'price': price, 'equity_value': equity, 'enterprise_value': enterprise,
              'upside_pct': upside}
    for name, value in result.items():
        if value is not None:
            _number(value, f'{field}.{name}')
    result['note'] = ('주주가치가 음수여서 원값은 보존하고 유한책임 주당가치 하한 0을 적용했습니다.'
                      if equity < 0 else '예상 입력 가정으로 계산한 조건부 금액이며 예측 확률이나 매매 지시가 아닙니다.')
    return result


def _comparison(computed, inputs, method, current, horizon, field):
    denominator = 'net_income' if method == 'earnings' else 'revenue'
    result = {'current_multiple': None, 'current_multiple_basis': None,
              'future_multiple': inputs['multiple'],
              'future_multiple_basis': {'id': denominator, 'value': inputs[denominator],
                                        'kind': 'assumed', 'period': {'horizon': horizon}},
              'multiple_change_pct': None, 'counterfactual_price': None,
              'multiple_effect_price': None, 'multiple_effect_pct': None,
              'rerating_note': '현재 비교가능 배수 미확인: 재평가 방향은 전망 주장일 뿐이며 비교 금액을 계산하지 않았습니다.'}
    if current is None:
        return result
    unchanged = dict(inputs, multiple=current['value'])
    counterfactual = _computed(unchanged, method, None, field)['price']
    effect = computed['price'] - counterfactual
    result.update(current_multiple=current['value'], current_multiple_basis=current['basis'],
                  multiple_change_pct=(inputs['multiple'] / current['value'] - 1.0) * 100,
                  counterfactual_price=counterfactual, multiple_effect_price=effect,
                  multiple_effect_pct=(effect / counterfactual * 100 if counterfactual > 0 else None),
                  rerating_note=('현재 배수는 과거 관측 분모 기준이고 미래 배수는 예상 실적 기준입니다. '
                                 '동일 미래 실적·순현금·주식수에서 배수만 바꾼 차이이며 주가 수익률과 다릅니다.'
                                 + (' 현재배수 적용 가격이 0이어서 재평가 영향률은 미확인입니다.'
                                    if counterfactual == 0 else '')))
    for name in ('current_multiple', 'multiple_change_pct', 'counterfactual_price',
                 'multiple_effect_price', 'multiple_effect_pct'):
        if result[name] is not None:
            _number(result[name], f'{field}.{name}')
    return result


def validate(raw, packet, require_rerating=False):
    """정규화한 시나리오 dict를 반환한다. 계약 위반은 ValueError로 거부한다.

    입력 금액은 USD, 주식수는 개수, 배수 단위는 ratio다. 입력마다 같은 이름·값·단위의
    가정 레코드가 필요하다. earnings는 양수 순이익에만 적용한다. 서로 다른 방법을
    허용하지만 세 미래 시점은 같아야 한다. bear/base/bull 가격 순서와 넘침도 검사한다.
    """
    if raw is None:
        return {'status': 'legacy', 'reason': LEGACY_REASON, 'cases': []}
    raw = _object(raw, 'scenarios')
    _fields(raw, {'status', 'reason', 'cases'}, 'scenarios')
    status = raw.get('status')
    if status not in ('ready', 'insufficient'):
        _error('status', 'status-invalid')
    if status == 'insufficient':
        reason = _text(raw.get('reason'), 'reason', 1000)
        if raw.get('cases') != []:
            _error('cases', 'insufficient-cases-not-empty')
        return {'status': status, 'reason': reason, 'cases': []}
    reason = _text(raw.get('reason', ''), 'reason', 1000, empty=True)
    cases = _list(raw.get('cases'), 'cases', 3, minimum=3)
    packet = _object(packet, 'packet')
    try:
        as_of_raw = packet['as_of']
        if not isinstance(as_of_raw, str) or not DAY.fullmatch(as_of_raw[:10]):
            raise ValueError
        as_of = date.fromisoformat(as_of_raw[:10])
        try:
            limit = as_of.replace(year=as_of.year + 5)
        except ValueError:
            limit = as_of.replace(year=as_of.year + 5, day=28)
    except (KeyError, ValueError, OverflowError):
        _error('packet.as_of', 'date-invalid')
    allowed_raw = packet.get('citations')
    if not isinstance(allowed_raw, (list, tuple, set, dict)):
        _error('packet.citations', 'list-invalid')
    if any(not isinstance(item, str) for item in allowed_raw):
        _error('packet.citations', 'list-invalid')
    allowed = set(allowed_raw)
    current_price = _current_price(packet)
    clean = {}
    for index, item in enumerate(cases):
        field = f'cases[{index}]'
        item = _object(item, field)
        _fields(item, CASE_FIELDS, field)
        case_id = item.get('id')
        if case_id not in CASE_IDS:
            _error(field, 'case-id-invalid')
        if case_id in clean:
            _error(field, 'case-id-duplicate')
        method = item.get('method')
        if not isinstance(method, str) or method not in INPUTS:
            _error(field, 'method-invalid')
        inputs = _inputs(item.get('inputs'), method, f'{field}.inputs')
        drivers = [_text(driver, f'{field}.drivers', 500)
                   for driver in _list(item.get('drivers'), f'{field}.drivers', MAX_DRIVERS)]
        current = current_multiple(packet, method)
        rerating = _rerating(item.get('rerating'), allowed, require_rerating, current,
                             inputs['multiple'], f'{field}.rerating')
        clean[case_id] = {
            'id': case_id, 'title': _text(item.get('title'), f'{field}.title', 160),
            'horizon': _horizon(item.get('horizon'), as_of, limit, f'{field}.horizon'),
            'narrative': _text(item.get('narrative'), f'{field}.narrative', 3000),
            'drivers': drivers,
            'assumptions': _assumptions(item.get('assumptions'), inputs, allowed,
                                        f'{field}.assumptions'),
            'evidence': _citations(item.get('evidence'), allowed, f'{field}.evidence'),
            'invalidation': _text(item.get('invalidation'), f'{field}.invalidation', 1200),
            'method': method, 'inputs': inputs,
            'computed': _computed(inputs, method, current_price, f'{field}.computed'),
        }
        if rerating is not None:
            clean[case_id]['rerating'] = rerating
        clean[case_id]['computed'].update(_comparison(
            clean[case_id]['computed'], inputs, method, current, clean[case_id]['horizon'],
            f'{field}.computed'))
    ordered = [clean[case_id] for case_id in CASE_IDS]
    if len({item['horizon'] for item in ordered}) != 1:
        _error('cases', 'horizon-mismatch')
    prices = [item['computed']['price'] for item in ordered]
    if not prices[0] <= prices[1] <= prices[2]:
        _error('cases', 'price-order-invalid')
    return {'status': status, 'reason': reason, 'cases': ordered}
