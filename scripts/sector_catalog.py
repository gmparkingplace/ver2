"""미국 섹터·업종 탐색 카탈로그 v2의 단일 검증 원본.

이 모듈은 화면 목록, 서버 허용 목록, 수집 대상과 검색 대상의 근거만 만든다.
가격·차트·엔진을 읽지 않고 파일을 쓰지 않는다. 잘못된 카탈로그는 정상 0개로
축소하지 않고 CatalogError로 거절한다.
"""
from dataclasses import dataclass
from datetime import date
from hashlib import sha256
import json
from pathlib import Path
import re
from threading import Lock
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
CATALOG_V2 = ROOT / 'config' / 'sector-catalog-v2.json'
SCHEMA_VERSION = 2
BENCHMARK = 'IWM'
MAX_FILE = 256 * 1024
MAX_NODES = 128
MAX_ALIASES = 20
MAX_GROUPS_PER_SECTOR = 20
MAX_MEMBERS_PER_NODE = 200
MAX_MEMBERS_PER_SECTOR = 200
MAX_MEMBERSHIPS = 1000
MAX_TEXT = 100
MAX_SOURCE = 500
# 기존 config/sector-catalog.json의 광역 11개 코드·순서·한글명을 그대로 고정한다.
SECTORS = (
    ('XLK', '기술'), ('XLF', '금융'), ('XLV', '헬스케어'), ('XLY', '경기소비재'),
    ('XLP', '필수소비재'), ('XLE', '에너지'), ('XLI', '산업재'), ('XLB', '소재'),
    ('XLRE', '부동산'), ('XLU', '유틸리티'), ('XLC', '커뮤니케이션'),
)
SECTOR_IDS = tuple('sector-' + symbol.lower() for symbol, _ in SECTORS)
_SYMBOL = r'[A-Z][A-Z0-9]*(?:[.-][A-Z0-9]+)*'
_URL_SCHEMES = frozenset(('http', 'https'))
_REVISION_LOCK = Lock()
_CACHE = {}


class CatalogError(ValueError):
    """검증되지 않은 카탈로그. reason은 공개 가능한 짧은 코드다."""

    def __init__(self, reason):
        super().__init__(reason)
        self.reason = reason


@dataclass(frozen=True)
class Node:
    id: str
    kind: str
    parent_id: str | None
    name: str
    etf_symbol: str | None
    aliases: tuple[str, ...]
    order: int
    parent_relation: str | None
    identity_url: str | None
    identity_checked_on: str | None


@dataclass(frozen=True)
class Membership:
    node_id: str
    symbol: str
    name: str
    relation: str
    source_url: str
    verified_on: str | None
    review_note: str | None
    valid_from: str | None
    valid_to: str | None


@dataclass(frozen=True)
class Catalog:
    revision: str
    digest: str
    benchmark: str
    nodes: tuple[Node, ...]
    memberships: tuple[Membership, ...]

    def node(self, node_id):
        for item in self.nodes:
            if item.id == node_id:
                return item
        return None

    def sector_nodes(self):
        return tuple(item for item in sorted(self.nodes, key=lambda n: n.order) if item.kind == 'sector')

    def industry_nodes(self):
        return tuple(item for item in sorted(self.nodes, key=lambda n: n.order) if item.kind == 'industry')

    def children(self, node_id):
        return tuple(item for item in sorted(self.nodes, key=lambda n: n.order)
                     if item.kind == 'industry' and item.parent_id == node_id)

    def members(self, node_id):
        return tuple(item for item in self.memberships if item.node_id == node_id)

    def member_symbols(self, node_id):
        """업종은 직접 연결, 광역은 하위 업종을 합친 뒤 코드로 중복 제거한다."""
        node = self.node(node_id)
        if node is None:
            return ()
        if node.kind == 'industry':
            return tuple(item.symbol for item in self.members(node_id))
        symbols = []
        for child in self.children(node_id):
            for item in self.members(child.id):
                if item.symbol not in symbols:
                    symbols.append(item.symbol)
        return tuple(symbols)

    def member_count(self, node_id):
        return len(self.member_symbols(node_id))

    def assets(self, node_id):
        """그룹 이름을 포함한 등록 종목. 광역은 하위 업종 순서를 보존한다."""
        node = self.node(node_id)
        if node is None:
            return ()
        result = []
        if node.kind == 'industry':
            result.extend(dict(symbol=item.symbol, name=item.name, kind='stock',
                               group=node.name) for item in self.members(node_id))
            return tuple(result)
        seen = set()
        for child in self.children(node_id):
            for item in self.members(child.id):
                if item.symbol in seen:
                    continue
                seen.add(item.symbol)
                result.append(dict(symbol=item.symbol, name=item.name, kind='stock',
                                   group=child.name))
        return tuple(result)

    def groups(self, node_id):
        """엔진 bundle에 보낼 비어 있지 않은 그룹만 만든다."""
        node = self.node(node_id)
        if node is None:
            return ()
        if node.kind == 'industry':
            symbols = [item.symbol for item in self.members(node_id)]
            return (dict(name=node.name, symbols=symbols),) if symbols else ()
        result = []
        for child in self.children(node_id):
            symbols = [item.symbol for item in self.members(child.id)]
            if symbols:
                result.append(dict(name=child.name, symbols=symbols))
        return tuple(result)

    def etf_nodes(self):
        return tuple(item for item in self.industry_nodes() if item.etf_symbol)


