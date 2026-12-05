"""한 미국 기업의 공시·수치·사건을 근거 저장소에 채운다.

원칙: 공시 원문을 우선하고, 등록되지 않은 공시의 수치는 저장하지 않는다.
사건은 접수번호 단위로 만들며, 정정 공시는 별도 사건으로 표시한다.
"""
from datetime import datetime, timezone
from hashlib import sha256
import json

from . import contracts as C
from . import edgar
from . import facts as F

ITEM_KINDS = {
    '2.02': 'financial-check',    # 실적·재무 상태
    '2.03': 'capital-structure',  # 신규 직접 재무 의무
    '1.01': 'cumulative-signal',  # 중요 계약
    '3.03': 'capital-structure',  # 주주 권리 변경
    '5.02': 'one-off',            # 경영진 변경
    '7.01': 'one-off',            # 규제 공시
    '8.01': 'one-off',            # 기타 사건
}


def _reported_at(filing):
    if filing.get('accepted_at'):
        try:
            return C.utc(filing['accepted_at'], 'published_at')
        except C.ContractError:
            pass
    # 접수 시각이 없으면 공시일 하루가 끝난 뒤로 보수적으로 둔다.
    return C.utc(f"{filing['filing_date']}T23:59:59Z", 'published_at')


def doc_id(accession):
    return 'sec-' + accession


def classify(filing):
    if filing['form'].startswith(('10-K', '10-Q')):
        return 'financial-check'
    for item in filing.get('items') or []:
        if item in ITEM_KINDS:
            return ITEM_KINDS[item]
    return 'one-off'


def headline(filing):
    parts = [f"{filing['form']} 공시"]
    items = ','.join(filing.get('items') or [])
    if items:
        parts.append(f'항목 {items}')
    if filing.get('description'):
        parts.append(filing['description'])
    return ' · '.join(parts)


def _index_digest(meta):
    return sha256(json.dumps(meta, ensure_ascii=False, sort_keys=True).encode()).hexdigest()


def collect(store, client, ticker, limit=12, forms=edgar.DOCUMENT_FORMS, as_of=None,
            now=None, download=True):
    """공시 문서·수치·사건을 저장한다. 반환값은 건수와 누락 사유다."""
    ticker = C.ticker(ticker.upper())
    now = C.utc(now or datetime.now(timezone.utc), 'now')
    directory = client.tickers()
    entry = directory.get(ticker)
    if not entry:
        raise edgar.EdgarError(f'ticker-not-found:{ticker}')
    cik = entry['cik']
    submissions = client.submissions(cik)
    filings = edgar.parse_filings(submissions, forms=forms, limit=limit)

    report = {'ticker': ticker, 'cik': cik, 'name': entry['title'],
              'documents': 0, 'facts': 0, 'events': 0, 'skipped': {}, 'filings': []}
    doc_by_accession = {}
    for filing in filings:
        if not filing['filing_date']:
            continue
        accession = filing['accession']
        if as_of and filing['filing_date'] > as_of[:10]:
            report['skipped']['after-as-of'] = report['skipped'].get('after-as-of', 0) + 1
            continue
        if download and filing['primary_document']:
            body = client.document(cik, accession, filing['primary_document'])
            digest, url = sha256(body).hexdigest(), edgar.filing_url(
                cik, accession, filing['primary_document'])
        else:
            meta = client.filing_index(cik, accession)
            digest, url = _index_digest(meta), edgar.filing_json_url(cik, accession)
        document = C.SourceDocument(
            doc_id=doc_id(accession), publisher='SEC EDGAR', kind='filing', url=url,
            title=f"{filing['form']} · {filing['report_date'] or filing['filing_date']}"
                  + ('' if download and filing['primary_document'] else ' · 색인'),
            published_at=_reported_at(filing), fetched_at=now, content_hash=digest,
            license='SEC 공개 자료', accession=accession, form=filing['form'])
        store.add_document(document)
        doc_by_accession[accession] = document.doc_id
        report['documents'] += 1
        report['filings'].append({'accession': accession, 'form': filing['form'],
                                  'filing_date': filing['filing_date'],
                                  'report_date': filing['report_date'],
                                  'published_at': document.published_at})
        event = C.Event(
            company=ticker, kind=classify(filing), headline=headline(filing),
            occurred_at=filing['filing_date'], published_at=document.published_at,
            novelty='correction' if filing['form'].endswith('/A') else 'new',
            cluster_key='filing-' + accession, source_doc_ids=(document.doc_id,),
            summary=f"SEC EDGAR 접수번호 {accession} · 기준일 {filing['report_date'] or '-'}")
        store.add_event(event)
        report['events'] += 1

    candidates, skipped = F.extract(client.companyfacts(cik), doc_by_accession,
                                     as_of=as_of[:10] if as_of else None)
    for row in candidates:
        row['company'] = ticker
        store.add_fact(C.Fact(**row))
        report['facts'] += 1
    for reason, count in skipped.items():
        if count:
            report['skipped'][reason] = report['skipped'].get(reason, 0) + count
    report['coverage'] = F.describe_coverage(candidates)
    return report
