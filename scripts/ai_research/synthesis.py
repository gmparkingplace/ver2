"""AI 출력 검증. 허용되지 않은 식별자·시점·상태를 저장 전에 거부한다."""
from datetime import date, datetime, timedelta, timezone
import json
import re

from . import contracts as C
from . import scenarios

DERIVED = 'derived'
PATH_ID = re.compile(r'^path-[A-Za-z0-9._:-]{1,80}$')
MAX_PATHS = 4
MAX_DAYS_AHEAD = 540

NUMBER_TOKEN = re.compile(r'(\$?\d[\d,]*\.?\d*)\s*(%|퍼센트|배|x)')
CURRENCY_TOKEN = re.compile(r'\$\d[\d,]*\.?\d*')


class SynthesisError(ValueError):
    """AI 결과가 계약을 위반했다. 저장하지 않는다."""


def parse_json(raw):
    """코드 펜스나 앞뒤 설명이 있어도 첫 JSON 객체를 읽는다."""
    if isinstance(raw, (dict, list)):
        return raw
    text = (raw or '').strip()
    if not text:
        raise SynthesisError('empty-output')
    fence = re.search(r'```(?:json)?\s*(.*?)```', text, re.S)
    if fence:
        text = fence.group(1).strip()
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        start, end = text.find('{'), text.rfind('}')
        if start >= 0 and end > start:
            try:
                return json.loads(text[start:end + 1])
            except json.JSONDecodeError as exc:
                raise SynthesisError('json-invalid') from exc
        raise SynthesisError('json-invalid')


def _known_numbers(packet):
    values = set()
    for item in packet['derived']:
        if isinstance(item['value'], (int, float)):
            values.add(round(float(item['value']), 2))
    for item in packet['facts']:
        if isinstance(item['value'], (int, float)):
            values.add(round(float(item['value']), 2))
    return values


def number_warnings(text, packet):
    """근거 묶음에 없는 수치 표현을 경고로 모은다. 반올림 차이는 허용한다."""
    known = _known_numbers(packet)
    warnings = []
    for match in NUMBER_TOKEN.finditer(text):
        raw, unit = match.group(1), match.group(2)
        try:
            value = round(float(raw.replace('$', '').replace(',', '')), 2)
        except ValueError:
            continue
        if not any(abs(value - candidate) <= max(0.05, abs(candidate) * 0.02) for candidate in known):
            warnings.append(f'근거에 없는 수치 표현: {raw}{unit}')
    for match in CURRENCY_TOKEN.finditer(text):
        try:
            value = round(float(match.group(0).replace('$', '').replace(',', '')), 2)
        except ValueError:
            continue
        if not any(abs(value - candidate) <= max(0.05, abs(candidate) * 0.02) for candidate in known):
            warnings.append(f'근거에 없는 금액 표현: {match.group(0)}')
    return sorted(set(warnings))