def _unique_object(pairs):
    value = {}
    for key, item in pairs:
        if key in value:
            raise CatalogError('duplicate-json-key')
        value[key] = item
    return value


def _text(value, field, maximum=MAX_TEXT):
    if (not isinstance(value, str) or not value or value != value.strip()
            or len(value) > maximum):
        raise CatalogError('invalid-' + field)
    return value


def _optional_text(value, field, maximum=MAX_TEXT):
    if value is None:
        return None
    return _text(value, field, maximum)


def _symbol(value, field='symbol'):
    if (not isinstance(value, str) or not 1 <= len(value) <= 24
            or value != value.upper() or not re.fullmatch(_SYMBOL, value)):
        raise CatalogError('invalid-' + field)
    return value


def _date(value, field):
    if not isinstance(value, str) or len(value) != 10:
        raise CatalogError('invalid-' + field)
    try:
        parsed = date.fromisoformat(value)
    except ValueError:
        raise CatalogError('invalid-' + field) from None
    if parsed.isoformat() != value or not 1900 <= parsed.year <= 2100:
        raise CatalogError('invalid-' + field)
    return value


def _url(value, field='source'):
    if not isinstance(value, str) or not 1 <= len(value) <= MAX_SOURCE:
        raise CatalogError('invalid-' + field)
    try:
        parts = urlsplit(value)
    except ValueError:
        raise CatalogError('invalid-' + field) from None
    if (parts.scheme not in _URL_SCHEMES or not parts.netloc or parts.username
            or parts.password or any(char.isspace() for char in value)):
        raise CatalogError('invalid-' + field)
    return value


def _aliases(value):
    if not isinstance(value, list) or len(value) > MAX_ALIASES:
        raise CatalogError('invalid-aliases')
    result, seen = [], set()
    for item in value:
        text = _text(item, 'alias')
        folded = text.casefold()
        if folded in seen:
            raise CatalogError('duplicate-alias')
        seen.add(folded)
        result.append(text)
    return tuple(result)


def _parse_node(raw):
    if not isinstance(raw, dict):
        raise CatalogError('invalid-node')
    allowed = {'id', 'kind', 'parentId', 'name', 'etfSymbol', 'aliases', 'order',
               'parentRelation', 'identitySource'}
    if set(raw) - allowed:
        raise CatalogError('invalid-node-field')
    node_id = _text(raw.get('id'), 'node-id', 80)
    if not re.fullmatch(r'(?:sector|industry)-[a-z0-9]+(?:-[a-z0-9]+)*', node_id):
        raise CatalogError('invalid-node-id')
    kind = raw.get('kind')
    if kind not in ('sector', 'industry'):
        raise CatalogError('invalid-node-kind')
    name = _text(raw.get('name'), 'node-name')
    aliases = _aliases(raw.get('aliases'))
    order = raw.get('order')
    if type(order) is not int or not 1 <= order <= 999:
        raise CatalogError('invalid-node-order')
    etf = raw.get('etfSymbol')
    if etf is not None:
        etf = _symbol(etf, 'etf-symbol')
        if etf == BENCHMARK:
            raise CatalogError('benchmark-not-a-sector-etf')
    parent_id = raw.get('parentId')
    parent_relation = raw.get('parentRelation')
    identity = raw.get('identitySource')
    identity_url = identity_checked = None
    if identity is not None:
        if not isinstance(identity, dict) or set(identity) != {'url', 'checkedOn'}:
            raise CatalogError('invalid-identity-source')
        identity_url = _url(identity['url'], 'identity-source')
        identity_checked = _date(identity['checkedOn'], 'identity-checked-on')
    if kind == 'sector':
        if parent_id is not None or parent_relation is not None or identity is not None:
            raise CatalogError('invalid-sector-node')
        if etf is None:
            raise CatalogError('missing-sector-etf')
    else:
        if not isinstance(parent_id, str):
            raise CatalogError('missing-industry-parent')
        if parent_relation != 'editorial-navigation':
            raise CatalogError('invalid-parent-relation')
        if etf is not None and identity is None:
            raise CatalogError('missing-etf-identity')
        if etf is None and identity is not None:
            raise CatalogError('unexpected-etf-identity')
    return Node(node_id, kind, parent_id, name, etf, aliases, order,
                parent_relation, identity_url, identity_checked)


