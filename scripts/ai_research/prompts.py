"""AI에 전달할 근거 요약과 출력 계약.

프롬프트에는 저장된 사실·계산값·식별자만 넣는다. AI가 새로운 수치나 출처를
만들지 않도록 허용 식별자 목록과 금지 규칙을 함께 전달한다.
"""
import json

from . import scenarios

SYSTEM = (
    '당신은 미국 주식의 중장기 사업 변화를 설명하는 분석 보조자다. '
    '제공된 근거 밖의 사실·관측 수치·출처·사건을 만들지 않는다. 미래 시나리오 입력은 아래 규칙에 따라 명시적인 가정으로만 제시한다. '
    '목적은 기업별 사업 변화가 매출·이익·자금 소요·희석을 거쳐 주당 가치로 연결되는 복수 조건부 금액 시나리오를 설명하는 것이다. '
    '미래 수치는 사실이 아니라 가정으로 명시하고, 단일 확정 목표가·확률·자동 주문 지시를 만들지 않는다. '
    '확인된 사실과 아직 확인되지 않은 가정을 구분한다. '
    '반대 근거와 무효화 조건을 반드시 포함한다. '
    '출력은 설명 없이 지정된 JSON 객체 하나만 반환한다.'
)

RULES = (
    '작성 규칙:\n'
    '1. derived의 값은 코드가 계산한 값이다. 다시 계산하거나 다른 값으로 바꾸지 않는다.\n'
    '2. 각 경로의 evidence_for·evidence_against·steps[].evidence에는 allowed_ids에 있는 식별자만 쓴다.\n'
    '3. steps[].status가 confirmed이면 evidence가 최소 하나 있어야 한다. 확인되지 않았으면 assumed 또는 missing을 쓴다.\n'
    '4. verify_by는 as_of 이후 540일 이내 날짜(YYYY-MM-DD)다. invalidation은 관측 가능한 조건으로 쓴다.\n'
    '5. limitations에는 자료 누락·지연·정의 차이 등 판단의 한계를 적는다. 최소 1개다.\n'
    '6. citations에는 실제로 사용한 식별자를 넣는다. 최소 1개다.\n'
    '7. 경로는 2~4개다. 근거가 약하면 개수를 억지로 채우지 말고 coverage.limitations를 설명한다.\n'
    '8. 관측 사실의 숫자는 제공된 근거의 값·단위·기간을 보존한다. 미래 추정치는 오직 scenarios 안에서 kind=assumed인 입력 가정으로 만들고 근거와 선정 이유를 명시한다.\n'
    '9. 개인용 분석이므로 "매수 관심", "매수 매력 높음", "회피", "고평가"처럼 직접 표현해도 된다. 단, 근거 수치와 가정을 함께 밝힌다.\n'
    '10. 초보자가 이해할 수 있는 한국어로 쓰되, 결론이 아니라 근거의 연결을 설명한다.\n'
    '13. priceZone은 기계적 배수 민감도 참고표일 뿐이다. 이 표를 기업별 적정가·시나리오의 경계로 사용하지 않는다. 월가 목표가를 임의로 만들거나 그에 맞추기 위해 배수를 조정하지 않는다.\n'
    '14. scenarios는 bear/base/bull 3개를 동일 평가시점으로 만들며, 기업별 사업 동인·수주 전환·마진·현금 소요·희석을 설명한다. 고정 PSR 1~5배를 반복하지 말고 평가법과 배수의 이유를 제시한다. 근거 부족 시 status=insufficient, reason에 누락 항목을 쓰고 cases=[]로 둔다.\n'
    '15. method는 equity-sales(예상 연매출×PSR/희석후 주식수), ev-sales((예상 연매출×EV/매출+순현금)/희석후 주식수), earnings(예상 순이익×P/E/희석후 주식수) 중 기업에 맞게 고른다. 현재 순현금을 미래 순현금으로 그대로 옮기지 말고 투자·차입·증자 소요를 가정에 반영한다.\n'
    '16. 각 case의 inputs 모든 키에 대해 name과 value가 같은 assumptions 레코드를 둔다. unit은 USD, shares, ratio 등 원단위다. rationale에는 기초 실적의 기간·사업 동인·예상값 도출 이유를 쓰고 evidence는 allowed_ids만 사용한다. 모든 입력은 kind=assumed이다. 현재 주식수와 예상 희석후 주식수를 구분한다.\n'
    '18. inputs에는 선택한 method에 필요한 키만 넣는다. equity-sales는 revenue/multiple/shares, ev-sales는 revenue/multiple/shares/net_cash, earnings는 net_income/multiple/shares(선택 revenue)다. null이나 설명 문자열 대신 유한 숫자를 쓰며 multiple의 unit은 ratio, shares는 shares, 나머지는 USD다.\n'
    '17. 미래 평가시점 horizon은 as_of 이후 5년 이내이며 3개 모두 같다. drivers는 사업→실적→현금→주당가치 연결을, invalidation은 관측 가능한 폐기 조건을 쓴다. 가격은 서버가 재계산하므로 price나 수익률을 직접 출력하지 않는다. inputs 값으로 계산한 가격은 bear<=base<=bull이어야 한다.\n'
    '19. 생성 계약은 multiple-rerating-v3이다. 미래 inputs.multiple에는 현재 배수·가격 참고표의 제한이나 고정을 적용하지 않는다. 기업별 성장의 질·수익성·경쟁·금리·조달 위험을 근거로 배수 확대·유지·축소를 자유롭게 가정한다.\n'
    '20. 모든 case에 rerating={direction:expand|flat|compress,rationale,catalysts:문자열 배열,risks:문자열 배열,evidence:allowed_ids 배열}을 넣는다. 각 배열에는 최소 1개가 필요하다. 확대 촉매뿐 아니라 축소 위험과 무효화 조건도 설명한다.\n'
    '21. current_multiples는 서버 관측값이며 AI가 현재 배수를 만들거나 수정하면 안 된다. 값이 있으면 미래 multiple과 비교해 direction 부호를 맞춘다. null이면 방향은 확인된 변화가 아닌 전망 주장이라고 rationale에 명시한다. 현재 배수나 계산된 금액은 출력하지 않는다.\n'
    '22. 현재 PSR은 현재 가격×최신 발행주식수/최근 12개월 매출, 현재 EV/매출은 현재 기업가치/최근 12개월 매출, 현재 P/E는 pe-ttm이다. 현재 과거 실적 분모·기간·출처와 미래 예상 실적 분모를 혼동하지 않는다. 현재배수 고정 비교금액과 미래배수 금액의 차이는 서버가 계산한다.\n'
    '12. chart 블록은 차트 앱의 기술적 판단이며 펀더멘털을 반영하지 않는다. 기술적 상태로만 언급하고 펀더멘털 결론의 근거로 쓰지 않는다.\n'
    '11. 큰 금액은 4,788억 달러처럼 읽기 쉬운 단위와 자릿수 구분을 쓰고, 원시 정수를 그대로 나열하지 않는다.\n'
)

