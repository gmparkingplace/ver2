"""기업별 가정·금액 시나리오의 순수 검증 검사. 외부 요청과 DB 쓰기가 없다."""
from copy import deepcopy
from pathlib import Path
import json
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import scenarios  # noqa: E402


PACKET = {
    'as_of': '2026-11-15T10:00:00Z',
    'citations': ['fact-revenue', 'fact-shares', 'doc-business'],
    'facts': [{'fact_id': 'fact-revenue', 'metric': 'revenue', 'value': 800},
              {'fact_id': 'fact-shares', 'metric': 'shares_outstanding', 'value': 100}],
    'derived': [{'id': 'revenue-ttm', 'value': 800, 'sources': ['fact-revenue']}],
    'priceZone': {'price': 10},
}
UNITS = {'revenue': 'USD', 'multiple': 'ratio', 'shares': 'shares',
         'net_cash': 'USD', 'net_income': 'USD'}


def make_case(case_id, method, inputs):
    return {
        'id': case_id, 'title': {'bear': '보수', 'base': '기준', 'bull': '낙관'}[case_id],
        'horizon': '2028-11-15',
        'narrative': '제품 도입 속도가 매출을 바꾸고 예상 평가배수와 주식수를 거쳐 주당가치로 연결됩니다.',
        'drivers': ['고객 계약 증가', '제품 단가와 수익성'],
        'assumptions': [
            {'name': name, 'value': value, 'unit': UNITS[name], 'kind': 'assumed',
             'rationale': ('현재 주식수 100개와 달리 자사주 매입으로 감소한다고 가정합니다.'
                           if name == 'shares' else
                           '최근 연매출 800의 보고 기간을 기준으로 제품 도입과 계약 변화를 가정합니다.'),
             'evidence': ['fact-shares' if name == 'shares' else 'fact-revenue', 'doc-business']}
            for name, value in inputs.items()],
        'evidence': ['fact-revenue', 'doc-business'],
        'invalidation': '계약 갱신이 줄거나 자금 조달 조건이 달라지면 다시 계산합니다.',
        'method': method, 'inputs': inputs,
    }


def payload():
    return {'status': 'ready', 'cases': [
        make_case('bear', 'ev-sales', {'revenue': 1000, 'multiple': 1, 'shares': 100, 'net_cash': -500}),
        make_case('base', 'equity-sales', {'revenue': 1200, 'multiple': 2, 'shares': 100}),
        make_case('bull', 'earnings', {'net_income': 200, 'multiple': 20, 'shares': 80, 'revenue': 1500}),
    ]}


def set_input(raw, name, value, index=0):
    case = raw['cases'][index]
    case['inputs'][name] = value
    for assumption in case['assumptions']:
        if assumption['name'] == name:
            assumption['value'] = value


def test_legacy_cache_and_insufficient_have_no_cases():
    assert scenarios.validate(None, {}) == {
        'status': 'legacy', 'reason': '이전 분석에는 금액 시나리오가 없습니다.', 'cases': []}
    assert scenarios.validate({'status': 'insufficient', 'reason': ' 근거가 부족합니다. ', 'cases': []}, {}) == {
        'status': 'insufficient', 'reason': '근거가 부족합니다.', 'cases': []}


def test_mixed_methods_recalculate_business_financial_per_share_values():
    raw = payload()
    raw['cases'].reverse()
    raw['cases'][0]['computed'] = {'price': 999999, 'upside_pct': 9000}
    raw['cases'][0]['price'] = 999999
    original = deepcopy(raw)
    clean = scenarios.validate(raw, PACKET)
    assert raw == original
    assert clean['reason'] == ''
    assert [case['id'] for case in clean['cases']] == ['bear', 'base', 'bull']
    bear, base, bull = [case['computed'] for case in clean['cases']]
    assert bear['enterprise_value'] == 1000
    assert bear['equity_value'] == 500
    assert bear['price'] == 5
    assert bear['upside_pct'] == -50
    assert base['enterprise_value'] is None
    assert base['equity_value'] == 2400
    assert base['price'] == 24
    assert base['upside_pct'] == pytest.approx(140)
    assert bull['enterprise_value'] is None
    assert bull['equity_value'] == 4000
    assert bull['price'] == 50
    assert bull['upside_pct'] == 400
    assert 'price' not in clean['cases'][2]
    json.dumps(clean, allow_nan=False)


