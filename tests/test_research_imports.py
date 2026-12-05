"""개인 자료 폴더 가져오기 검사. 실제 파일 시스템·네트워크는 쓰지 않는다."""
from pathlib import Path
import json
import sys
import threading
from http.client import HTTPConnection

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C  # noqa: E402
from ai_research import evidence, imports, research_api  # noqa: E402
from ai_research import store as S  # noqa: E402
import research_service  # noqa: E402

NOTE = """# 개인 분석 노트

2026년 3분기 실적 발표 후 서비스 매출 비중이 25%를 넘었다. 경영진은 다음 분기 가이던스에서
두 자릿수 성장을 언급했지만, 환율 영향은 별도로 확인해야 한다.

## 확인할 것
- 다음 분기 서비스 매출 성장률
- 자사주 매입 실제 집행 규모
"""


def db(tmp_path):
    return S.ResearchStore(tmp_path / 'e.sqlite')


def file_entry(name='note.md', path='내자료/note.md', text=NOTE, modified=1760000000000):
    return {'name': name, 'path': path, 'text': text, 'modified': modified}


def test_import_registers_document_and_excerpts(tmp_path):
    with db(tmp_path) as store:
        report = imports.import_files(store, 'AAPL', [file_entry()])
        assert report['documents'] == 1 and report['excerpts'] >= 1
        rows = store.excerpts('AAPL')
        assert rows and all(item['publisher'] == '사용자 자료' for item in rows)
        document = store.document(report['document_ids'][0])
        assert document['kind'] == 'user-document'
        assert document['url'].startswith('local://user/')
        assert document['published_at'].endswith('Z')
        assert 'note.md' in document['title']


def test_import_skips_unsupported_and_binary(tmp_path):
    with db(tmp_path) as store:
        report = imports.import_files(store, 'AAPL', [
            file_entry(name='photo.png', path='p/photo.png'),
            file_entry(name='bad.txt', text='abc\x00def'),
            file_entry(name='empty.txt', text='   '),
        ])
        assert report['documents'] == 0
        assert any(item.startswith('unsupported-type') for item in report['skipped'])
        assert any(item.startswith('binary') for item in report['skipped'])
        assert any(item.startswith('empty') for item in report['skipped'])


def test_import_limits(tmp_path):
    with db(tmp_path) as store:
        with pytest.raises(imports.ImportError_, match='files-required'):
            imports.import_files(store, 'AAPL', [])
        with pytest.raises(imports.ImportError_, match='too-many-files'):
            imports.import_files(store, 'AAPL', [file_entry()] * 101)
        big = 'x' * (imports.MAX_FILE_BYTES + 10)
        with pytest.raises(imports.ImportError_, match='too-large'):
            imports.import_files(store, 'AAPL', [file_entry(text=big)])


def test_import_is_idempotent(tmp_path):
    with db(tmp_path) as store:
        first = imports.import_files(store, 'AAPL', [file_entry()])
        second = imports.import_files(store, 'AAPL', [file_entry()])
        assert first['documents'] == second['documents'] == 1
        assert store.stats()['documents'] == 1


def test_packet_marks_user_material(tmp_path):
    with db(tmp_path) as store:
        store.add_document(C.SourceDocument(
            doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
            title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
            content_hash='a' * 64))
        store.add_fact(C.Fact(company='AAPL', metric='revenue', value=100, unit='USD',
                              basis='reported', source_doc_id='sec-a', locator='x',
                              period_end='2025-12-31', period_start='2025-10-01'))
        imports.import_files(store, 'AAPL', [file_entry()])
        packet = evidence.packet(store, 'AAPL', '2026-11-15T00:00:00Z')
        assert any(item.get('publisher') == '사용자 자료' for item in packet['excerpts'])
        assert any('사용자 제공 자료' in text for text in packet['coverage']['limitations'])
        summary = research_api.summary(store, 'AAPL', '2026-11-15T00:00:00Z')
        assert summary['coverage']['userExcerpts'] >= 1


def call(port, method, path, body=None):
    conn = HTTPConnection('127.0.0.1', port, timeout=5)
    headers = {'Content-Type': 'application/json'} if body else {}
    conn.request(method, path, json.dumps(body).encode() if body else None, headers=headers)
    response = conn.getresponse()
    payload = response.read()
    conn.close()
    return response.status, json.loads(payload)


def test_service_import_endpoint(tmp_path):
    path = tmp_path / 'e.sqlite'
    store = S.ResearchStore(path)
    store.add_document(C.SourceDocument(
        doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
        title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
        content_hash='a' * 64))
    store.close()
    httpd = research_service.make_server(0, path, runner=None)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        status, data = call(httpd.server_address[1], 'POST', '/import',
                            {'code': 'AAPL', 'files': [file_entry()]})
        assert status == 200 and data['imported']['documents'] == 1
        status, data = call(httpd.server_address[1], 'POST', '/import', {'code': 'AAPL'})
        assert status == 400
        status, data = call(httpd.server_address[1], 'POST', '/import', {'code': 'BAD CODE', 'files': []})
        assert status == 400
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)
