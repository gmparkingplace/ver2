"""로컬 전용 분석 서비스.

차트 앱과 분리된 프로세스로 실행한다. 127.0.0.1에만 바인딩하고 읽기 전용
엔드포인트(/health, /summary, /packet)만 제공한다. 인증·분석 실행은 후속 범위다.

실행:
  python3 scripts/research_service.py --port 8765
"""
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit
import argparse
import json
import os
import shutil
import sys
import threading

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))

from ai_research import chart_bridge, contracts, evidence, imports, path_import, providers, research_api, run_jobs, service_contract, store  # noqa: E402

LOOPBACK = {'127.0.0.1', 'localhost', '::1'}
MAX_CODE = 12


def _now():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def _loopback(host_header):
    if not host_header:
        return False
    try:
        host = urlsplit('//' + host_header).hostname
    except ValueError:
        return False
    return host in LOOPBACK


def _origin(value):
    if not value:
        return None
    try:
        parts = urlsplit(value)
    except ValueError:
        return None
    return value if parts.hostname in LOOPBACK else None


def health(store_path):
    counts = {name: 0 for name in ('documents', 'facts', 'events', 'excerpts',
                                   'hypotheses', 'runs', 'results')}
    present = Path(store_path).is_file()
    status = 'ok'
    if present:
        db = store.ResearchStore(store_path)
        try:
            counts = db.stats()
        finally:
            db.close()
    return service_contract.envelope({
        'status': status,
        'store': counts,
        'storePresent': present,
        'ai': {'localConfigured': bool(os.environ.get('CHART_LOCAL_MODEL')),
               'externalConfigured': bool(os.environ.get('OPENAI_API_KEY')),
               'codexAvailable': bool(providers.find_codex())},
    })


def _json_body(handler, limit=4096):  # noqa: D401
    try:
        length = int(handler.headers.get('Content-Length') or 0)
    except ValueError:
        length = 0
    if length <= 0 or length > limit:
        raise ValueError('body-size')
    return __import__('json').loads(handler.rfile.read(length).decode('utf-8'))