def test_dilution_uses_expected_shares_not_current_and_allows_buybacks():
    raw = payload()
    set_input(raw, 'shares', 200, index=1)
    clean = scenarios.validate(raw, PACKET)
    assert clean['cases'][1]['computed']['price'] == 12
    assert clean['cases'][2]['inputs']['shares'] == 80  # 현재 100보다 감소 허용.
    assert clean['cases'][2]['computed']['price'] == 50
    assert clean['cases'][2]['assumptions'][2]['evidence'] == ['fact-shares', 'doc-business']


def test_ev_net_cash_is_added_and_negative_equity_has_zero_price_floor():
    raw = payload()
    set_input(raw, 'net_cash', -1500)
    computed = scenarios.validate(raw, PACKET)['cases'][0]['computed']
    assert computed['enterprise_value'] == 1000
    assert computed['equity_value'] == -500
    assert computed['price'] == 0
    assert computed['upside_pct'] == -100
    assert '음수' in computed['note'] and '하한 0' in computed['note']
    set_input(raw, 'net_cash', 500)
    assert scenarios.validate(raw, PACKET)['cases'][0]['computed']['price'] == 15


@pytest.mark.parametrize('price', [None, 0, -1, True, float('nan'), float('inf'), '10'])
def test_missing_or_unusable_current_price_leaves_return_null(price):
    packet = deepcopy(PACKET)
    packet['priceZone']['price'] = price
    clean = scenarios.validate(payload(), packet)
    assert all(case['computed']['upside_pct'] is None for case in clean['cases'])
    assert clean['cases'][1]['computed']['price'] == 24


def test_market_price_fallback_and_price_zone_precedence():
    packet = deepcopy(PACKET)
    packet['market'] = {'valuation': {'price': {'close': 20}}}
    assert scenarios.validate(payload(), packet)['cases'][1]['computed']['upside_pct'] == pytest.approx(140)
    packet['priceZone']['price'] = None
    assert scenarios.validate(payload(), packet)['cases'][1]['computed']['upside_pct'] == pytest.approx(20)


@pytest.mark.parametrize('horizon', [
    '2026-11-15', '2026-11-14', '2031-11-16', '2028-02-30', '2028-1-01',
    '20281115', '2028-11-15T00:00:00Z', None, True,
])
def test_horizon_requires_future_calendar_date_within_five_years(horizon):
    raw = payload()
    for case in raw['cases']:
        case['horizon'] = horizon
    with pytest.raises(ValueError):
        scenarios.validate(raw, PACKET)


def test_five_year_boundary_and_leap_day_are_calendar_based():
    raw = payload()
    for case in raw['cases']:
        case['horizon'] = '2031-11-15'
    assert scenarios.validate(raw, PACKET)['cases'][0]['horizon'] == '2031-11-15'
    packet = deepcopy(PACKET)
    packet['as_of'] = '2024-02-29T10:00:00Z'
    for case in raw['cases']:
        case['horizon'] = '2029-02-28'
    scenarios.validate(raw, packet)
    raw['cases'][0]['horizon'] = '2029-03-01'
    with pytest.raises(ValueError, match='horizon-out-of-range'):
        scenarios.validate(raw, packet)


def test_three_cases_have_same_horizon():
    raw = payload()
    raw['cases'][1]['horizon'] = '2029-11-15'
    with pytest.raises(ValueError, match='horizon-mismatch'):
        scenarios.validate(raw, PACKET)


