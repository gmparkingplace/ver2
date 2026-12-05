"""분석 자료의 계약. 값 검증만 담당하며 저장·조회·네트워크는 하지 않는다.

모든 시각은 시간대가 있는 값만 받고 UTC로 정규화한다. 사건 발생일·자료 공개일·
수집일·분석 기준 시각을 서로 다른 필드로 유지하여 과거 분석에 미래 자료가
섞이지 않게 한다. 오류 메시지는 개발자용 코드다.
"""
from dataclasses import asdict, dataclass, field
from datetime import date, datetime, timezone
from hashlib import sha256
import math
import re
from urllib.parse import urlsplit

ID_PATTERN = re.compile(r'^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$')
TICKER_PATTERN = re.compile(r'^[A-Z][A-Z0-9.\-]{0,11}$')
UNIT_PATTERN = re.compile(r'^[A-Za-z0-9%/._$ -]{1,24}$')
CIK_PATTERN = re.compile(r'^\d{10}$')

DOCUMENT_KINDS = frozenset({
    'filing', 'earnings-release', 'earnings-presentation', 'transcript',
    'company-release', 'company-ir', 'market-price', 'macro-series',
    'short-interest', 'short-volume', 'volatility-index', 'user-document'})
FACT_BASES = frozenset({'reported', 'derived', 'guidance', 'estimate', 'assumption'})
EVENT_KINDS = frozenset({
    'one-off', 'cumulative-signal', 'financial-check', 'capital-structure',
    'external-environment', 'price-reaction'})
EVENT_NOVELTY = frozenset({'new', 'repeat', 'update', 'correction'})
HYPOTHESIS_STATUS = (
    'candidate', 'path-checking', 'business-confirmed', 'financial-confirmed',
    'durability-checking', 'weakened', 'refuted', 'insufficient')
RUN_STATUS = (
    'collecting', 'insufficient', 'extracting', 'synthesizing', 'verifying',
    'complete', 'partial', 'failed')
PATH_STEP_STATUS = frozenset({'confirmed', 'assumed', 'contradicted', 'missing'})

# 되돌릴 수 없는 반증만 종료 상태로 둔다. 약화는 새 근거로 다시 검증할 수 있다.
HYPOTHESIS_TRANSITIONS = {
    'candidate': {'candidate', 'path-checking', 'business-confirmed', 'weakened', 'refuted', 'insufficient'},
    'path-checking': {'path-checking', 'business-confirmed', 'weakened', 'refuted', 'insufficient'},
    'business-confirmed': {'business-confirmed', 'financial-confirmed', 'durability-checking', 'weakened', 'refuted'},
    'financial-confirmed': {'financial-confirmed', 'durability-checking', 'weakened', 'refuted'},
    'durability-checking': {'durability-checking', 'weakened', 'refuted'},
    'weakened': {'weakened', 'path-checking', 'business-confirmed', 'financial-confirmed', 'durability-checking', 'refuted', 'insufficient'},
    'insufficient': {'insufficient', 'candidate', 'path-checking', 'weakened', 'refuted'},
    'refuted': {'refuted'},
}


class ContractError(ValueError):
    """자료 계약 위반. 메시지는 저장을 막는 코드다."""


def text(value, field_name, limit=2000):
    if not isinstance(value, str):
        raise ContractError(f'{field_name}-not-text')
    value = value.strip()
    if not value:
        raise ContractError(f'{field_name}-empty')
    if len(value) > limit:
        raise ContractError(f'{field_name}-too-long')
    return value


def one_of(value, allowed, field_name):
    if value not in allowed:
        raise ContractError(f'{field_name}-unsupported:{value!r}')
    return value


def identifier(value, field_name):
    text(value, field_name, 128)
    if not ID_PATTERN.match(value):
        raise ContractError(f'{field_name}-invalid-id')
    return value


def ticker(value):
    text(value, 'ticker', 12)
    if not TICKER_PATTERN.match(value):
        raise ContractError('ticker-invalid')
    return value


def cik(value):
    if value in (None, ''):
        return None
    text(value, 'cik', 10)
    if not CIK_PATTERN.match(value):
        raise ContractError('cik-invalid')
    return value


def number(value, field_name='value'):
    if isinstance(value, bool) or value is None:
        raise ContractError(f'{field_name}-not-number')
    if not isinstance(value, (int, float)):
        raise ContractError(f'{field_name}-not-number')
    if not math.isfinite(value):
        raise ContractError(f'{field_name}-not-finite')
    return value


def unit(value):
    text(value, 'unit', 24)
    if not UNIT_PATTERN.match(value):
        raise ContractError('unit-invalid')
    return value


