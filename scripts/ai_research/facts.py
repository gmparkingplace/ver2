"""SEC XBRL companyfacts를 수치 사실로 정규화한다.

태그 이름이 회사마다 다르고 같은 값이 여러 공시에 반복되므로, 허용한 태그만 쓰고
(공시, 기간, 값)이 같은 중복을 제거한다. 태그 부재는 0이 아니라 누락이다.
"""
from datetime import date

# 지표 이름 → 우선순위 태그. 앞의 태그가 있으면 뒤는 쓰지 않는다.
METRICS = {
    'revenue': ('RevenueFromContractWithCustomerExcludingAssessedTax', 'Revenues',
                'SalesRevenueNet', 'RevenueFromContractWithCustomerIncludingAssessedTax'),
    'gross_profit': ('GrossProfit',),
    'operating_income': ('OperatingIncomeLoss',),
    'net_income': ('NetIncomeLoss', 'ProfitLoss'),
    'eps_diluted': ('EarningsPerShareDiluted',),
    'operating_cash_flow': ('NetCashProvidedByUsedInOperatingActivities',
                            'NetCashProvidedByUsedInOperatingActivitiesContinuingOperations'),
    'capex': ('PaymentsToAcquirePropertyPlantAndEquipment',
              'PaymentsToAcquireProductiveAssets'),
    'cash': ('CashAndCashEquivalentsAtCarryingValue',
             'CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents'),
    'debt_long_term': ('LongTermDebtNoncurrent', 'LongTermDebt'),
    'equity': ('StockholdersEquity',),
    'shares_diluted': ('WeightedAverageNumberOfDilutedSharesOutstanding',),
}

DEI_TAGS = {'shares_outstanding': ('EntityCommonStockSharesOutstanding',)}

UNIT_PREFERENCE = {
    'shares_outstanding': 'shares',
    'revenue': 'USD', 'gross_profit': 'USD', 'operating_income': 'USD',
    'net_income': 'USD', 'operating_cash_flow': 'USD', 'capex': 'USD',
    'cash': 'USD', 'debt_long_term': 'USD', 'equity': 'USD',
    'eps_diluted': 'USD/shares', 'shares_diluted': 'shares',
}

DURATION_METRICS = frozenset({'revenue', 'gross_profit', 'operating_income', 'net_income',
                              'operating_cash_flow', 'capex', 'eps_diluted', 'shares_diluted'})


def _days(start, end):
    try:
        return (date.fromisoformat(end) - date.fromisoformat(start)).days
    except (TypeError, ValueError):
        return None


def _period_kind(metric, entry):
    if metric not in DURATION_METRICS:
        return 'instant'
    if not entry.get('start'):
        return None
    span = _days(entry['start'], entry['end'])
    if span is None:
        return None
    if 330 <= span <= 400:
        return 'annual'
    if 70 <= span <= 110:
        return 'quarter'
    return None


def extract(payload, doc_by_accession, as_of=None, max_periods=8, metrics=None):
    """등록된 공시에 속한 수치만 사실 후보로 만든다.

    doc_by_accession: {'0000320193-25-000079': 'sec-0000320193-25-000079'}
    반환: (facts, skipped) — skipped는 이유별 건수.
    """
    chosen = metrics or METRICS
    facts, skipped = [], {'unregistered-accession': 0, 'unknown-period': 0,
                          'unit-mismatch': 0, 'invalid-end': 0}
    payload_facts = (payload or {}).get('facts', {})
    for metric, options in {**chosen, **DEI_TAGS}.items():
        namespace = 'dei' if metric in DEI_TAGS else 'us-gaap'
        tags = payload_facts.get(namespace, {})
        tag = next((name for name in options if name in tags), None)
        if not tag:
            continue
        units = tags[tag].get('units', {})
        unit_name = UNIT_PREFERENCE.get(metric)
        entries = units.get(unit_name) if unit_name else next(iter(units.values()), [])
        if not entries:
            skipped['unit-mismatch'] += 1
            continue
        seen, taken = set(), 0
        ordered = sorted(entries, key=lambda item: (item.get('end') or '', item.get('filed') or ''),
                         reverse=True)
        for entry in ordered:
            accession = entry.get('accn')
            doc_id = doc_by_accession.get(accession)
            if not doc_id:
                skipped['unregistered-accession'] += 1
                continue
            end = entry.get('end')
            if not end:
                skipped['invalid-end'] += 1
                continue
            if as_of and entry.get('filed') and entry['filed'] > as_of:
                continue
            kind = _period_kind(metric, entry)
            if kind is None:
                skipped['unknown-period'] += 1
                continue
            key = (tag, accession, entry.get('start'), end, entry.get('val'), unit_name)
            if key in seen:
                continue
            seen.add(key)
            fiscal = entry.get('fp') or ''
            fiscal_period = f"FY{entry['fy']}{fiscal}" if entry.get('fy') and fiscal else None
            facts.append({
                'company': None,  # 호출자가 종목 코드를 채운다.
                'metric': metric,
                'value': entry['val'],
                'unit': unit_name,
                'currency': 'USD' if unit_name == 'USD' else None,
                'basis': 'reported',
                'source_doc_id': doc_id,
                'locator': f'{namespace}:{tag} · {entry.get("form") or ""} · {kind}',
                'period_end': end,
                'period_start': entry.get('start'),
                'fiscal_period': fiscal_period,
                'scope': 'consolidated',
            })
            taken += 1
            if taken >= max_periods:
                break
    return facts, skipped


def describe_coverage(facts):
    """어떤 핵심 지표가 확보됐는지 요약한다. 없는 지표를 0으로 채우지 않는다."""
    present = {item['metric'] for item in facts}
    wanted = set(METRICS) | set(DEI_TAGS)
    return {'present': sorted(present), 'missing': sorted(wanted - present)}