@pytest.mark.parametrize('target', ['case', 'assumption'])
@pytest.mark.parametrize('evidence', [[], None, 'fact-revenue', ['invented'], [True], [{}]])
def test_all_evidence_is_nonempty_list_of_allowed_packet_ids(target, evidence):
    raw = payload()
    row = raw['cases'][0] if target == 'case' else raw['cases'][0]['assumptions'][0]
    row['evidence'] = evidence
    with pytest.raises(ValueError):
        scenarios.validate(raw, PACKET)


def test_derived_label_is_not_a_citation_unless_explicitly_allowed():
    raw = payload()
    raw['cases'][0]['evidence'] = ['revenue-ttm']
    with pytest.raises(ValueError, match='evidence-not-allowed'):
        scenarios.validate(raw, PACKET)
    packet = deepcopy(PACKET)
    packet['citations'].append('revenue-ttm')
    scenarios.validate(raw, packet)


def test_each_input_has_matching_assumed_value_unit_and_explanation():
    mutations = [
        lambda row: row['assumptions'].pop(),
        lambda row: row['assumptions'][0].update(value=123),
        lambda row: row['assumptions'][0].update(unit='USD millions'),
        lambda row: row['assumptions'][0].update(kind='observed'),
        lambda row: row['assumptions'][0].update(rationale=''),
        lambda row: row['assumptions'].append(deepcopy(row['assumptions'][0])),
    ]
    for mutate in mutations:
        raw = payload()
        mutate(raw['cases'][0])
        with pytest.raises(ValueError):
            scenarios.validate(raw, PACKET)


def test_extra_numeric_assumptions_are_allowed_and_keep_explicit_status():
    raw = payload()
    raw['cases'][0]['assumptions'].append({
        'name': '고객 계약 성장률', 'value': 12, 'unit': '%', 'kind': 'assumed',
        'rationale': '최근 고객군의 갱신을 토대로 한 가정입니다.', 'evidence': ['doc-business']})
    clean = scenarios.validate(raw, PACKET)
    assert clean['cases'][0]['assumptions'][-1]['value'] == 12
    assert clean['cases'][0]['assumptions'][-1]['kind'] == 'assumed'


@pytest.mark.parametrize('value', [True, False, float('nan'), float('inf'), -float('inf'), '100', None, 10 ** 1000])
def test_nonfinite_bool_nonnumeric_and_huge_integer_inputs_are_rejected(value):
    raw = payload()
    set_input(raw, 'revenue', value)
    with pytest.raises(ValueError):
        scenarios.validate(raw, PACKET)


@pytest.mark.parametrize('name,value,index', [
    ('shares', -1, 0), ('shares', 0, 0), ('multiple', 0, 0), ('multiple', -1, 0),
    ('revenue', -1, 0), ('net_income', -1, 2), ('net_income', 0, 2),
])
def test_invalid_signs_are_rejected(name, value, index):
    raw = payload()
    set_input(raw, name, value, index)
    with pytest.raises(ValueError):
        scenarios.validate(raw, PACKET)


@pytest.mark.parametrize('field', ['product', 'price', 'return'])
def test_finite_inputs_cannot_overflow_calculated_values(field):
    raw = payload()
    packet = deepcopy(PACKET)
    if field == 'product':
        set_input(raw, 'revenue', 1e308)
        set_input(raw, 'multiple', 100)
    elif field == 'price':
        set_input(raw, 'shares', 5e-324)
    else:
        packet['priceZone']['price'] = 5e-324
    with pytest.raises(ValueError, match='number-not-finite'):
        scenarios.validate(raw, packet)


def test_bear_base_bull_price_order_is_enforced_after_recalculation():
    raw = payload()
    set_input(raw, 'multiple', 10, index=1)
    with pytest.raises(ValueError, match='price-order-invalid'):
        scenarios.validate(raw, PACKET)
    raw = payload()
    set_input(raw, 'revenue', 500, index=1)
    set_input(raw, 'multiple', 1, index=1)
    clean = scenarios.validate(raw, PACKET)
    assert clean['cases'][0]['computed']['price'] == clean['cases'][1]['computed']['price']