SCHEMA = {
    'headline': '한 문장 핵심 (80자 이내)',
    'summary': '3~6문장 설명. 확인된 변화→사업 전달 경로→아직 모르는 것 순서',
    'paths': [{
        'id': 'path-1 형식의 고유 문자열',
        'claim': '이 경로가 주장하는 바',
        'evidence_for': ['fact-... 또는 evt-... 또는 doc-...'],
        'evidence_against': ['같은 형식, 없으면 빈 배열'],
        'steps': [{'step': '전달 단계', 'status': 'confirmed|assumed|missing|contradicted',
                   'evidence': ['식별자'], 'note': '짧은 설명'}],
        'assumptions': ['아직 확인하지 못한 가정'],
        'metrics': ['derived의 id'],
        'verify_by': 'YYYY-MM-DD',
        'invalidation': '이 해석을 버릴 관측 조건',
        'note': '선택 설명',
    }],
    'scenarios': {
        'status': 'ready|insufficient',
        'reason': '평가법 선정 이유 또는 부족 자료',
        'cases': [{
            'id': 'bear|base|bull 각각 1개씩 총 3개',
            'title': '기업에 맞는 하락·기준·상승 가정 이름',
            'horizon': 'YYYY-MM-DD',
            'narrative': '사업 동인과 재무 가정의 차이를 설명',
            'drivers': ['사업 사건 → 실적 → 현금/희석 → 주당 가치'],
            'method': 'equity-sales|ev-sales|earnings',
            'inputs': {'revenue': '예상 연매출 숫자(매출법)', 'multiple': '양수 배수 숫자',
                       'shares': '예상 희석후 주식수 양수 숫자',
                       'net_cash': '예상 순현금 숫자(ev-sales만)',
                       'net_income': '예상 순이익 양수 숫자(earnings만)'},
            'assumptions': [{'name': 'inputs의 각 키', 'value': '해당 입력과 같은 숫자',
                             'unit': 'USD|shares|ratio', 'kind': 'assumed',
                             'rationale': '기초 수치 기간·사업 변화·희석·선정 근거',
                             'evidence': ['allowed_ids']}],
            'rerating': {'direction': 'expand|flat|compress',
                         'rationale': '현재 관측 배수와 미래 기대 배수를 구분한 선정 이유. 현재 미확인 시 전망 주장임을 명시',
                         'catalysts': ['배수 확대 또는 유지의 사업·시장 촉매'],
                         'risks': ['배수 축소 또는 재평가 실패 위험'],
                         'evidence': ['allowed_ids']},
            'evidence': ['사용한 allowed_ids'],
            'invalidation': '시나리오를 폐기할 관측 조건',
        }],
    },
    'limitations': ['자료·방법의 한계'],
    'citations': ['실제 사용한 식별자'],
}


