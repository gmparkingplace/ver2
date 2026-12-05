"""사용자가 고른 개인 문서를 분석 근거로 가져온다.

브라우저에서 선택한 텍스트 파일만 받으며, 원본 경로 대신 상대 경로 표식을
남긴다. 개인 자료는 공식 공시와 구분해 표시하고, 내용을 요약·변형하지 않는다.
"""
from datetime import datetime, timezone
from hashlib import sha256
from urllib.parse import quote
import re

from . import contracts as C
from . import exhibits

MAX_FILES = 100
MAX_FILE_BYTES = 2 * 1024 * 1024
MAX_TOTAL_BYTES = 16 * 1024 * 1024
TEXT_SUFFIXES = ('.txt', '.md', '.markdown', '.csv', '.json', '.html', '.htm', '.log')
MAX_EXCERPTS = 8


class ImportError_(ValueError):
    """개인 자료 가져오기 실패."""


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def _safe_name(value):
    name = str(value or '').replace('\\', '/').split('/')[-1]
    name = re.sub(r'[\x00-\x1f]', '', name).strip()
    return name[:120] or 'untitled.txt'


def _relative_path(value):
    path = str(value or '').replace('\\', '/')
    parts = [part for part in path.split('/') if part not in ('', '.', '..')]
    return '/'.join(parts)[:400] or 'untitled.txt'


def _published(modified, now):
    if modified is None:
        return now
    try:
        stamp = datetime.fromtimestamp(float(modified) / 1000, tz=timezone.utc)
        return stamp.strftime('%Y-%m-%dT%H:%M:%SZ')
    except (TypeError, ValueError, OverflowError, OSError):
        return now


def import_files(store, ticker, files, now=None, publisher='사용자 자료',
                 max_files=MAX_FILES, max_total=MAX_TOTAL_BYTES):
    ticker = C.ticker(ticker.upper())
    now = C.utc(now or _now(), 'now')
    if not isinstance(files, list) or not files:
        raise ImportError_('files-required')
    if len(files) > max_files:
        raise ImportError_('too-many-files')
    total, document_ids, excerpts, skipped = 0, [], 0, []
    for item in files:
        if not isinstance(item, dict):
            skipped.append('invalid-entry')
            continue
        name = _safe_name(item.get('name') or item.get('path'))
        if not name.lower().endswith(TEXT_SUFFIXES):
            skipped.append(f'unsupported-type:{name}')
            continue
        text = item.get('text')
        if not isinstance(text, str) or not text.strip():
            skipped.append(f'empty:{name}')
            continue
        size = len(text.encode('utf-8'))
        total += size
        if size > MAX_FILE_BYTES or total > max_total:
            raise ImportError_('too-large')
        if '\x00' in text:
            skipped.append(f'binary:{name}')
            continue
        relative = _relative_path(item.get('path') or name)
        digest = sha256((relative + '\n' + text).encode()).hexdigest()
        document = C.SourceDocument(
            doc_id='user-' + digest[:20], publisher=publisher, kind='user-document',
            url='local://user/' + quote(relative, safe='/'), title=name,
            published_at=_published(item.get('modified'), now), fetched_at=now,
            content_hash=digest, license='사용자 제공')
        store.add_document(document)
        document_ids.append(document.doc_id)
        paragraphs = exhibits.select_paragraphs(text, limit=MAX_EXCERPTS, minimum=60)
        if not paragraphs and len(text.strip()) >= 60:
            paragraphs = [{'text': text.strip()[:1500], 'locator': 'para:0', 'topics': []}]
        for paragraph in paragraphs:
            store.add_excerpt(C.Excerpt(
                company=ticker, doc_id=document.doc_id, published_at=document.published_at,
                text=paragraph['text'], locator=paragraph['locator'],
                topics=tuple(paragraph['topics']), publisher=publisher))
            excerpts += 1
    return {'ticker': ticker, 'documents': len(document_ids), 'excerpts': excerpts,
            'skipped': skipped, 'document_ids': document_ids}