def validate(payload, packet, require_scenarios=False):
    """AI 응답을 검사해 정규화된 dict를 돌려준다."""
    if not isinstance(payload, dict):
        raise SynthesisError('output-not-object')
    headline = C.text(payload.get('headline'), 'headline', 200)
    summary = C.text(payload.get('summary'), 'summary', 4000)
    raw_paths = payload.get('paths')
    if not isinstance(raw_paths, list) or not 1 <= len(raw_paths) <= MAX_PATHS:
        raise SynthesisError('paths-count-invalid')
    allowed = set(packet['citations'])
    derived_ids = {item['id'] for item in packet['derived']}
    as_of = date.fromisoformat(packet['as_of'][:10])
    limit = as_of + timedelta(days=MAX_DAYS_AHEAD)
    paths, seen = [], set()
    for raw in raw_paths:
        if not isinstance(raw, dict):
            raise SynthesisError('path-not-object')
        path_id = C.text(raw.get('id'), 'path_id', 90)
        if not PATH_ID.match(path_id):
            raise SynthesisError(f'path-id-invalid:{path_id}')
        if path_id in seen:
            raise SynthesisError(f'path-id-duplicate:{path_id}')
        seen.add(path_id)
        for field_name in ('evidence_for', 'evidence_against'):
            for item_id in raw.get(field_name) or []:
                if item_id not in allowed:
                    raise SynthesisError(f'path-evidence-not-allowed:{path_id}:{item_id}')
        if not (raw.get('evidence_for') or raw.get('evidence_against')):
            raise SynthesisError(f'path-evidence-required:{path_id}')
        steps = raw.get('steps')
        if not isinstance(steps, list) or not steps:
            raise SynthesisError(f'path-steps-empty:{path_id}')
        clean_steps = []
        for step in steps:
            if not isinstance(step, dict):
                raise SynthesisError(f'path-step-not-object:{path_id}')
            status = C.one_of(step.get('status'), C.PATH_STEP_STATUS, 'step_status')
            evidence = [item for item in (step.get('evidence') or [])]
            for item_id in evidence:
                if item_id not in allowed:
                    raise SynthesisError(f'path-step-evidence-not-allowed:{path_id}:{item_id}')
            if status == 'confirmed' and not evidence:
                raise SynthesisError(f'path-step-confirmed-without-evidence:{path_id}')
            clean_steps.append({'step': C.text(step.get('step'), 'step', 140),
                                'status': status, 'evidence': evidence,
                                'note': (step.get('note') or '').strip()[:500]})
        metrics = raw.get('metrics') or []
        for metric in metrics:
            if metric not in derived_ids:
                raise SynthesisError(f'path-metric-not-derived:{path_id}:{metric}')
        verify_by = C.day(raw.get('verify_by'), 'verify_by')
        if not (as_of < date.fromisoformat(verify_by) <= limit):
            raise SynthesisError(f'path-verify-by-out-of-range:{path_id}')
        status = raw.get('status') or 'candidate'
        C.one_of(status, C.HYPOTHESIS_STATUS, 'path_status')
        paths.append({
            'id': path_id,
            'claim': C.text(raw.get('claim'), 'claim', 1000),
            'status': status,
            'evidence_for': [item for item in (raw.get('evidence_for') or [])],
            'evidence_against': [item for item in (raw.get('evidence_against') or [])],
            'steps': clean_steps,
            'assumptions': [C.text(item, 'assumption', 500) for item in (raw.get('assumptions') or [])],
            'metrics': list(metrics),
            'verify_by': verify_by,
            'invalidation': C.text(raw.get('invalidation'), 'invalidation', 1000),
            'note': (raw.get('note') or '').strip()[:1000],
        })
    limitations = [C.text(item, 'limitation', 500) for item in (payload.get('limitations') or [])]
    if not limitations:
        raise SynthesisError('limitations-required')
    citations = [item for item in (payload.get('citations') or [])]
    if not citations:
        raise SynthesisError('citations-required')
    for item_id in citations:
        if item_id not in allowed:
            raise SynthesisError(f'citation-not-allowed:{item_id}')
    used = {item for path in paths for item in path['evidence_for'] + path['evidence_against']}
    used |= {item for path in paths for step in path['steps'] for item in step['evidence']}
    if used and not (used & set(citations)):
        raise SynthesisError('citations-do-not-cover-paths')
    if require_scenarios and payload.get('scenarios') is None:
        raise SynthesisError('scenarios-required; 복수 금액 시나리오 또는 자료 부족 사유가 필요합니다')
    try:
        scenario_view = scenarios.validate(payload.get('scenarios'), packet,
                                           require_rerating=require_scenarios)
    except ValueError as exc:
        raise SynthesisError(str(exc)) from exc
    warnings = number_warnings(summary + ' ' + ' '.join(p['claim'] for p in paths), packet)
    return {'headline': headline, 'summary': summary, 'paths': paths,
            'scenarios': scenario_view,
            'limitations': limitations, 'citations': citations, 'warnings': warnings}


def to_records(run_id, ticker, analysis, packet, created_at):
    """검증된 분석을 저장 가능한 가설·결과 레코드로 바꾼다."""
    hypotheses, result_paths, citations = [], [], set(analysis['citations'])
    for index, path in enumerate(analysis['paths'], start=1):
        hypothesis_id = f'hyp-{run_id}-{index}'
        hypotheses.append(C.Hypothesis(
            company=ticker, hypothesis_id=hypothesis_id, version=1, claim=path['claim'],
            status='candidate', evidence_for=tuple(path['evidence_for'] or path['evidence_against']),
            evidence_against=tuple(path['evidence_against']),
            path=tuple({'step': step['step'], 'status': step['status'],
                        'evidence': tuple(step['evidence']), 'note': step['note']}
                       for step in path['steps']),
            assumptions=tuple(path['assumptions']), verify_by=path['verify_by'],
            invalidation=path['invalidation'], created_at=created_at, note=path['note']))
        result_paths.append(hypothesis_id)
        citations.update(path['evidence_for'])
        citations.update(path['evidence_against'])
        for step in path['steps']:
            citations.update(step['evidence'])
    for case in (analysis.get('scenarios') or {}).get('cases', []):
        citations.update(case['evidence'])
        citations.update((case.get('rerating') or {}).get('evidence', []))
        citations.update(((case.get('computed') or {}).get('current_multiple_basis') or {}).get('sources', []))
        for assumption in case['assumptions']:
            citations.update(assumption['evidence'])
    for limitation in packet['coverage']['limitations']:
        if limitation not in analysis['limitations']:
            analysis['limitations'].append(limitation)
    result = C.Result(
        run_id=run_id, headline=analysis['headline'], summary=analysis['summary'],
        paths=tuple(result_paths), limitations=tuple(analysis['limitations']),
        citations=tuple(sorted(citations)), created_at=created_at,
        scenarios=analysis.get('scenarios') or {},
        verification={'checks': ['schema', 'citations', 'periods'],
                      'warnings': analysis.get('warnings', [])})
    return hypotheses, result