def utc(value, field_name='time'):
    """시간대가 있는 시각만 허용하고 UTC ISO8601(Z)로 정규화한다."""
    if isinstance(value, datetime):
        stamp = value
    elif isinstance(value, str):
        raw = value.strip()
        if not raw:
            raise ContractError(f'{field_name}-empty')
        try:
            stamp = datetime.fromisoformat(raw.replace('Z', '+00:00'))
        except ValueError as exc:
            raise ContractError(f'{field_name}-invalid') from exc
    else:
        raise ContractError(f'{field_name}-not-time')
    if stamp.tzinfo is None or stamp.utcoffset() is None:
        raise ContractError(f'{field_name}-timezone-required')
    return stamp.astimezone(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def day(value, field_name='date'):
    """달력 날짜. 거래일·회계기간을 시각과 섞지 않는다."""
    if isinstance(value, datetime):
        raise ContractError(f'{field_name}-expects-date')
    if isinstance(value, date):
        return value.isoformat()
    if isinstance(value, str):
        raw = value.strip()
        try:
            return date.fromisoformat(raw).isoformat()
        except ValueError as exc:
            raise ContractError(f'{field_name}-invalid') from exc
    raise ContractError(f'{field_name}-not-date')


def content_hash(data):
    if isinstance(data, str):
        data = data.encode('utf-8')
    if not isinstance(data, (bytes, bytearray)):
        raise ContractError('hash-input-invalid')
    return sha256(bytes(data)).hexdigest()


def url(value):
    text(value, 'url', 2048)
    parts = urlsplit(value)
    # local:// 은 사용자가 직접 고른 개인 문서를 가리키는 로컬 표식이다.
    if parts.scheme not in {'http', 'https', 'local'}:
        raise ContractError('url-scheme-unsupported')
    if parts.username or parts.password:
        raise ContractError('url-credentials-forbidden')
    if not parts.hostname:
        raise ContractError('url-host-required')
    return value


def _ids(values, field_name, minimum=0):
    if not isinstance(values, (list, tuple)):
        raise ContractError(f'{field_name}-not-list')
    clean = []
    for item in values:
        identifier(item, field_name)
        if item not in clean:
            clean.append(item)
    if len(clean) < minimum:
        raise ContractError(f'{field_name}-too-few')
    return clean


@dataclass(frozen=True)
class Company:
    """종목 식별. 종목 코드가 재사용될 수 있으므로 유효 기간을 함께 둔다."""
    ticker: str
    name: str
    exchange: str
    valid_from: str
    valid_to: str | None = None
    cik: str | None = None

    def __post_init__(self):
        ticker(self.ticker)
        text(self.name, 'name', 200)
        text(self.exchange, 'exchange', 40)
        object.__setattr__(self, 'valid_from', day(self.valid_from, 'valid_from'))
        if self.valid_to is not None:
            object.__setattr__(self, 'valid_to', day(self.valid_to, 'valid_to'))
            if self.valid_to < self.valid_from:
                raise ContractError('company-validity-reversed')
        if self.cik is not None:
            object.__setattr__(self, 'cik', cik(self.cik))

    def to_dict(self):
        return asdict(self)


@dataclass(frozen=True)
class SourceDocument:
    """원문 자료. 공개 시각과 수집 시각을 분리하고 내용 해시로 버전을 고정한다."""
    doc_id: str
    publisher: str
    kind: str
    url: str
    title: str
    published_at: str
    fetched_at: str
    content_hash: str
    license: str = 'unknown'
    accession: str | None = None
    form: str | None = None

    def __post_init__(self):
        identifier(self.doc_id, 'doc_id')
        text(self.publisher, 'publisher', 120)
        one_of(self.kind, DOCUMENT_KINDS, 'kind')
        url(self.url)
        text(self.title, 'title', 500)
        object.__setattr__(self, 'published_at', utc(self.published_at, 'published_at'))
        object.__setattr__(self, 'fetched_at', utc(self.fetched_at, 'fetched_at'))
        if not re.fullmatch(r'[0-9a-f]{64}', self.content_hash or ''):
            raise ContractError('content-hash-invalid')
        text(self.license, 'license', 80)
        if self.accession is not None:
            text(self.accession, 'accession', 32)
        if self.form is not None:
            text(self.form, 'form', 20)

    def to_dict(self):
        return asdict(self)


@dataclass(frozen=True)
class Fact:
    """수치 사실. 반드시 원문·위치·기준을 함께 가진다."""
    company: str
    metric: str
    value: float | int
    unit: str
    basis: str
    source_doc_id: str
    locator: str
    period_end: str
    currency: str | None = None
    period_start: str | None = None
    fiscal_period: str | None = None
    scope: str = 'consolidated'
    fact_id: str = ''

    def __post_init__(self):
        ticker(self.company)
        text(self.metric, 'metric', 80)
        number(self.value, 'value')
        unit(self.unit)
        one_of(self.basis, FACT_BASES, 'basis')
        identifier(self.source_doc_id, 'source_doc_id')
        text(self.locator, 'locator', 300)
        object.__setattr__(self, 'period_end', day(self.period_end, 'period_end'))
        if self.period_start is not None:
            object.__setattr__(self, 'period_start', day(self.period_start, 'period_start'))
            if self.period_start > self.period_end:
                raise ContractError('fact-period-reversed')
        if self.currency is not None:
            text(self.currency, 'currency', 3)
            if not re.fullmatch(r'[A-Z]{3}', self.currency):
                raise ContractError('currency-invalid')
        if self.fiscal_period is not None:
            text(self.fiscal_period, 'fiscal_period', 24)
        text(self.scope, 'scope', 80)
        if not self.fact_id:
            object.__setattr__(self, 'fact_id', self._derive_id())

    def _derive_id(self):
        parts = [self.company, self.metric, f'{self.value:g}', self.unit, self.basis,
                 self.period_end, self.scope, self.source_doc_id, self.locator]
        return 'fact-' + content_hash('|'.join(parts))[:32]

    def to_dict(self):
        return asdict(self)


@dataclass(frozen=True)
class Event:
    """사건. 같은 사건의 재인용은 cluster_key로 묶어 개별 호재로 세지 않는다."""
    company: str
    kind: str
    headline: str
    occurred_at: str
    published_at: str
    novelty: str
    cluster_key: str
    source_doc_ids: tuple = ()
    summary: str = ''
    segment: str | None = None
    event_id: str = ''

    def __post_init__(self):
        ticker(self.company)
        one_of(self.kind, EVENT_KINDS, 'kind')
        text(self.headline, 'headline', 300)
        object.__setattr__(self, 'occurred_at', day(self.occurred_at, 'occurred_at'))
        object.__setattr__(self, 'published_at', utc(self.published_at, 'published_at'))
        one_of(self.novelty, EVENT_NOVELTY, 'novelty')
        identifier(self.cluster_key, 'cluster_key')
        object.__setattr__(self, 'source_doc_ids', tuple(_ids(self.source_doc_ids, 'source_doc_ids', 1)))
        text(self.summary, 'summary', 2000) if self.summary else None
        if self.segment is not None:
            text(self.segment, 'segment', 80)
        if not self.event_id:
            parts = [self.company, self.cluster_key, self.occurred_at, self.headline]
            object.__setattr__(self, 'event_id', 'evt-' + content_hash('|'.join(parts))[:32])

    def to_dict(self):
        data = asdict(self)
        data['source_doc_ids'] = list(self.source_doc_ids)
        return data


@dataclass(frozen=True)
class Excerpt:
    """발표 자료의 문단 근거. 원문 위치와 해시를 남기고 문단 길이를 제한한다."""
    company: str
    doc_id: str
    published_at: str
    text: str
    locator: str
    topics: tuple = ()
    publisher: str = ''
    excerpt_id: str = ''

    def __post_init__(self):
        ticker(self.company)
        identifier(self.doc_id, 'doc_id')
        object.__setattr__(self, 'published_at', utc(self.published_at, 'published_at'))
        text(self.text, 'excerpt_text', 1500)
        text(self.locator, 'locator', 120)
        object.__setattr__(self, 'topics', tuple(text(item, 'topic', 40) for item in self.topics))
        if self.publisher:
            text(self.publisher, 'publisher', 80)
        if not self.excerpt_id:
            body = '|'.join([self.company, self.doc_id, self.locator, self.text])
            object.__setattr__(self, 'excerpt_id', 'exc-' + content_hash(body)[:32])

    def to_dict(self):
        data = asdict(self)
        data['topics'] = list(self.topics)
        return data


@dataclass(frozen=True)
class Hypothesis:
    """사업 전달 가설. 확인 단계·가정·무효화 조건·반대 근거를 함께 가진다."""
    company: str
    hypothesis_id: str
    version: int
    claim: str
    status: str
    evidence_for: tuple
    path: tuple
    assumptions: tuple
    verify_by: str
    invalidation: str
    created_at: str
    evidence_against: tuple = ()
    supersedes: str | None = None
    note: str = ''

    def __post_init__(self):
        ticker(self.company)
        identifier(self.hypothesis_id, 'hypothesis_id')
        if not isinstance(self.version, int) or isinstance(self.version, bool) or self.version < 1:
            raise ContractError('hypothesis-version-invalid')
        text(self.claim, 'claim', 1000)
        one_of(self.status, HYPOTHESIS_STATUS, 'status')
        object.__setattr__(self, 'evidence_for', tuple(_ids(self.evidence_for, 'evidence_for', 1)))
        object.__setattr__(self, 'evidence_against', tuple(_ids(self.evidence_against, 'evidence_against', 0)))
        object.__setattr__(self, 'path', tuple(self._step(item) for item in self.path))
        if not self.path:
            raise ContractError('hypothesis-path-empty')
        object.__setattr__(self, 'assumptions', tuple(text(item, 'assumption', 500) for item in self.assumptions))
        object.__setattr__(self, 'verify_by', day(self.verify_by, 'verify_by'))
        text(self.invalidation, 'invalidation', 1000)
        object.__setattr__(self, 'created_at', utc(self.created_at, 'created_at'))
        if self.version == 1 and self.supersedes:
            raise ContractError('hypothesis-first-version-cannot-supersede')
        if self.version > 1 and not self.supersedes:
            raise ContractError('hypothesis-supersedes-required')
        if self.supersedes is not None:
            identifier(self.supersedes, 'supersedes')
            if self.supersedes != self.hypothesis_id:
                raise ContractError('hypothesis-supersedes-mismatch')
        if self.note:
            text(self.note, 'note', 1000)

    @staticmethod
    def _step(item):
        if not isinstance(item, dict):
            raise ContractError('path-step-not-object')
        step = text(item.get('step'), 'step', 120)
        status = one_of(item.get('status'), PATH_STEP_STATUS, 'step_status')
        evidence = _ids(item.get('evidence', ()), 'step_evidence', 0)
        note = item.get('note') or ''
        if note:
            text(note, 'step_note', 500)
        if status == 'confirmed' and not evidence:
            raise ContractError('confirmed-step-requires-evidence')
        return {'step': step, 'status': status, 'evidence': evidence, 'note': note}

    def to_dict(self):
        return asdict(self)


@dataclass(frozen=True)
class Run:
    """분석 실행. 기준 시각 이후 공개 자료는 이 실행에 포함하지 않는다."""
    run_id: str
    company: str
    as_of: str
    status: str
    started_at: str
    prompt_version: str
    source_doc_ids: tuple = ()
    model_local: str | None = None
    model_external: str | None = None
    finished_at: str | None = None
    cost_usd: float = 0.0
    note: str = ''

    def __post_init__(self):
        identifier(self.run_id, 'run_id')
        ticker(self.company)
        object.__setattr__(self, 'as_of', utc(self.as_of, 'as_of'))
        one_of(self.status, RUN_STATUS, 'status')
        object.__setattr__(self, 'started_at', utc(self.started_at, 'started_at'))
        text(self.prompt_version, 'prompt_version', 80)
        object.__setattr__(self, 'source_doc_ids', tuple(_ids(self.source_doc_ids, 'source_doc_ids', 0)))
        if self.model_local is not None:
            text(self.model_local, 'model_local', 120)
        if self.model_external is not None:
            text(self.model_external, 'model_external', 120)
        if self.finished_at is not None:
            object.__setattr__(self, 'finished_at', utc(self.finished_at, 'finished_at'))
            if self.finished_at < self.started_at:
                raise ContractError('run-finished-before-start')
        number(self.cost_usd, 'cost_usd')
        if self.cost_usd < 0:
            raise ContractError('run-cost-negative')
        if self.note:
            text(self.note, 'note', 1000)

    def to_dict(self):
        data = asdict(self)
        data['source_doc_ids'] = list(self.source_doc_ids)
        return data


@dataclass(frozen=True)
class Result:
    """분석 결과. 핵심 주장마다 인용과 한계를 요구한다."""
    run_id: str
    headline: str
    summary: str
    paths: tuple
    limitations: tuple
    citations: tuple
    created_at: str
    verification: dict = field(default_factory=dict)
    scenarios: dict = field(default_factory=dict)

    def __post_init__(self):
        identifier(self.run_id, 'run_id')
        text(self.headline, 'headline', 300)
        text(self.summary, 'summary', 4000)
        object.__setattr__(self, 'paths', tuple(_ids(self.paths, 'paths', 1)))
        object.__setattr__(self, 'limitations', tuple(text(item, 'limitation', 500) for item in self.limitations))
        if not self.limitations:
            raise ContractError('result-limitations-required')
        object.__setattr__(self, 'citations', tuple(_ids(self.citations, 'citations', 1)))
        object.__setattr__(self, 'created_at', utc(self.created_at, 'created_at'))
        if not isinstance(self.verification, dict):
            raise ContractError('verification-not-object')
        if not isinstance(self.scenarios, dict):
            raise ContractError('scenarios-not-object')

    def to_dict(self):
        return asdict(self)


def transition(current, following):
    """가설 상태 전이를 검사한다. 반증된 가설은 새 버전 없이 되돌리지 않는다."""
    one_of(current, HYPOTHESIS_STATUS, 'current_status')
    one_of(following, HYPOTHESIS_STATUS, 'next_status')
    if following not in HYPOTHESIS_TRANSITIONS[current]:
        raise ContractError(f'hypothesis-transition-forbidden:{current}->{following}')
    return following
