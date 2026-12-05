"""8-K 발표 자료(EX-99.1)에서 사업·가이던스 관련 문단을 근거로 추출한다.

원문 문단을 그대로 보존하고 요약·해석은 하지 않는다. 숫자를 새로 만들지 않으며
어떤 문단이 선택됐는지 위치를 남긴다.
"""
from datetime import datetime, timezone
from hashlib import sha256
from html.parser import HTMLParser
import re

from . import contracts as C
from . import edgar

BLOCK_TAGS = {'p', 'div', 'br', 'li', 'tr', 'h1', 'h2', 'h3', 'h4', 'table', 'section'}
TOPICS = {
    'outlook': ('outlook', 'guidance', 'forecast', 'expect', 'anticipate', 'project'),
    'demand': ('demand', 'customer', 'order', 'backlog', 'pipeline', 'bookings'),
    'margin': ('margin', 'pricing', 'cost', 'efficiency', 'expense'),
    'capital': ('repurchase', 'dividend', 'debt', 'liquidity', 'cash flow', 'capital'),
    'risk': ('risk', 'uncertain', 'litigation', 'impairment', 'headwind', 'tariff'),
}
EXHIBIT_PATTERN = re.compile(r'ex[-_]?99|exhibit.?99|ex991|99-1', re.I)


class _Text(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts, self.skip = [], 0

    def handle_starttag(self, tag, attrs):
        if tag in ('script', 'style'):
            self.skip += 1
        elif tag in BLOCK_TAGS:
            self.parts.append('\n')

    def handle_endtag(self, tag):
        if tag in ('script', 'style') and self.skip:
            self.skip -= 1
        elif tag in BLOCK_TAGS:
            self.parts.append('\n')

    def handle_data(self, data):
        if not self.skip:
            self.parts.append(data)


def text_from_html(raw):
    if isinstance(raw, str):
        raw = raw.encode('utf-8', 'replace')
    parser = _Text()
    parser.feed(raw.decode('utf-8', 'replace'))
    text = ''.join(parser.parts).replace('\xa0', ' ')
    return '\n'.join(re.sub(r'[ \t]+', ' ', line).strip() for line in text.split('\n'))


def topics_for(paragraph):
    lowered = paragraph.lower()
    return [name for name, terms in TOPICS.items() if any(term in lowered for term in terms)]


def select_paragraphs(text, limit=12, minimum=80):
    """주제어나 수치가 있는 문단만 고른다. 원문 순서를 유지한다."""
    seen, chosen = set(), []
    for index, raw in enumerate(text.split('\n')):
        paragraph = raw.strip()
        # 마크다운 링크 목록은 근거로 쓰기 전에 링크 주소를 걷어낸다.
        paragraph = re.sub(r'\[([^\]]{1,160})\]\([^)]+\)', r'\1', paragraph).strip()
        if paragraph.count('](') >= 2:
            continue
        if len(paragraph) < minimum:
            continue
        topics = topics_for(paragraph)
        numbers = len(re.findall(r'\d', paragraph))
        if not topics and numbers < 8:
            continue
        digest = sha256(paragraph.encode()).hexdigest()
        if digest in seen:
            continue
        seen.add(digest)
        chosen.append({'text': paragraph[:1500], 'locator': f'para:{index}',
                       'topics': topics})
        if len(chosen) >= limit:
            break
    return chosen


def _cik_from_document(document):
    match = re.search(r'/data/(\d+)/', document.get('url') or '')
    return match.group(1) if match else None


def _exhibit_item(index, form):
    items = (index or {}).get('directory', {}).get('item', [])
    candidates = [item for item in items if item.get('name')]
    for item in candidates:
        label = f"{item.get('type') or ''} {item.get('name') or ''}"
        if EXHIBIT_PATTERN.search(label):
            return item
    return None


def collect(store, client, ticker, limit=3, as_of=None, now=None, max_paragraphs=12):
    """최근 8-K의 발표 자료를 등록하고 문단 근거를 저장한다."""
    ticker = C.ticker(ticker.upper())
    now = C.utc(now or datetime.now(timezone.utc), 'now')
    as_of = C.utc(as_of or now, 'as_of')
    snap = store.snapshot(ticker, as_of)
    events = [item for item in snap['events']
              if item.get('source_doc_ids') and item['kind'] in
              ('financial-check', 'cumulative-signal', 'capital-structure')]
    report = {'ticker': ticker, 'documents': 0, 'excerpts': 0, 'skipped': []}
    used = set()
    for event in sorted(events, key=lambda item: item['published_at'], reverse=True):
        if report['documents'] >= limit:
            break
        for doc_id in event['source_doc_ids']:
            document = store.document(doc_id)
            if not document or not (document.get('form') or '').startswith('8-K'):
                continue
            if doc_id in used:
                continue
            cik = _cik_from_document(document)
            accession = document.get('accession')
            if not cik or not accession:
                report['skipped'].append('cik-or-accession-missing')
                continue
            used.add(doc_id)
            try:
                index = client.filing_index(cik, accession)
            except edgar.EdgarError as exc:
                report['skipped'].append(str(exc))
                continue
            item = _exhibit_item(index, document.get('form'))
            if not item:
                report['skipped'].append(f"no-exhibit:{accession}")
                continue
            try:
                raw = client.document(cik, accession, item['name'])
            except edgar.EdgarError as exc:
                report['skipped'].append(str(exc))
                continue
            paragraphs = select_paragraphs(text_from_html(raw), limit=max_paragraphs)
            if not paragraphs:
                report['skipped'].append(f'no-paragraphs:{accession}')
                continue
            release = C.SourceDocument(
                doc_id=f'ex99-{accession}', publisher='SEC EDGAR', kind='company-release',
                url=edgar.filing_url(cik, accession, item['name']),
                title=f"8-K 발표 자료 · {item['name']}",
                published_at=document['published_at'], fetched_at=now,
                content_hash=sha256(raw).hexdigest(), license='SEC 공개 자료',
                accession=accession, form=document.get('form'))
            store.add_document(release)
            report['documents'] += 1
            for paragraph in paragraphs:
                store.add_excerpt(C.Excerpt(
                    company=ticker, doc_id=release.doc_id, published_at=release.published_at,
                    text=paragraph['text'], locator=paragraph['locator'],
                    topics=tuple(paragraph['topics'])))
                report['excerpts'] += 1
            break
    return report