def _parse_membership(raw, node_by_id, etf_symbols):
    if not isinstance(raw, dict):
        raise CatalogError('invalid-membership')
    allowed = {'nodeId', 'symbol', 'name', 'relation', 'sourceUrl', 'verifiedOn',
               'reviewNote', 'validFrom', 'validTo'}
    if set(raw) - allowed:
        raise CatalogError('invalid-membership-field')
    node_id = _text(raw.get('nodeId'), 'membership-node', 80)
    node = node_by_id.get(node_id)
    if node is None or node.kind != 'industry':
        raise CatalogError('membership-node-not-industry')
    symbol = _symbol(raw.get('symbol'))
    if symbol == BENCHMARK or symbol in etf_symbols:
        raise CatalogError('etf-cannot-be-member')
    name = _text(raw.get('name'), 'member-name', 200)
    if raw.get('relation') != 'editorial-sample':
        raise CatalogError('invalid-relation')
    source_url = _url(raw.get('sourceUrl'), 'source-url')
    if 'verifiedOn' not in raw:
        raise CatalogError('missing-verified-on')
    verified_on = raw['verifiedOn']
    if verified_on is not None:
        verified_on = _date(verified_on, 'verified-on')
    review_note = _optional_text(raw.get('reviewNote'), 'review-note', 200)
    if verified_on is None and not review_note:
        raise CatalogError('unverified-member-needs-note')
    valid_from = raw.get('validFrom')
    valid_to = raw.get('validTo')
    if valid_from is not None:
        valid_from = _date(valid_from, 'valid-from')
    if valid_to is not None:
        valid_to = _date(valid_to, 'valid-to')
    if valid_from and valid_to and valid_from > valid_to:
        raise CatalogError('invalid-validity-range')
    return Membership(node_id, symbol, name, 'editorial-sample', source_url,
                      verified_on, review_note, valid_from, valid_to)


def _parse(value):
    if not isinstance(value, dict):
        raise CatalogError('invalid-catalog')
    allowed = {'schemaVersion', 'catalogRevision', 'benchmarkSymbol', 'updatedAt',
               'nodes', 'memberships'}
    if set(value) - allowed or not {'schemaVersion', 'benchmarkSymbol', 'nodes',
                                    'memberships'} <= set(value):
        raise CatalogError('invalid-catalog-fields')
    if value.get('schemaVersion') != SCHEMA_VERSION:
        raise CatalogError('unsupported-schema-version')
    if value.get('benchmarkSymbol') != BENCHMARK:
        raise CatalogError('invalid-benchmark')
    label = value.get('catalogRevision')
    if label is not None:
        label = _text(label, 'catalog-revision', 80)
    updated_at = value.get('updatedAt')
    if updated_at is not None:
        _date(updated_at, 'updated-at')
    raw_nodes = value['nodes']
    if not isinstance(raw_nodes, list) or not 11 <= len(raw_nodes) <= MAX_NODES:
        raise CatalogError('invalid-nodes')
    nodes = tuple(_parse_node(raw) for raw in raw_nodes)
    if len({item.id for item in nodes}) != len(nodes):
        raise CatalogError('duplicate-node-id')
    if len({item.order for item in nodes}) != len(nodes):
        raise CatalogError('duplicate-node-order')
    sectors = [item for item in nodes if item.kind == 'sector']
    industries = [item for item in nodes if item.kind == 'industry']
    expected_symbols = [symbol for symbol, _ in SECTORS]
    if (len(sectors) != 11
            or [item.etf_symbol for item in sorted(sectors, key=lambda n: n.order)] != expected_symbols):
        raise CatalogError('invalid-sector-set')
    for item, (symbol, name) in zip(sorted(sectors, key=lambda n: n.order), SECTORS):
        if item.id != 'sector-' + symbol.lower() or item.etf_symbol != symbol or item.name != name:
            raise CatalogError('invalid-sector')
    sector_by_id = {item.id: item for item in sectors}
    for item in industries:
        parent = sector_by_id.get(item.parent_id)
        if parent is None:
            raise CatalogError('missing-industry-parent')
        if not item.id.startswith('industry-'):
            raise CatalogError('invalid-industry-id')
    counts = {}
    for item in industries:
        counts[item.parent_id] = counts.get(item.parent_id, 0) + 1
    if any(count > MAX_GROUPS_PER_SECTOR for count in counts.values()):
        raise CatalogError('too-many-industries')
    etf_symbols = [item.etf_symbol for item in nodes if item.etf_symbol]
    if len(set(etf_symbols)) != len(etf_symbols):
        raise CatalogError('duplicate-etf-symbol')
    raw_members = value['memberships']
    if not isinstance(raw_members, list) or len(raw_members) > MAX_MEMBERSHIPS:
        raise CatalogError('invalid-memberships')
    node_by_id = {item.id: item for item in nodes}
    memberships = tuple(_parse_membership(raw, node_by_id, set(etf_symbols))
                        for raw in raw_members)
    if len({(item.node_id, item.symbol) for item in memberships}) != len(memberships):
        raise CatalogError('duplicate-member')
    by_node = {}
    by_sector = {}
    for item in memberships:
        by_node[item.node_id] = by_node.get(item.node_id, 0) + 1
        parent = node_by_id[item.node_id].parent_id
        by_sector.setdefault(parent, set()).add(item.symbol)
    if any(count > MAX_MEMBERS_PER_NODE for count in by_node.values()):
        raise CatalogError('too-many-members')
    if any(len(symbols) > MAX_MEMBERS_PER_SECTOR for symbols in by_sector.values()):
        raise CatalogError('too-many-sector-members')
    # 같은 부모 안의 두 업종에 같은 주식을 등록하면 어느 업종의 표본인지 확정할 수 없다.
    sector_counts = {}
    for item in memberships:
        parent = node_by_id[item.node_id].parent_id
        sector_counts.setdefault(parent, {})
        seen = sector_counts[parent]
        if item.symbol in seen and seen[item.symbol] != item.node_id:
            raise CatalogError('duplicate-member-in-sector')
        seen[item.symbol] = item.node_id
    core = {key: item for key, item in value.items() if key != 'catalogRevision'}
    canonical = json.dumps(core, ensure_ascii=False, sort_keys=True, separators=(',', ':'),
                           allow_nan=False).encode()
    digest = sha256(canonical).hexdigest()
    revision = (f'{label}.{digest[:8]}' if label else f'catalog-{digest[:12]}')
    return Catalog(revision, digest, BENCHMARK, nodes, memberships)