@pytest.mark.parametrize('raw', [
    {}, [], True, '', {'status': 'legacy', 'cases': []},
    {'status': 'insufficient', 'reason': '', 'cases': []},
    {'status': 'insufficient', 'reason': '자료 부족', 'cases': [{}]},
    {'status': 'insufficient', 'reason': '자료 부족'},
    {'status': 'ready', 'cases': []},
])
def test_invalid_root_schema_is_rejected(raw):
    with pytest.raises(ValueError):
        scenarios.validate(raw, PACKET)


def test_bad_case_schema_and_forecast_probability_are_rejected():
    mutations = [
        lambda raw: raw['cases'].pop(),
        lambda raw: raw['cases'].append(deepcopy(raw['cases'][0])),
        lambda raw: raw['cases'].__setitem__(0, []),
        lambda raw: raw['cases'][0].update(id='base'),
        lambda raw: raw['cases'][0].update(id='optimistic'),
        lambda raw: raw['cases'][0].update(method='fixed-table'),
        lambda raw: raw['cases'][0].update(method=[]),
        lambda raw: raw['cases'][0].update(drivers=[]),
        lambda raw: raw['cases'][0].update(drivers='계약'),
        lambda raw: raw['cases'][0].update(inputs=[]),
        lambda raw: raw['cases'][0]['inputs'].pop('net_cash'),
        lambda raw: raw['cases'][1]['inputs'].update(net_cash=0),
        lambda raw: raw['cases'][0].update(probability=0.6),
    ]
    for mutate in mutations:
        raw = payload()
        mutate(raw)
        with pytest.raises(ValueError):
            scenarios.validate(raw, PACKET)


@pytest.mark.parametrize('field,maximum', [('title', 160), ('narrative', 3000), ('invalidation', 1200)])
def test_case_text_is_required_bounded_and_not_silently_truncated(field, maximum):
    for value in ('', ' ' * (maximum + 1), '가' * (maximum + 1), True):
        raw = payload()
        raw['cases'][0][field] = value
        with pytest.raises(ValueError):
            scenarios.validate(raw, PACKET)


def test_assumption_and_driver_sizes_are_bounded():
    mutations = [
        lambda row: row.update(drivers=['설명'] * 13),
        lambda row: row.update(drivers=['가' * 501]),
        lambda row: row['assumptions'][0].update(rationale='가' * 1201),
        lambda row: row['assumptions'][0].update(name='가' * 101),
        lambda row: row.update(assumptions=row['assumptions'] * 8),
        lambda row: row.update(evidence=['fact-revenue'] * 31),
    ]
    for mutate in mutations:
        raw = payload()
        mutate(raw['cases'][0])
        with pytest.raises(ValueError):
            scenarios.validate(raw, PACKET)


def test_packet_date_and_allowed_ids_schema_fail_as_value_error():
    for field, value in [('as_of', None), ('as_of', 'bad-date'), ('citations', None),
                         ('citations', [{}])]:
        packet = deepcopy(PACKET)
        packet[field] = value
        with pytest.raises(ValueError):
            scenarios.validate(payload(), packet)


