"""AI 연결부. 로컬·외부 OpenAI 호환 서버를 같은 계약으로 다룬다.

키는 환경변수 이름만 설정 파일에 적는다. 설정 파일에 키 값을 저장하지 않는다.
"""
from pathlib import Path
import glob
import json
import os
import shutil
import subprocess
import tempfile
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

DEFAULT_LOCAL = {'base_url': 'http://127.0.0.1:11434/v1', 'model': 'qwen2.5:7b',
                 'json_mode': True, 'timeout': 300}
DEFAULT_EXTERNAL = {'base_url': 'https://api.openai.com/v1', 'model': 'gpt-4o-mini',
                    'api_key_env': 'OPENAI_API_KEY', 'json_mode': True, 'timeout': 180}


def find_codex(command='codex'):
    """GUI 실행처럼 PATH가 좁아도 Codex 실행 파일을 찾는다."""
    override = os.environ.get('CHART_CODEX_COMMAND', '').strip()
    if override:
        path = Path(override).expanduser()
        return str(path) if path.is_file() and os.access(path, os.X_OK) else None
    found = shutil.which(command)
    if found:
        return found
    home = Path.home()
    candidates = [home / '.local' / 'bin' / command,
                  home / 'bin' / command,
                  Path('/usr/local/bin') / command,
                  Path('/usr/bin') / command]
    for pattern in (f'{home}/.local/share/pi-node/*/bin/{command}',
                    f'{home}/.nvm/versions/node/*/bin/{command}',
                    f'{home}/.volta/bin/{command}'):
        candidates += [Path(item) for item in sorted(glob.glob(pattern), reverse=True)]
    for path in candidates:
        if path.is_file() and os.access(path, os.X_OK):
            return str(path)
    return None


class CodexCli:
    """이미 로그인된 Codex CLI를 읽기 전용으로 호출한다.

    에이전트 실행이므로 저장소를 읽을 수 없도록 빈 임시 폴더와 read-only 샌드박스를
    사용하고, 결과는 마지막 메시지 파일로만 받는다.
    """

    name = 'codex-cli'

    def __init__(self, command='codex', model=None, timeout=900, runner=subprocess.run):
        self.requested, self.model, self.timeout, self.runner = command, model, timeout, runner
        self.command = find_codex(command)

    def complete(self, messages):
        if not self.command:
            raise ProviderError('codex-not-installed')
        prompt = '\n\n'.join(f"[{item['role']}]\n{item['content']}" for item in messages)
        with tempfile.TemporaryDirectory(prefix='research-codex-') as folder:
            output = Path(folder) / 'answer.json'
            argv = [self.command, 'exec', '--sandbox', 'read-only', '--ephemeral',
                    '--skip-git-repo-check', '-C', folder, '-o', str(output), '-']
            if self.model:
                argv += ['-m', self.model]
            try:
                result = self.runner(argv, input=prompt, text=True, capture_output=True,
                                     timeout=self.timeout)
            except FileNotFoundError as exc:
                raise ProviderError('codex-command-missing') from exc
            except subprocess.TimeoutExpired as exc:
                raise ProviderError('codex-timeout') from exc
            if getattr(result, 'returncode', 1) != 0:
                detail = (getattr(result, 'stderr', '') or '')[-400:]
                raise ProviderError(f'codex-failed:{detail}')
            if output.is_file():
                return output.read_text(encoding='utf-8')
            return getattr(result, 'stdout', '') or ''


class ProviderError(RuntimeError):
    """AI 호출 실패."""


def load_config(path=None):
    path = Path(path) if path else Path('work') / 'ai-research' / 'ai-config.json'
    if not path.is_file():
        return {'local': dict(DEFAULT_LOCAL), 'external': dict(DEFAULT_EXTERNAL),
                'codex': {'command': 'codex', 'model': None, 'timeout': 900},
                'configured': False}
    data = json.loads(path.read_text(encoding='utf-8'))
    for scope in ('local', 'external'):
        if 'api_key' in data.get(scope, {}):
            raise ProviderError('store-key-in-env-not-config')
    config = {'local': {**DEFAULT_LOCAL, **data.get('local', {})},
              'external': {**DEFAULT_EXTERNAL, **data.get('external', {})},
              'codex': {'command': 'codex', 'model': None, 'timeout': 900, **data.get('codex', {})},
              'configured': True}
    return config


class OpenAICompatible:
    """OpenAI /chat/completions 형식. 로컬 서버와 외부 API 모두 같은 형식이다."""

    def __init__(self, base_url, model, api_key=None, timeout=180, json_mode=True,
                 max_tokens=4000, temperature=0.2, opener=urlopen):
        self.base_url = base_url.rstrip('/')
        self.model = model
        self.api_key = api_key
        self.timeout = timeout
        self.json_mode = json_mode
        self.max_tokens = max_tokens
        self.temperature = temperature
        self.opener = opener

    @property
    def name(self):
        return self.model

    def _body(self, messages, json_mode):
        body = {'model': self.model, 'messages': messages, 'temperature': self.temperature,
                'max_tokens': self.max_tokens}
        if json_mode:
            body['response_format'] = {'type': 'json_object'}
        return json.dumps(body).encode()

    def complete(self, messages):
        for json_mode in ([True, False] if self.json_mode else [False]):
            headers = {'Content-Type': 'application/json'}
            if self.api_key:
                headers['Authorization'] = f'Bearer {self.api_key}'
            request = Request(f'{self.base_url}/chat/completions', data=self._body(messages, json_mode),
                              headers=headers, method='POST')
            try:
                with self.opener(request, timeout=self.timeout) as response:
                    payload = json.loads(response.read().decode('utf-8'))
            except HTTPError as exc:
                detail = ''
                try:
                    detail = exc.read().decode('utf-8', 'replace')[:400]
                except Exception:
                    pass
                if exc.code == 400 and json_mode and 'response_format' in detail:
                    continue
                raise ProviderError(f'http-{exc.code}:{detail}') from exc
            except (URLError, TimeoutError, OSError) as exc:
                raise ProviderError(f'connection-failed:{type(exc).__name__}') from exc
            except json.JSONDecodeError as exc:
                raise ProviderError('response-not-json') from exc
            try:
                return payload['choices'][0]['message']['content']
            except (KeyError, IndexError, TypeError) as exc:
                raise ProviderError('response-shape-invalid') from exc
        raise ProviderError('json-mode-rejected')


def for_scope(scope, config=None, opener=urlopen):
    config = config or load_config()
    if scope == 'codex':
        settings = config.get('codex') or {}
        return CodexCli(command=settings.get('command', 'codex'),
                        model=settings.get('model') or None,
                        timeout=settings.get('timeout', 900))
    settings = config[scope]
    key = None
    if scope == 'external':
        key_name = settings.get('api_key_env') or 'OPENAI_API_KEY'
        key = os.environ.get(key_name)
        if not key:
            raise ProviderError(f'api-key-env-missing:{key_name}')
    return OpenAICompatible(settings['base_url'], settings['model'], api_key=key,
                            timeout=settings.get('timeout', 180),
                            json_mode=settings.get('json_mode', True), opener=opener)