def load(path=None):
    """고정 파일만 읽고, 같은 내용의 검증 결과만 메모리에 재사용한다.

    반환값은 frozen dataclass와 tuple이라 호출자가 바꿀 수 없다. 매번 파일의
    SHA-256을 확인하므로 mtime이 같은 교체나 같은 크기의 수정도 이전 검증본을
    재사용하지 않는다. 내용이 같으면 같은 revision을 유지한다.
    """
    target = Path(path) if path is not None else CATALOG_V2
    try:
        with target.open('rb') as stream:
            raw = stream.read(MAX_FILE + 1)
    except OSError:
        raise CatalogError('catalog-unavailable') from None
    if len(raw) > MAX_FILE:
        raise CatalogError('catalog-too-large')
    digest = sha256(raw).hexdigest()
    key = str(target)
    with _REVISION_LOCK:
        hit = _CACHE.get(key)
        if hit and hit[0] == digest:
            return hit[1]
    try:
        text = raw.decode('utf-8')
        value = json.loads(text, object_pairs_hook=_unique_object,
                           parse_constant=lambda _: (_ for _ in ()).throw(
                               CatalogError('nonfinite-json')))
    except CatalogError:
        raise
    except (UnicodeError, ValueError, TypeError):
        raise CatalogError('invalid-json') from None
    catalog = _parse(value)
    with _REVISION_LOCK:
        _CACHE[key] = (digest, catalog)
        while len(_CACHE) > 8:
            _CACHE.pop(next(iter(_CACHE)))
    return catalog


def clear_cache():
    with _REVISION_LOCK:
        _CACHE.clear()


def watch_symbols(catalog=None):
    """검증된 IWM+광역 11+등록 업종 ETF 목록. 순서와 중복 없음."""
    catalog = catalog or load()
    symbols = [catalog.benchmark]
    symbols.extend(item.etf_symbol for item in catalog.sector_nodes())
    symbols.extend(item.etf_symbol for item in catalog.etf_nodes())
    if len(symbols) != len(set(symbols)):
        raise CatalogError('duplicate-watch-symbol')
    return tuple(symbols)


def v1_sectors(catalog=None):
    """v2에서 기존 /api/sector-screener 형식으로 투영한다.

    광역 11개와 비어 있지 않은 주식 그룹만 내보내며 업종 ETF는 12번째 줄이나
    그룹의 주식으로 넣지 않는다. v1 응답의 코드·순서·그룹 이름을 유지한다.
    """
    catalog = catalog or load()
    result = []
    for sector in catalog.sector_nodes():
        groups, assets = [], []
        for child in catalog.children(sector.id):
            members = catalog.members(child.id)
            if not members:
                continue
            groups.append(dict(name=child.name,
                               symbols=[item.symbol for item in members]))
            assets.extend(dict(symbol=item.symbol, name=item.name, kind='stock',
                               group=child.name) for item in members)
        result.append(dict(symbol=sector.etf_symbol, name=sector.name,
                           groups=groups, assets=assets))
    return result
