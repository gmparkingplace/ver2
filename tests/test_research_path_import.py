"""기업 폴더 경로 가져오기: 선택 규칙·제외·경계·서비스 엔드포인트."""
from pathlib import Path
import json
import sys
import threading
from http.client import HTTPConnection

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from ai_research import contracts as C, path_import  # noqa: E402
from ai_research import store as S  # noqa: E402
import research_service  # noqa: E402

DOC = ('# 분석\n\n2026년 매출은 12% 증가했고 수주 잔고는 3분기 연속 늘었다. '
       '다음 분기 확인이 필요하며, 영업현금흐름과 설비투자 계획도 함께 대조해야 한다.\n')


def make_tree(tmp_path):
    root = tmp_path / 'Companies'
    company = root / 'Acme-ACME'
    (company / 'distilled').mkdir(parents=True)
    (company / 'analysis').mkdir()
    (company / 'sources').mkdir()
    (company / 'scripts').mkdir()
    (company / '.git').mkdir()
    (company / 'distilled' / '2026-11-01_note.md').write_text(DOC, encoding='utf-8')
    (company / 'analysis' / 'README.md').write_text(DOC, encoding='utf-8')
    (company / 'sources' / 'raw.html').write_text('<html>' + 'x' * 200 + '</html>', encoding='utf-8')
    (company / 'scripts' / 'run.js').write_text('console.log(1)', encoding='utf-8')
    (company / 'README.md').write_text(DOC, encoding='utf-8')
    (company / 'HANDOFF.md').write_text(DOC, encoding='utf-8')
    (company / 'random.md').write_text(DOC, encoding='utf-8')
    return root, company


def test_match_and_collect_only_curated(tmp_path):
    root, company = make_tree(tmp_path)
    assert path_import.match_company('ACME', [root]) == [company]
    files, skipped = path_import.collect_files(company)
    names = {item['path'] for item in files}
    assert 'distilled/2026-11-01_note.md' in names
    assert 'analysis/README.md' in names
    assert 'README.md' in names and 'HANDOFF.md' in names
    assert 'random.md' not in names
    assert not any(name.startswith('sources') or name.startswith('scripts') for name in names)
    assert skipped['excluded'] >= 1


def test_scan_reports_counts(tmp_path):
    root, _ = make_tree(tmp_path)
    report = path_import.scan('ACME', [root])
    assert report['matches'][0]['files'] == 4
    assert report['matches'][0]['bytes'] > 0
    assert path_import.scan('NONE', [root])['matches'] == []


def test_import_company_registers_user_documents(tmp_path, monkeypatch):
    monkeypatch.setattr(path_import, 'ROOTS_CONFIG', tmp_path / 'missing.json')
    root, company = make_tree(tmp_path)
    db = S.ResearchStore(tmp_path / 'e.sqlite')
    try:
        report = path_import.import_company(db, 'ACME', roots=[root], now='2026-11-15T00:00:00Z')
        assert report['folder'] == str(company)
        assert report['documents'] == 4
        assert report['excerpts'] >= 4
        assert db.stats()['documents'] == 4
        assert {item['publisher'] for item in db.excerpts('ACME')} == {'사용자 자료(기업 폴더)'}
        document = db.document(report['document_ids'][0])
        assert document['url'].startswith('local://user/Acme-ACME/')
    finally:
        db.close()


def test_import_rejects_outside_root(tmp_path):
    root, company = make_tree(tmp_path)
    outside = tmp_path / 'other'
    outside.mkdir()
    with pytest.raises(path_import.PathImportError, match='path-outside-roots'):
        path_import._within(outside, [root])


def test_import_multiple_matches(tmp_path):
    root, _ = make_tree(tmp_path)
    second = root / 'Second-ACME'
    (second / 'distilled').mkdir(parents=True)
    (second / 'distilled' / 'x.md').write_text(DOC, encoding='utf-8')
    with pytest.raises(path_import.PathImportError, match='multiple-folder-matches'):
        path_import.import_company(S.ResearchStore(tmp_path / 'e.sqlite'), 'ACME', roots=[root])


def test_import_missing_folder(tmp_path):
    root, _ = make_tree(tmp_path)
    with pytest.raises(path_import.PathImportError, match='company-folder-not-found'):
        path_import.import_company(S.ResearchStore(tmp_path / 'e.sqlite'), 'ZZZZ', roots=[root])


def test_roots_from_env(tmp_path, monkeypatch):
    root, _ = make_tree(tmp_path)
    monkeypatch.setattr(path_import, 'ROOTS_CONFIG', tmp_path / 'missing.json')
    monkeypatch.setenv('CHART_COMPANIES_ROOT', str(root))
    assert path_import.load_roots() == [root]


def call(port, method, path, body=None):
    conn = HTTPConnection('127.0.0.1', port, timeout=10)
    headers = {'Content-Type': 'application/json'} if body else {}
    conn.request(method, path, json.dumps(body).encode() if body else None, headers=headers)
    response = conn.getresponse()
    payload = response.read()
    conn.close()
    return response.status, json.loads(payload)


def test_service_path_endpoints(tmp_path, monkeypatch):
    root, company = make_tree(tmp_path)
    monkeypatch.setattr(path_import, 'ROOTS_CONFIG', tmp_path / 'missing.json')
    monkeypatch.setenv('CHART_COMPANIES_ROOT', str(root))
    db_path = tmp_path / 'e.sqlite'
    db = S.ResearchStore(db_path)
    db.add_document(C.SourceDocument(
        doc_id='sec-a', publisher='SEC', kind='filing', url='https://www.sec.gov/a',
        title='10-Q', published_at='2026-02-01T00:00:00Z', fetched_at='2026-02-02T00:00:00Z',
        content_hash='a' * 64))
    db.close()
    httpd = research_service.make_server(0, db_path, runner=None)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    port = httpd.server_address[1]
    try:
        status, data = call(port, 'GET', '/import-roots')
        assert status == 200 and data['configured'] is True and data['roots'] == [str(root)]
        status, data = call(port, 'GET', '/import-scan?code=ACME')
        assert status == 200 and data['matches'][0]['files'] == 4
        status, data = call(port, 'POST', '/import-path', {'code': 'ACME', 'root': str(root)})
        assert status == 200 and data['imported']['documents'] == 4
        status, data = call(port, 'POST', '/import-path', {'code': 'ACME', 'root': '/etc'})
        assert status == 400
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)
