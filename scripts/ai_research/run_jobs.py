"""화면에서 실행하는 분석 작업.

공시·재무·시장·상대 성과·발표 자료를 모은 뒤 AI 분석을 실행한다.
한 번에 한 작업만 허용하며, 단계별 상태를 화면에 알려 준다.
"""
from datetime import datetime, timezone
from pathlib import Path
from threading import RLock, Thread
from uuid import uuid4

STEPS = (
    ('filings', '공시·재무 수집'),
    ('market', '시장·변동성·공매도'),
    ('relative', '시장·업종 상대 성과'),
    ('exhibits', '발표 자료 문단'),
    ('analysis', 'AI 분석·검증'),
)


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


class Busy(RuntimeError):
    """이미 실행 중인 작업이 있다."""


class Runner:
    def __init__(self, work, steps=STEPS):
        self.work = work
        self.steps = steps
        self.lock = RLock()
        self.jobs = {}
        self.active = None

    def start(self, ticker, force=False):
        ticker = str(ticker).upper()
        with self.lock:
            if self.active:
                raise Busy('analysis-already-running')
            job = {
                'id': 'job-' + uuid4().hex[:12],
                'ticker': ticker,
                'status': 'running',
                'step': self.steps[0][0],
                'steps': [{'id': key, 'label': label, 'status': 'pending'}
                          for key, label in self.steps],
                'startedAt': _now(),
                'finishedAt': None,
                'error': None,
                'runId': None,
            }
            self.jobs[job['id']] = job
            self.active = job['id']
        job['force'] = bool(force)
        Thread(target=self._run, args=(job,), daemon=True,
               name='research-analysis-job').start()
        return dict(job)

    def _advance(self, job, key, status='running'):
        with self.lock:
            job['step'] = key
            reached = False
            for step in job['steps']:
                if step['id'] == key:
                    step['status'] = status
                    reached = True
                    break
                if not reached and step['status'] == 'running':
                    step['status'] = 'done'

    def _finish(self, job, status, error=None, run_id=None):
        with self.lock:
            job['status'] = status
            job['finishedAt'] = _now()
            job['error'] = error
            job['runId'] = run_id
            if self.active == job['id']:
                self.active = None
            if status == 'done':
                for step in job['steps']:
                    if step['status'] != 'failed':
                        step['status'] = 'done'

    def _run(self, job):
        def progress(key):
            self._advance(job, key)
        try:
            result = self.work(job['ticker'], progress, bool(job.get('force')))
            run_id = (result or {}).get('run_id') if isinstance(result, dict) else None
            self._finish(job, 'done', run_id=run_id)
        except Exception as exc:
            with self.lock:
                for step in job['steps']:
                    if step['id'] == job.get('step') and step['status'] == 'running':
                        step['status'] = 'failed'
            self._finish(job, 'failed', error=f'{type(exc).__name__}: {str(exc)[:300]}')

    def status(self, job_id):
        with self.lock:
            job = self.jobs.get(job_id)
            return dict(job) if job else None

    def latest(self, ticker):
        ticker = str(ticker).upper()
        with self.lock:
            matching = [job for job in self.jobs.values() if job['ticker'] == ticker]
            if not matching:
                return None
            return dict(max(matching, key=lambda item: item['startedAt']))


def default_work(store_path, cache_dir, as_of=None, provider_factory=None):
    """실제 수집·AI 실행. 테스트에서는 다른 work를 주입한다."""
    from . import analysis, edgar, exhibits, ingest, market, providers, relative, store

    def work(ticker, progress, force=False):
        from datetime import datetime, timezone
        from datetime import timedelta
        when = as_of or datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')
        db = store.ResearchStore(Path(store_path))
        try:
            stamp = db.get_meta(f'collect:{ticker}')
            fresh = False
            if stamp and not force:
                try:
                    collected = datetime.strptime(stamp, '%Y-%m-%dT%H:%M:%SZ').replace(tzinfo=timezone.utc)
                    fresh = datetime.now(timezone.utc) - collected < timedelta(hours=6)
                except ValueError:
                    fresh = False
            if fresh:
                for key in ('filings', 'market', 'relative', 'exhibits'):
                    progress(key)
            else:
                progress('filings')
                ingest.collect(db, edgar.EdgarClient(Path(cache_dir)), ticker,
                               limit=26, as_of=when, download=False)
                progress('market')
                market.collect(db, market.Client(Path(cache_dir)), ticker, as_of=when)
                progress('relative')
                relative.ingest(db, relative.YahooClient(), ticker, as_of=when)
                progress('exhibits')
                exhibits.collect(db, edgar.EdgarClient(Path(cache_dir)), ticker,
                                 limit=3, as_of=when)
                db.set_meta(f'collect:{ticker}', when)
            progress('analysis')
            provider = (provider_factory or providers.for_scope)('codex')
            report = analysis.analyze(db, ticker, provider, as_of=when,
                                      model_external=getattr(provider, 'name', 'codex-cli'))
            return report
        finally:
            db.close()

    return work
