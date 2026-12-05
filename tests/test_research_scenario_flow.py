"""AI 입력 가정 → 서버 산술 → 영속 저장 → 종목별 요약. 외부 호출 없음."""
from test_research_analysis import build_store, valid_payload, FakeProvider
from ai_research import analysis, research_api


def scenario_payload(packet):
    payload = valid_payload(packet)
    citation = packet['citations'][0]
    cases = []
    for case_id, multiple in [('bear', 2), ('base', 4), ('bull', 8)]:
        inputs = {'revenue': 1_000, 'multiple': multiple, 'shares': 100, 'net_cash': -100}
        cases.append({
            'id': case_id, 'title': '수주 전환 가정 ' + case_id,
            'horizon': '2027-06-01', 'narrative': '수주 전환과 자금 소요의 가정입니다.',
            'drivers': ['수주 전환 → 매출 → 현금 소요 → 희석후 주당가치'],
            'method': 'ev-sales', 'inputs': inputs,
            'rerating': {'direction': 'expand', 'rationale': '현재 배수 미확인으로 확대는 전망 주장입니다.',
                         'catalysts': ['수주 가시성 개선'], 'risks': ['조달 비용 증가'],
                         'evidence': [packet['citations'][-1]]},
            'assumptions': [
                {'name': name, 'value': value, 'unit': 'shares' if name == 'shares' else 'ratio' if name == 'multiple' else 'USD',
                 'kind': 'assumed', 'rationale': '제공 실적을 기초로 사업 변화와 자금 조달을 가정했습니다.',
                 'evidence': [citation]}
                for name, value in inputs.items()],
            'evidence': [citation], 'invalidation': '매출 전환이 두 분기 지연',
            'price': 999999,
        })
    payload['scenarios'] = {'status': 'ready', 'reason': '기업별 사업 동인 민감도', 'cases': cases}
    return payload


def test_generate_store_summary_and_company_isolation(tmp_path):
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        provider = FakeProvider(scenario_payload(packet))
        report = analysis.analyze(db, 'AAPL', provider, as_of=packet['as_of'], created_at='2026-06-02T00:00:00Z')
        stored = db.result(report['run_id'])
        assert [c['computed']['price'] for c in stored['scenarios']['cases']] == [19, 39, 79]
        assert stored['scenarios']['cases'][0]['computed']['enterprise_value'] == 2000
        assert stored['scenarios']['cases'][0]['computed']['equity_value'] == 1900
        assert stored['scenarios']['cases'][0]['computed']['upside_pct'] is None
        assert stored['scenarios']['cases'][0]['computed']['counterfactual_price'] is None
        assert '미확인' in stored['scenarios']['cases'][0]['computed']['rerating_note']
        assert stored['scenarios']['cases'][0]['rerating']['evidence'][0] in stored['citations']
        assert db.run(report['run_id'])['prompt_version'] == 'multiple-rerating-v3'
        data = research_api.summary(db, 'AAPL', '2026-06-03T00:00:00Z')
        assert data['analysis']['scenarios'] == stored['scenarios']
        assert data['analysis']['verification']['ok']
        assert research_api.summary(db, 'VOYG', '2026-06-03T00:00:00Z')['analysis'] is None
        again = research_api.summary(db, 'AAPL', '2026-06-03T00:00:00Z')
        assert again['analysis']['run_id'] == report['run_id']
        assert len(db.list_runs('AAPL')) == 1
        prompt = provider.messages[1]['content']
        assert 'scenarios' in prompt and '희석후' in prompt and '고정 PSR' in prompt


def test_invalid_scenario_leaves_no_result_or_hypothesis(tmp_path):
    import pytest
    from ai_research import synthesis
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = scenario_payload(packet)
        payload['scenarios']['cases'][0]['assumptions'][0]['evidence'] = ['invented']
        with pytest.raises(synthesis.SynthesisError, match='evidence-not-allowed'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of=packet['as_of'])
        assert db.stats()['results'] == 0 and db.stats()['hypotheses'] == 0


def test_generation_requires_rerating_but_legacy_import_still_accepts_old_cases(tmp_path):
    import pytest
    from ai_research import synthesis
    with build_store(tmp_path) as db:
        packet = analysis.prepare(db, 'AAPL', '2026-06-01T00:00:00Z')['packet']
        payload = scenario_payload(packet)
        for case in payload['scenarios']['cases']:
            del case['rerating']
        with pytest.raises(synthesis.SynthesisError, match='rerating-required'):
            analysis.analyze(db, 'AAPL', FakeProvider(payload), as_of=packet['as_of'])
        assert db.stats()['results'] == db.stats()['hypotheses'] == 0
        report = analysis.import_payload(db, 'AAPL', payload, as_of=packet['as_of'])
        assert report['result']['scenarios']['status'] == 'ready'
        assert 'rerating' not in report['result']['scenarios']['cases'][0]


def test_rerating_and_observed_basis_evidence_are_unioned_into_result_citations(tmp_path):
    from test_research_scenarios import observed_packet, with_rerating
    from ai_research import synthesis
    packet = observed_packet()
    packet.update(company={'ticker': 'AAPL'}, events=[], coverage={'limitations': []})
    # 경로에 필요한 파생 지표는 실제 계산 수치와 별개로 검사 식별자를 보존한다.
    packet['derived'].append({'id': 'free-cash-flow-ttm', 'value': 100})
    payload = valid_payload(packet)
    payload['scenarios'] = with_rerating()
    payload['paths'][0]['evidence_for'] = ['fact-revenue', 'fact-shares']
    payload['citations'] = ['fact-revenue', 'fact-shares']
    payload['paths'][1]['evidence_for'] = ['doc-business']
    checked = synthesis.validate(payload, packet, require_scenarios=True)
    _, result = synthesis.to_records('run-citations', 'AAPL', checked, packet, '2026-11-15T10:00:00Z')
    assert {'rerating-only', 'fact-price', 'doc-price', 'fact-shares', 'fact-revenue',
            'fact-eps', 'fact-cash', 'fact-debt'} <= set(result.citations)


def test_prompt_exposes_only_server_observed_current_multiple_basis(tmp_path):
    import json
    from ai_research import prompts
    from test_research_scenarios import observed_packet
    packet = observed_packet()
    packet.update(company={'ticker': 'AAPL'}, events=[], coverage={'limitations': []})
    for row in packet['facts']:
        for key, value in {'unit': 'USD', 'basis': 'reported', 'period_start': None,
                           'fiscal_period': None, 'source_doc_id': 'doc-business',
                           'locator': '검사용'}.items():
            row.setdefault(key, value)
    body = prompts.compact(packet)
    assert body['current_multiples']['equity-sales']['value'] == 1.25
    assert body['current_multiples']['ev-sales']['value'] == 1.5
    assert body['current_multiples']['earnings']['value'] == 5
    text = json.dumps(prompts.build(packet), ensure_ascii=False)
    assert 'multiple-rerating-v3' in text and '제한이나 고정을 적용하지 않는다' in text
    assert 'rerating' in text and '전망 주장' in text
