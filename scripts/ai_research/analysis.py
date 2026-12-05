"""분석 실행: 근거 묶음 → AI → 검증 → 저장.

실패하거나 검증을 통과하지 못한 결과는 저장하지 않는다. 같은 실행 식별자의
재실행은 거부되며, 새 분석은 새 식별자로 남긴다.
"""
from datetime import datetime, timezone
from pathlib import Path
import json

from . import contracts as C
from . import evidence, prompts, synthesis

PROMPT_VERSION = 'multiple-rerating-v3'


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def _doc_ids(packet):
    ids = {item['source_doc_id'] for item in packet['facts'] if item.get('source_doc_id')}
    for event in packet['events']:
        ids.update(event.get('source_doc_ids') or ())
    return tuple(sorted(ids))


def prepare(store, ticker, as_of=None, chart=None):
    ticker = C.ticker(ticker.upper())
    as_of = C.utc(as_of or _now(), 'as_of')
    packet = evidence.packet(store, ticker, as_of, chart=chart)
    if not packet['facts'] and not packet['events']:
        raise synthesis.SynthesisError('no-evidence; 먼저 공시·재무를 수집하세요')
    return {'packet': packet, 'messages': prompts.build(packet), 'as_of': as_of}


def default_run_id(ticker, as_of):
    from uuid import uuid4
    stamp = as_of.replace('-', '').replace(':', '').replace('T', '-')[:15]
    return f'run-{ticker.lower()}-{stamp}-{uuid4().hex[:4]}'


def _mark_failed(store, run_id, ticker, packet, started, models, exc):
    try:
        store.save_run(C.Run(run_id=run_id, company=ticker, as_of=packet['as_of'],
                             status='failed', started_at=started, prompt_version=PROMPT_VERSION,
                             source_doc_ids=_doc_ids(packet), finished_at=max(_now(), started),
                             note=str(exc)[:400], **models))
    except Exception:
        pass


def _finish(store, run_id, ticker, packet, started, created_at, models, checked, run_id_used):
    hypotheses, result = synthesis.to_records(run_id, ticker, checked, packet, created_at)
    for hypothesis in hypotheses:
        store.add_hypothesis(hypothesis)
    store.save_result(result)
    finished = max(_now(), created_at)
    store.save_run(C.Run(run_id=run_id, company=ticker, as_of=packet['as_of'],
                         status='complete', started_at=started, prompt_version=PROMPT_VERSION,
                         source_doc_ids=_doc_ids(packet), finished_at=finished, **models))
    verification = store.verify_run(run_id)
    if not verification['ok']:
        raise synthesis.SynthesisError('verification-failed:' + ','.join(verification['problems']))
    return {'run_id': run_id, 'result': result.to_dict(),
            'paths': [item.to_dict() for item in hypotheses],
            'warnings': checked['warnings'], 'verification': verification, 'packet': packet}


def analyze(store, ticker, provider, as_of=None, run_id=None, created_at=None,
            model_local=None, model_external=None):
    ticker = C.ticker(ticker.upper())
    created_at = C.utc(created_at or _now(), 'created_at')
    prepared = prepare(store, ticker, as_of)
    packet = prepared['packet']
    run_id = run_id or default_run_id(ticker, packet['as_of'])
    models = {'model_local': model_local, 'model_external': model_external}
    store.save_run(C.Run(run_id=run_id, company=ticker, as_of=packet['as_of'],
                         status='synthesizing', started_at=created_at,
                         prompt_version=PROMPT_VERSION, source_doc_ids=_doc_ids(packet), **models))
    try:
        raw = provider.complete(prepared['messages'])
        checked = synthesis.validate(synthesis.parse_json(raw), packet, require_scenarios=True)
        return _finish(store, run_id, ticker, packet, created_at, created_at, models, checked, run_id)
    except Exception as exc:
        _mark_failed(store, run_id, ticker, packet, created_at, models, exc)
        raise


def import_payload(store, ticker, payload, as_of=None, run_id=None, created_at=None,
                   model_external=None):
    """외부에서 붙여넣은 분석 JSON을 검증해 저장한다."""
    ticker = C.ticker(ticker.upper())
    created_at = C.utc(created_at or _now(), 'created_at')
    prepared = prepare(store, ticker, as_of)
    packet = prepared['packet']
    run_id = run_id or default_run_id(ticker, packet['as_of'])
    models = {'model_local': None, 'model_external': model_external}
    store.save_run(C.Run(run_id=run_id, company=ticker, as_of=packet['as_of'],
                         status='synthesizing', started_at=created_at,
                         prompt_version=PROMPT_VERSION, source_doc_ids=_doc_ids(packet), **models))
    try:
        checked = synthesis.validate(synthesis.parse_json(payload), packet)
        return _finish(store, run_id, ticker, packet, created_at, created_at, models, checked, run_id)
    except Exception as exc:
        _mark_failed(store, run_id, ticker, packet, created_at, models, exc)
        raise


def export(store, ticker, directory, as_of=None):
    """AI에 직접 붙여넣을 근거·프롬프트를 파일로 내보낸다."""
    prepared = prepare(store, ticker, as_of)
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    safe = prepared['packet']['company']['ticker'].lower()
    packet_path = directory / f'{safe}-packet.json'
    prompt_path = directory / f'{safe}-prompt.md'
    packet_path.write_text(json.dumps(prepared['packet'], ensure_ascii=False, indent=2), encoding='utf-8')
    lines = ['# 중장기 모멘텀 분석 요청', '', f"기준 시각: {prepared['as_of']}", '']
    for message in prepared['messages']:
        lines += [f"## {message['role']}", '', message['content'], '']
    prompt_path.write_text('\n'.join(lines), encoding='utf-8')
    return {'packet': packet_path, 'prompt': prompt_path, 'as_of': prepared['as_of']}