def make_handler(store_path, runner=None):
    class Handler(BaseHTTPRequestHandler):
        server_version = 'ResearchService/1'

        def log_message(self, fmt, *args):  # 개인 경로를 남기지 않는다.
            sys.stderr.write('%s - %s\n' % (self.address_string(), fmt % args))

        def _cors(self):
            origin = _origin(self.headers.get('Origin'))
            if origin:
                self.send_header('Access-Control-Allow-Origin', origin)
                self.send_header('Vary', 'Origin')
            return origin

        def _send(self, status, payload):
            body = json.dumps(payload, ensure_ascii=False).encode('utf-8')
            self.send_response(status)
            self.send_header('Content-Type', 'application/json; charset=utf-8')
            self.send_header('Cache-Control', 'no-store')
            self.send_header('Content-Length', str(len(body)))
            self._cors()
            self.end_headers()
            self.wfile.write(body)

        def do_OPTIONS(self):
            if not _loopback(self.headers.get('Host')):
                return self._send(403, service_contract.error('bad-request', 'loopback only'))
            self.send_response(204)
            self._cors()
            self.send_header('Access-Control-Allow-Methods', 'GET, OPTIONS')
            self.send_header('Access-Control-Allow-Headers', 'Content-Type')
            self.send_header('Content-Length', '0')
            self.end_headers()

        def do_POST(self):
            if not _loopback(self.headers.get('Host')):
                return self._send(403, service_contract.error('bad-request', 'loopback only'))
            parsed = urlsplit(self.path)
            if parsed.path == '/import':
                return self._import_files()
            if parsed.path == '/import-path':
                return self._import_path()
            if parsed.path != '/analyze':
                return self._send(404, service_contract.error('bad-request', 'unknown path'))
            if runner is None:
                return self._send(503, service_contract.error('internal', '분석 실행이 비활성화되어 있습니다.'))
            try:
                payload = _json_body(self)
                ticker = contracts.ticker(str(payload.get('code') or '').strip().upper()[:12])
                force = bool(payload.get('force'))
            except (ValueError, UnicodeDecodeError, contracts.ContractError):
                return self._send(400, service_contract.error('bad-request', 'code required'))
            try:
                job = runner.start(ticker, force=force)
            except run_jobs.Busy:
                current = runner.latest(ticker) or {}
                return self._send(409, service_contract.envelope(
                    {'error': 'busy', 'message': '이미 분석이 실행 중입니다.',
                     'ticker': ticker, 'jobId': current.get('id')}, ticker))
            except Exception as exc:
                sys.stderr.write(f'analysis start error: {type(exc).__name__}\n')
                return self._send(500, service_contract.error('internal', '분석을 시작하지 못했습니다.', ticker))
            return self._send(202, service_contract.envelope(
                {'jobId': job['id'], 'job': job}, ticker))

        def _import_roots(self):
            roots = path_import.load_roots()
            return self._send(200, service_contract.envelope(
                {'roots': [str(item) for item in roots], 'configured': bool(roots)}))

        def _import_path(self):
            try:
                payload = _json_body(self, limit=65536)
                ticker = contracts.ticker(str(payload.get('code') or '').strip().upper()[:12])
            except (ValueError, UnicodeDecodeError, contracts.ContractError):
                return self._send(400, service_contract.error('bad-request', 'code required'))
            configured = path_import.load_roots()
            if not configured:
                return self._send(400, service_contract.error(
                    'bad-request', '기업 폴더 경로가 설정되지 않았습니다.', ticker))
            requested = str(payload.get('root') or '').strip()
            roots = configured
            if requested:
                try:
                    chosen = path_import._within(Path(requested).expanduser(), configured)
                except path_import.PathImportError:
                    return self._send(400, service_contract.error(
                        'bad-request', '허용된 경로 밖입니다.', ticker))
                roots = [chosen]
            if not Path(store_path).is_file():
                return self._send(404, service_contract.error('no-store', '분석 자료가 없습니다.', ticker))
            try:
                db = store.ResearchStore(store_path)
                try:
                    result = path_import.import_company(
                        db, ticker, roots=roots, include_raw=bool(payload.get('includeRaw')))
                finally:
                    db.close()
            except path_import.PathImportError as exc:
                return self._send(400, service_contract.error('bad-request', str(exc), ticker))
            except Exception as exc:
                sys.stderr.write(f'import-path error: {type(exc).__name__}\n')
                return self._send(500, service_contract.error('internal', '기업 폴더를 가져오지 못했습니다.', ticker))
            return self._send(200, service_contract.envelope({'imported': result}, ticker))

        def _import_files(self):
            try:
                payload = _json_body(self, limit=imports.MAX_TOTAL_BYTES + 65536)
                ticker = contracts.ticker(str(payload.get('code') or '').strip().upper()[:12])
                files = payload.get('files')
            except (ValueError, UnicodeDecodeError, contracts.ContractError):
                return self._send(400, service_contract.error('bad-request', 'code and files required'))
            if not Path(store_path).is_file():
                return self._send(404, service_contract.error('no-store', '분석 자료가 없습니다.', ticker))
            try:
                db = store.ResearchStore(store_path)
                try:
                    result = imports.import_files(db, ticker, files)
                finally:
                    db.close()
            except imports.ImportError_ as exc:
                return self._send(400, service_contract.error('bad-request', str(exc), ticker))
            except Exception as exc:
                sys.stderr.write(f'import error: {type(exc).__name__}\n')
                return self._send(500, service_contract.error('internal', '자료를 가져오지 못했습니다.', ticker))
            return self._send(200, service_contract.envelope({'imported': result}, ticker))

        def do_GET(self):
            if not _loopback(self.headers.get('Host')):
                return self._send(403, service_contract.error('bad-request', 'loopback only'))
            parsed = urlsplit(self.path)
            query = parse_qs(parsed.query)
            if parsed.path == '/health':
                body = health(store_path)
                body['analysisEnabled'] = runner is not None
                return self._send(200, body)
            if parsed.path == '/import-roots':
                return self._import_roots()
            if parsed.path == '/import-scan':
                ticker = (query.get('code', [''])[0] or '').strip().upper()[:12]
                try:
                    ticker = contracts.ticker(ticker)
                except contracts.ContractError:
                    return self._send(400, service_contract.error('bad-request', 'invalid ticker'))
                raw = (query.get('raw', [''])[0] or '') == '1'
                return self._send(200, service_contract.envelope(
                    path_import.scan(ticker, include_raw=raw), ticker))
            if parsed.path == '/analysis-job':
                job_id = (query.get('id', [''])[0] or '').strip()[:40]
                job = runner.status(job_id) if runner is not None else None
                if not job:
                    return self._send(404, service_contract.error('bad-request', 'job not found'))
                return self._send(200, service_contract.envelope(job, job['ticker']))
            if parsed.path == '/analysis-jobs':
                ticker = (query.get('code', [''])[0] or '').strip().upper()[:12]
                job = runner.latest(ticker) if runner is not None and ticker else None
                return self._send(200, service_contract.envelope({'job': job}, ticker or None))
            if parsed.path not in ('/summary', '/packet'):
                return self._send(404, service_contract.error('bad-request', 'unknown path'))
            ticker = (query.get('code', [''])[0] or '').strip().upper()[:MAX_CODE]
            if not ticker:
                return self._send(400, service_contract.error('bad-request', 'code required'))
            try:
                ticker = contracts.ticker(ticker)
            except contracts.ContractError:
                return self._send(400, service_contract.error('bad-ticker', 'invalid ticker'))
            if not Path(store_path).is_file():
                return self._send(404, service_contract.error('no-store', '분석 자료가 없습니다.', ticker))
            try:
                db = store.ResearchStore(store_path)
                try:
                    chart = chart_bridge.fetch(os.environ.get('CHART_APP_URL'), ticker)
                    if parsed.path == '/summary':
                        payload = research_api.summary(db, ticker, chart=chart)
                    else:
                        payload = evidence.packet(db, ticker, _now(), chart=chart)
                finally:
                    db.close()
            except Exception as exc:  # 내부 경로·비밀값을 노출하지 않는다.
                sys.stderr.write(f'research service error: {type(exc).__name__}\n')
                return self._send(500, service_contract.error('internal', '분석 처리에 실패했습니다.', ticker))
            if parsed.path == '/summary' and not payload.get('available'):
                return self._send(404, service_contract.envelope(
                    {'available': False, 'ticker': ticker, 'reason': payload.get('reason', 'no-evidence'),
                     'metrics': [], 'analysis': None}, ticker))
            return self._send(200, service_contract.envelope(payload, ticker))

    return Handler