def observed_packet():
    packet = deepcopy(PACKET)
    packet['facts'][0].update(unit='USD', period_start='2025-10-01', period_end='2026-09-30')
    packet['facts'][1].update(unit='shares', period_end='2026-09-30')
    packet['facts'].extend([
        {'fact_id': 'older-shares', 'metric': 'shares_outstanding', 'value': 10000,
         'period_end': '2025-09-30'},
        {'fact_id': 'diluted-shares', 'metric': 'shares_diluted', 'value': 99999,
         'period_end': '2026-11-01'},
        {'fact_id': 'fact-cash', 'metric': 'cash', 'value': 100, 'period_end': '2026-09-30'},
        {'fact_id': 'fact-debt', 'metric': 'debt_long_term', 'value': 300, 'period_end': '2026-09-30'},
    ])
    packet['derived'][0]['period'] = {'start': '2025-10-01', 'end': '2026-09-30'}
    packet['derived'].append({'id': 'eps-diluted-ttm', 'value': 2,
                              'sources': ['fact-eps'],
                              'period': {'start': '2025-10-01', 'end': '2026-09-30'}})
    packet['citations'] += ['fact-price', 'doc-price', 'fact-cash', 'fact-debt', 'fact-eps', 'rerating-only']
    packet['market'] = {'valuation': {
        'price': {'close': 10, 'date': '2026-11-14', 'fact_id': 'fact-price', 'source_doc_id': 'doc-price'},
        'metrics': [
            {'id': 'pe-ttm', 'value': 5, 'method': 'price/eps-ttm', 'sources': ['fact-price', 'fact-eps']},
            {'id': 'enterprise-value', 'value': 1200,
             'sources': ['fact-price', 'fact-shares', 'fact-cash', 'fact-debt']},
        ],
    }}
    # 참고표에 극단적인 값이 있어도 현재 배수 산출에는 쓰지 않는다.
    packet['priceZone']['psr'] = {'current': 9999}
    return packet


def with_rerating(raw=None):
    raw = payload() if raw is None else raw
    for case in raw['cases']:
        case['rerating'] = {'direction': 'compress' if case['id'] == 'bear' else 'expand',
                            'rationale': '현재 관측 배수와 미래 예상 배수의 차이를 가정합니다.',
                            'catalysts': ['제품 도입 확대'], 'risks': ['금리와 조달 부담'],
                            'evidence': ['rerating-only']}
    return raw


def test_current_observations_and_future_denominators_are_separate():
    packet = observed_packet()
    raw = with_rerating()
    clean = scenarios.validate(raw, packet, require_rerating=True)
    bear, base, bull = [case['computed'] for case in clean['cases']]
    assert [case['computed']['current_multiple'] for case in clean['cases']] == [1.5, 1.25, 5]
    assert base['current_multiple_basis']['method'] == 'price*shares-outstanding/revenue-ttm'
    assert base['current_multiple_basis']['denominator']['value'] == 800
    assert base['current_multiple_basis']['denominator']['period']['end'] == '2026-09-30'
    assert base['current_multiple_basis']['numerator']['shares']['value'] == 100
    assert base['current_multiple_basis']['numerator']['price']['period']['end'] == '2026-11-14'
    assert base['future_multiple_basis'] == {'id': 'revenue', 'value': 1200, 'kind': 'assumed',
                                             'period': {'horizon': '2028-11-15'}}
    assert base['counterfactual_price'] == 15
    assert base['multiple_effect_price'] == 9
    assert base['multiple_change_pct'] == pytest.approx(60)
    assert base['multiple_effect_pct'] == pytest.approx(60)
    assert bear['counterfactual_price'] == 10  # 미래 순현금 -500 그대로, 현재 순현금으로 대체 금지.
    assert bear['multiple_effect_price'] == -5
    assert bear['multiple_effect_pct'] == -50
    assert bear['current_multiple_basis']['numerator']['period']['fact-cash']['end'] == '2026-09-30'
    assert bull['current_multiple_basis']['denominator']['id'] == 'eps-diluted-ttm'
    assert bull['future_multiple_basis']['id'] == 'net_income'
    assert bull['counterfactual_price'] == 12.5  # 미래 주식수 80 유지.
    assert bull['multiple_effect_price'] == 37.5
    json.dumps(clean, allow_nan=False)


def test_rerating_required_only_for_new_generation_and_legacy_fields_remain_optional():
    clean = scenarios.validate(payload(), observed_packet())
    assert 'rerating' not in clean['cases'][0]
    with pytest.raises(ValueError, match='rerating-required'):
        scenarios.validate(payload(), observed_packet(), require_rerating=True)


