"""분석 근거 저장소. 덮어쓰지 않고 버전·시각으로 재현한다.

기본 위치는 저장소에 커밋되지 않는 work/ai-research/evidence.sqlite 이다.
동결 시세·기존 캐시와 분리된 별도 파일만 사용한다.
"""
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import sqlite3
from threading import RLock

from . import contracts as C

SCHEMA_VERSION = 1
DEFAULT_RELATIVE = Path('work') / 'ai-research' / 'evidence.sqlite'


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


class StoreError(RuntimeError):
    """저장소 사용 오류."""


class ResearchStore:
    def __init__(self, path):
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.lock = RLock()
        self.db = sqlite3.connect(self.path, check_same_thread=False, timeout=5)
        version = self.db.execute('PRAGMA user_version').fetchone()[0]
        if version not in (0, SCHEMA_VERSION):
            self.db.close()
            raise StoreError('research-store-schema-unsupported; backup required')
        self.db.execute('PRAGMA journal_mode=WAL')
        self.db.execute('PRAGMA foreign_keys=ON')
        with self.db:
            self.db.executescript('''
                CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS documents (doc_id TEXT PRIMARY KEY, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS facts (fact_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS events (event_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS excerpts (excerpt_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS evidence (
                    id TEXT PRIMARY KEY, kind TEXT NOT NULL, ticker TEXT, published_at TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS hypotheses (
                    ticker TEXT NOT NULL, hypothesis_id TEXT NOT NULL, version INTEGER NOT NULL,
                    status TEXT NOT NULL, created_at TEXT NOT NULL, payload TEXT NOT NULL,
                    PRIMARY KEY (ticker, hypothesis_id, version));
                CREATE TABLE IF NOT EXISTS runs (
                    run_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, as_of TEXT NOT NULL,
                    status TEXT NOT NULL, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS results (run_id TEXT PRIMARY KEY, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS source_checks (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT, source_id TEXT NOT NULL,
                    checked_at TEXT NOT NULL, status TEXT NOT NULL, detail TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS audit (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL,
                    action TEXT NOT NULL, detail TEXT NOT NULL);
            ''')
            self.db.execute(f'PRAGMA user_version={SCHEMA_VERSION}')

    # -- 내부 도우미 -----------------------------------------------------
    def close(self):
        with self.lock:
            self.db.close()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def _audit(self, action, detail):
        self.db.execute('INSERT INTO audit (at,action,detail) VALUES (?,?,?)',
                        (_now(), action, json.dumps(detail, ensure_ascii=False, sort_keys=True)))

    @staticmethod
    def _dump(value):
        return json.dumps(value, ensure_ascii=False, sort_keys=True, allow_nan=False)

    def _same(self, stored_json, payload):
        return json.loads(stored_json) == json.loads(self._dump(payload))

    def _payload(self, query, *params):
        with self.lock:
            row = self.db.execute(query, params).fetchone()
        return json.loads(row[0]) if row else None

    def _put_evidence(self, item_id, kind, ticker, published_at):
        row = self.db.execute('SELECT kind, ticker, published_at FROM evidence WHERE id=?', (item_id,)).fetchone()
        if row:
            if tuple(row) != (kind, ticker, published_at):
                raise StoreError(f'evidence-id-conflict:{item_id}')
            return
        self.db.execute('INSERT INTO evidence (id,kind,ticker,published_at) VALUES (?,?,?,?)',
                        (item_id, kind, ticker, published_at))

    def get_meta(self, key):
        with self.lock:
            row = self.db.execute('SELECT value FROM meta WHERE key=?', (key,)).fetchone()
        return row[0] if row else None

    def set_meta(self, key, value):
        C.text(key, 'meta_key', 200)
        with self.lock, self.db:
            self.db.execute('INSERT OR REPLACE INTO meta VALUES (?,?)', (key, value))
            self._audit('meta.set', {'key': key})
        return value

    # -- 문서 -----------------------------------------------------------
    def add_document(self, document):
        doc = document if isinstance(document, C.SourceDocument) else C.SourceDocument(**document)
        with self.lock, self.db:
            row = self.db.execute('SELECT payload FROM documents WHERE doc_id=?', (doc.doc_id,)).fetchone()
            if row:
                stored = json.loads(row[0])
                if stored['content_hash'] != doc.content_hash:
                    raise StoreError('document-hash-conflict; revise with a new doc_id')
                return 'unchanged'
            self.db.execute('INSERT INTO documents VALUES (?,?)', (doc.doc_id, self._dump(doc.to_dict())))
            self._put_evidence(doc.doc_id, 'document', None, doc.published_at)
            self._audit('document.add', {'doc_id': doc.doc_id, 'kind': doc.kind})
            return 'added'

    def document(self, doc_id):
        return self._payload('SELECT payload FROM documents WHERE doc_id=?', doc_id)

    # -- 수치 사실 -------------------------------------------------------
    def add_fact(self, fact):
        item = fact if isinstance(fact, C.Fact) else C.Fact(**fact)
        with self.lock, self.db:
            row = self.db.execute('SELECT payload FROM facts WHERE fact_id=?', (item.fact_id,)).fetchone()
            if row:
                if not self._same(row[0], item.to_dict()):
                    raise StoreError(f'fact-id-conflict:{item.fact_id}')
                return 'unchanged'
            source = self.document(item.source_doc_id)
            if not source:
                raise StoreError(f'fact-source-missing:{item.source_doc_id}')
            self.db.execute('INSERT INTO facts VALUES (?,?,?)',
                            (item.fact_id, item.company, self._dump(item.to_dict())))
            self._put_evidence(item.fact_id, 'fact', item.company, source['published_at'])
            self._audit('fact.add', {'fact_id': item.fact_id, 'metric': item.metric, 'basis': item.basis})
            return 'added'

    def fact(self, fact_id):
        return self._payload('SELECT payload FROM facts WHERE fact_id=?', fact_id)

    # -- 사건 -----------------------------------------------------------
    def add_event(self, event):
        item = event if isinstance(event, C.Event) else C.Event(**event)
        with self.lock, self.db:
            row = self.db.execute('SELECT payload FROM events WHERE event_id=?', (item.event_id,)).fetchone()
            if row:
                if not self._same(row[0], item.to_dict()):
                    raise StoreError(f'event-id-conflict:{item.event_id}')
                return 'unchanged'
            for doc_id in item.source_doc_ids:
                source = self.document(doc_id)
                if not source:
                    raise StoreError(f'event-source-missing:{doc_id}')
                if source['published_at'] > item.published_at:
                    raise StoreError(f'event-source-after-publication:{doc_id}')
            self.db.execute('INSERT INTO events VALUES (?,?,?)',
                            (item.event_id, item.company, self._dump(item.to_dict())))
            self._put_evidence(item.event_id, 'event', item.company, item.published_at)
            self._audit('event.add', {'event_id': item.event_id, 'novelty': item.novelty})
            return 'added'

    def add_excerpt(self, excerpt):
        item = excerpt if isinstance(excerpt, C.Excerpt) else C.Excerpt(**excerpt)
        with self.lock, self.db:
            row = self.db.execute('SELECT payload FROM excerpts WHERE excerpt_id=?',
                                  (item.excerpt_id,)).fetchone()
            if row:
                if not self._same(row[0], item.to_dict()):
                    raise StoreError(f'excerpt-id-conflict:{item.excerpt_id}')
                return 'unchanged'
            if not self.document(item.doc_id):
                raise StoreError(f'excerpt-doc-missing:{item.doc_id}')
            self.db.execute('INSERT INTO excerpts VALUES (?,?,?)',
                            (item.excerpt_id, item.company, self._dump(item.to_dict())))
            self._put_evidence(item.excerpt_id, 'excerpt', item.company, item.published_at)
            self._audit('excerpt.add', {'excerpt_id': item.excerpt_id, 'topics': list(item.topics)})
            return 'added'

    def excerpts(self, company):
        with self.lock:
            rows = self.db.execute('SELECT payload FROM excerpts WHERE ticker=? ORDER BY rowid',
                                   (company,)).fetchall()
        return [json.loads(row[0]) for row in rows]

    def event(self, event_id):
        return self._payload('SELECT payload FROM events WHERE event_id=?', event_id)

    # -- 가설 -----------------------------------------------------------
    def add_hypothesis(self, hypothesis):
        item = hypothesis if isinstance(hypothesis, C.Hypothesis) else C.Hypothesis(**hypothesis)
        payload = item.to_dict()
        with self.lock, self.db:
            if item.version == 1:
                exists = self.db.execute(
                    'SELECT 1 FROM hypotheses WHERE ticker=? AND hypothesis_id=?',
                    (item.company, item.hypothesis_id)).fetchone()
                if exists:
                    raise StoreError('hypothesis-first-version-exists')
            else:
                previous = self.db.execute(
                    'SELECT status, created_at FROM hypotheses WHERE ticker=? AND hypothesis_id=? AND version=?',
                    (item.company, item.hypothesis_id, item.version - 1)).fetchone()
                if not previous:
                    raise StoreError('hypothesis-previous-version-missing')
                C.transition(previous[0], item.status)
                if item.created_at <= previous[1]:
                    raise StoreError('hypothesis-created-at-not-increasing')
            missing = self._missing(item.evidence_for + item.evidence_against)
            for step in item.path:
                missing += self._missing(tuple(step['evidence']))
            if missing:
                raise StoreError('hypothesis-evidence-missing:' + ','.join(missing))
            self.db.execute('INSERT INTO hypotheses VALUES (?,?,?,?,?,?)',
                            (item.company, item.hypothesis_id, item.version, item.status,
                             item.created_at, self._dump(payload)))
            self._audit('hypothesis.add', {'hypothesis_id': item.hypothesis_id, 'version': item.version,
                                           'status': item.status})
            return 'added'

    def hypotheses(self, company):
        with self.lock:
            rows = self.db.execute(
                'SELECT payload FROM hypotheses WHERE ticker=? ORDER BY hypothesis_id, version',
                (company,)).fetchall()
        return [json.loads(row[0]) for row in rows]

    def latest_hypotheses(self, company):
        latest = {}
        for item in self.hypotheses(company):
            latest[item['hypothesis_id']] = item
        return sorted(latest.values(), key=lambda x: x['hypothesis_id'])

    # -- 실행과 결과 -----------------------------------------------------
    def save_run(self, run):
        item = run if isinstance(run, C.Run) else C.Run(**run)
        payload = item.to_dict()
        with self.lock, self.db:
            row = self.db.execute('SELECT ticker, as_of, payload FROM runs WHERE run_id=?', (item.run_id,)).fetchone()
            if row:
                stored = json.loads(row[2])
                for key in ('company', 'as_of', 'prompt_version', 'started_at'):
                    if stored[key] != payload[key]:
                        raise StoreError(f'run-identity-change-forbidden:{key}')
                self.db.execute('UPDATE runs SET status=?, payload=? WHERE run_id=?',
                                (item.status, self._dump(payload), item.run_id))
                self._audit('run.update', {'run_id': item.run_id, 'status': item.status})
                return 'updated'
            self.db.execute('INSERT INTO runs VALUES (?,?,?,?,?)',
                            (item.run_id, item.company, item.as_of, item.status, self._dump(payload)))
            self._audit('run.add', {'run_id': item.run_id, 'company': item.company, 'as_of': item.as_of})
            return 'added'

    def run(self, run_id):
        return self._payload('SELECT payload FROM runs WHERE run_id=?', run_id)

    def list_runs(self, company, status='complete', limit=10):
        with self.lock:
            rows = self.db.execute(
                'SELECT payload FROM runs WHERE ticker=? AND status=? '
                'ORDER BY as_of DESC, rowid DESC LIMIT ?', (company, status, limit)).fetchall()
        return [json.loads(row[0]) for row in rows]

    def latest_run(self, company, status='complete'):
        return self._payload(
            'SELECT payload FROM runs WHERE ticker=? AND status=? ORDER BY as_of DESC, rowid DESC LIMIT 1',
            company, status)

    def save_result(self, result):
        item = result if isinstance(result, C.Result) else C.Result(**result)
        with self.lock, self.db:
            run = self.run(item.run_id)
            if not run:
                raise StoreError(f'result-run-missing:{item.run_id}')
            row = self.db.execute('SELECT payload FROM results WHERE run_id=?', (item.run_id,)).fetchone()
            if row:
                if not self._same(row[0], item.to_dict()):
                    raise StoreError('result-immutable; create a new run')
                return 'unchanged'
            missing = self._missing(item.citations)
            missing += self._missing_hypotheses(run['company'], item.paths)
            if missing:
                raise StoreError('result-reference-missing:' + ','.join(missing))
            self.db.execute('INSERT INTO results VALUES (?,?)', (item.run_id, self._dump(item.to_dict())))
            self._audit('result.add', {'run_id': item.run_id})
            return 'added'

    def result(self, run_id):
        return self._payload('SELECT payload FROM results WHERE run_id=?', run_id)

    # -- 근거 조회 -------------------------------------------------------
    def _missing(self, ids):
        missing = []
        for item_id in ids:
            row = self.db.execute('SELECT 1 FROM evidence WHERE id=?', (item_id,)).fetchone()
            if not row:
                missing.append(item_id)
        return missing

    def _missing_hypotheses(self, company, ids):
        missing = []
        for item_id in ids:
            row = self.db.execute('SELECT 1 FROM hypotheses WHERE ticker=? AND hypothesis_id=?',
                                  (company, item_id)).fetchone()
            if not row:
                missing.append(item_id)
        return missing

    def resolve(self, ids):
        found, missing = {}, []
        with self.lock:
            for item_id in ids:
                row = self.db.execute('SELECT kind, published_at FROM evidence WHERE id=?', (item_id,)).fetchone()
                if row:
                    found[item_id] = {'kind': row[0], 'published_at': row[1]}
                else:
                    missing.append(item_id)
        return {'found': found, 'missing': missing}

    def snapshot(self, company, as_of):
        """기준 시각에 공개돼 있던 자료만 반환한다. 미래 자료는 포함하지 않는다."""
        as_of = C.utc(as_of, 'as_of')
        with self.lock:
            excerpts = [json.loads(r[0]) for r in self.db.execute(
                'SELECT x.payload FROM excerpts x JOIN evidence e ON e.id=x.excerpt_id '
                'WHERE x.ticker=? AND e.published_at<=? ORDER BY e.published_at',
                (company, as_of))]
            facts = [json.loads(r[0]) for r in self.db.execute(
                'SELECT f.payload FROM facts f JOIN evidence e ON e.id=f.fact_id '
                'WHERE f.ticker=? AND e.published_at<=? ORDER BY e.published_at',
                (company, as_of))]
            events = [json.loads(r[0]) for r in self.db.execute(
                'SELECT e.payload FROM events e JOIN evidence v ON v.id=e.event_id '
                'WHERE e.ticker=? AND v.published_at<=? ORDER BY v.published_at',
                (company, as_of))]
            hypotheses = [json.loads(r[0]) for r in self.db.execute(
                'SELECT payload FROM hypotheses WHERE ticker=? AND created_at<=? '
                'ORDER BY hypothesis_id, version', (company, as_of))]
        latest = {}
        for item in hypotheses:
            latest[item['hypothesis_id']] = item
        return {'as_of': as_of, 'facts': facts, 'events': events, 'excerpts': excerpts,
                'hypotheses': [latest[k] for k in sorted(latest)]}

    # -- 공급처 점검 -----------------------------------------------------
    def record_source_check(self, source_id, status, detail, checked_at=None):
        C.identifier(source_id, 'source_id')
        C.text(status, 'status', 40)
        C.text(detail, 'detail', 1000)
        checked_at = C.utc(checked_at or _now(), 'checked_at')
        with self.lock, self.db:
            self.db.execute('INSERT INTO source_checks (source_id,checked_at,status,detail) VALUES (?,?,?,?)',
                            (source_id, checked_at, status, detail))
            self._audit('source.check', {'source_id': source_id, 'status': status})
        return checked_at

    def latest_checks(self):
        with self.lock:
            rows = self.db.execute(
                'SELECT c.source_id, c.checked_at, c.status, c.detail FROM source_checks c '
                'JOIN (SELECT source_id, MAX(seq) AS seq FROM source_checks GROUP BY source_id) x '
                'ON x.seq=c.seq ORDER BY c.source_id').fetchall()
        return [{'source_id': r[0], 'checked_at': r[1], 'status': r[2], 'detail': r[3]} for r in rows]

    # -- 무결성 ---------------------------------------------------------
    def verify_run(self, run_id):
        """완료 결과의 인용·시점·가설 소속을 검사한다. 음성 완전성을 보증하지 않는다."""
        run = self.run(run_id)
        problems = []
        if not run:
            return {'ok': False, 'problems': ['run-missing']}
        result = self.result(run_id)
        if not result:
            problems.append('result-missing')
        if run['status'] != 'complete':
            problems.append(f'run-not-complete:{run["status"]}')
        if result:
            resolved = self.resolve(result['citations'])
            problems += [f'citation-missing:{x}' for x in resolved['missing']]
            for item_id, info in resolved['found'].items():
                if info['published_at'] > run['as_of']:
                    problems.append(f'citation-after-as-of:{item_id}')
            known = {h['hypothesis_id'] for h in self.hypotheses(run['company'])}
            problems += [f'path-missing:{x}' for x in result['paths'] if x not in known]
            latest = {h['hypothesis_id']: h for h in self.latest_hypotheses(run['company'])}
            for path in result['paths']:
                hypothesis = latest.get(path)
                if not hypothesis:
                    continue
                # 생성 시각이 아니라 근거의 공개 시각을 기준 시각과 비교한다.
                used = list(hypothesis['evidence_for']) + list(hypothesis['evidence_against'])
                for step in hypothesis['path']:
                    used += list(step['evidence'])
                resolved_used = self.resolve(used)
                problems += [f'path-evidence-missing:{path}:{x}' for x in resolved_used['missing']]
                for item_id, info in resolved_used['found'].items():
                    if info['published_at'] > run['as_of']:
                        problems.append(f'path-evidence-after-as-of:{path}:{item_id}')
        return {'ok': not problems, 'problems': problems}

    def stats(self):
        with self.lock:
            counts = {name: self.db.execute(f'SELECT COUNT(*) FROM {name}').fetchone()[0]
                      for name in ('documents', 'facts', 'events', 'excerpts',
                                   'hypotheses', 'runs', 'results')}
        return counts


def default_path(root=None):
    override = os.environ.get('CHART_RESEARCH_STORE')
    if override:
        return Path(override).expanduser()
    root = Path(root) if root else Path(__file__).resolve().parents[2]
    return root / DEFAULT_RELATIVE


def open_default(root=None, *, path=None):
    return ResearchStore(Path(path).expanduser() if path else default_path(root))