_DEFAULT_RUNNER = object()


def make_server(port=8765, store_path=None, runner=_DEFAULT_RUNNER):
    path = Path(store_path) if store_path else store.default_path(ROOT)
    if runner is _DEFAULT_RUNNER:
        runner = run_jobs.Runner(run_jobs.default_work(
            path, ROOT / 'work' / 'ai-research' / 'http-cache'))
    server = ThreadingHTTPServer(('127.0.0.1', port), make_handler(path, runner))
    server.daemon_threads = True
    return server


def main(argv=None):
    parser = argparse.ArgumentParser(description='로컬 전용 중장기 분석 서비스')
    parser.add_argument('--port', type=int, default=int(os.environ.get('CHART_RESEARCH_PORT', '8765')))
    parser.add_argument('--store', help='근거 저장소 경로')
    parser.add_argument('--once', action='store_true', help='시작 후 바로 종료(검사용)')
    parser.add_argument('--no-analyze', action='store_true', help='화면 실행 분석 비활성화')
    args = parser.parse_args(argv)
    runner = None if args.no_analyze else run_jobs.Runner(run_jobs.default_work(
        Path(args.store) if args.store else store.default_path(ROOT),
        ROOT / 'work' / 'ai-research' / 'http-cache'))
    server = make_server(args.port, args.store, runner=runner)
    host, port = server.server_address[:2]
    print(f'분석 서비스 http://{host}:{port} (계약 {service_contract.CONTRACT})', flush=True)
    if args.once:
        server.server_close()
        return 0
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