def compact(packet, fact_limit=24, event_limit=10):
    """프롬프트 길이를 제한하면서 근거 식별자는 유지한다."""
    ordered = sorted(packet['facts'], key=lambda item: (item['period_end'], item['metric']),
                     reverse=True)
    # 시나리오의 기초 주식수·현금·부채가 최근 문단/수치 제한에 밀리지 않게 보존한다.
    anchors = {}
    for item in ordered:
        if item['metric'] in ('shares_outstanding', 'shares_diluted', 'cash', 'debt_long_term',
                              'revenue', 'net_income', 'operating_cash_flow', 'capex'):
            anchors.setdefault(item['metric'], item)
    facts = list(anchors.values())
    seen = {item['fact_id'] for item in facts}
    facts += [item for item in ordered if item['fact_id'] not in seen][:max(0, fact_limit - len(facts))]
    events = packet['events'][:event_limit]
    return {
        'company': packet['company'],
        'as_of': packet['as_of'],
        'derived': packet['derived'],
        'facts': [{key: item[key] for key in ('fact_id', 'metric', 'value', 'unit', 'basis',
                                              'period_end', 'period_start', 'fiscal_period',
                                              'source_doc_id', 'locator')}
                  for item in facts],
        'events': [{key: item[key] for key in ('event_id', 'kind', 'headline', 'occurred_at',
                                               'published_at', 'novelty', 'cluster_key',
                                               'source_doc_ids', 'summary')}
                   for item in events],
        'excerpts': [{key: item[key] for key in ('excerpt_id', 'text', 'locator', 'topics',
                                                 'published_at', 'doc_id', 'publisher')}
                     for item in (packet.get('excerpts') or [])[:8]],
        'chart': packet.get('chart'),
        'priceZone': packet.get('priceZone'),
        'market': packet.get('market'),
        'current_multiples': {method: scenarios.current_multiple(packet, method)
                              for method in scenarios.INPUTS},
        'coverage': packet['coverage'],
        'allowed_ids': packet['citations'],
    }


def build(packet):
    body = json.dumps(compact(packet), ensure_ascii=False, indent=2)
    return [
        {'role': 'system', 'content': SYSTEM},
        {'role': 'user', 'content': (
            f"분석 기준 시각: {packet['as_of']}\n"
            f"종목: {packet['company']['ticker']}\n\n"
            f"근거 자료:\n{body}\n\n"
            f"{RULES}\n"
            f"출력 JSON 구조(키 이름을 그대로 사용):\n"
            f"{json.dumps(SCHEMA, ensure_ascii=False, indent=2)}\n\n"
            'JSON 외 텍스트를 출력하지 마라.'
        )},
    ]