@pytest.mark.parametrize('target,value', [
    ('direction', 'up'), ('direction', []), ('rationale', ''), ('rationale', '가' * 1201),
    ('catalysts', []), ('catalysts', '제품'), ('catalysts', ['가' * 501]),
    ('risks', []), ('risks', [True]), ('risks', ['위험'] * 13),
    ('evidence', []), ('evidence', ['invented']), ('current_multiple', 1),
])
def test_rerating_schema_rejects_invented_current_values_and_bad_evidence(target, value):
    raw = with_rerating()
    raw['cases'][0]['rerating'][target] = value
    with pytest.raises(ValueError):
        scenarios.validate(raw, observed_packet(), require_rerating=True)


@pytest.mark.parametrize('case_index,direction', [(0, 'expand'), (1, 'compress'), (2, 'flat')])
def test_direction_must_match_observed_multiple(case_index, direction):
    raw = with_rerating()
    raw['cases'][case_index]['rerating']['direction'] = direction
    with pytest.raises(ValueError, match='rerating-direction-mismatch'):
        scenarios.validate(raw, observed_packet(), require_rerating=True)


def test_flat_and_unbounded_future_multiple_are_allowed():
    raw = with_rerating()
    set_input(raw, 'multiple', 1.25, 1)
    raw['cases'][1]['rerating']['direction'] = 'flat'
    set_input(raw, 'multiple', 1000000, 2)
    clean = scenarios.validate(raw, observed_packet(), require_rerating=True)
    assert clean['cases'][1]['computed']['multiple_change_pct'] == 0
    assert clean['cases'][2]['inputs']['multiple'] == 1000000


def test_missing_current_multiple_does_not_constrain_outlook_direction_or_invent_comparison():
    raw = with_rerating()
    packet = deepcopy(PACKET)
    packet['citations'].append('rerating-only')
    for case in raw['cases']:
        case['rerating']['direction'] = 'compress'
    clean = scenarios.validate(raw, packet, require_rerating=True)
    for case in clean['cases']:
        computed = case['computed']
        for field in ('current_multiple', 'current_multiple_basis', 'multiple_change_pct',
                      'counterfactual_price', 'multiple_effect_price', 'multiple_effect_pct'):
            assert computed[field] is None
        assert '미확인' in computed['rerating_note'] and '전망 주장' in computed['rerating_note']


@pytest.mark.parametrize('bad', [None, 0, -1, True, float('nan'), float('inf'), '100', 10 ** 1000])
def test_nonpositive_nonfinite_and_bool_observed_basis_is_unavailable(bad):
    packet = observed_packet()
    packet['derived'][0]['value'] = bad
    assert scenarios.current_multiple(packet, 'equity-sales') is None
    assert scenarios.current_multiple(packet, 'ev-sales') is None
    packet = observed_packet()
    packet['facts'][1]['value'] = bad
    assert scenarios.current_multiple(packet, 'equity-sales') is None
    packet = observed_packet()
    packet['market']['valuation']['metrics'][0]['value'] = bad
    assert scenarios.current_multiple(packet, 'earnings') is None
    packet['market']['valuation']['metrics'][1]['value'] = bad
    assert scenarios.current_multiple(packet, 'ev-sales') is None


def test_current_psr_never_falls_back_to_diluted_shares_or_reference_price():
    packet = observed_packet()
    packet['facts'] = [row for row in packet['facts'] if row['metric'] != 'shares_outstanding']
    assert scenarios.current_multiple(packet, 'equity-sales') is None
    packet = observed_packet()
    packet['market']['valuation']['price']['close'] = None
    assert scenarios.current_multiple(packet, 'equity-sales') is None
    assert scenarios.current_multiple(packet, 'earnings') is None


def test_counterfactual_zero_keeps_effect_but_percentage_is_unavailable():
    raw = with_rerating()
    set_input(raw, 'net_cash', -2000)
    clean = scenarios.validate(raw, observed_packet(), require_rerating=True)
    computed = clean['cases'][0]['computed']
    assert computed['price'] == computed['counterfactual_price'] == 0
    assert computed['multiple_effect_price'] == 0
    assert computed['multiple_effect_pct'] is None
    assert '미확인' in computed['rerating_note']
