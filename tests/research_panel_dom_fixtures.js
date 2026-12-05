// AI 중장기 분석 패널의 DOM 조립 회귀 검사 (가짜 DOM, 합성 자료, 네트워크 없음)
'use strict';

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ROOT = path.resolve(__dirname, '..');
const PANEL = path.join(ROOT, 'results/dashboard/research-panel.js');
const panelSource = fs.readFileSync(PANEL, 'utf8');
assert(!panelSource.includes('innerHTML'), '분석 패널은 innerHTML을 쓰지 않아야 한다');

const IDS = [
  'researchStatus', 'researchBody', 'researchAsOf', 'researchAnalysis', 'researchHeadline',
  'researchSummary', 'researchPaths', 'researchLimitsBox', 'researchLimits', 'researchMetrics',
  'researchSources', 'researchHint', 'researchLoad', 'groupResearch', 'researchMarket',
  'researchHistory', 'researchHistoryBody', 'researchRun', 'researchJob', 'researchJobStatus',
  'researchJobSteps', 'researchRunHint', 'researchRoot', 'researchRootChoice', 'researchImportPath',
  'researchImport', 'researchPathHint', 'researchForce', 'researchZone', 'researchZoneBody',
  'researchScenarios', 'researchScenariosBody', 'researchScenariosNote',
];

function textNode(value) {
  return {nodeType: 3, textContent: String(value), children: []};
}

function element(tag) {
  return {
    nodeType: 1,
    tagName: String(tag).toUpperCase(),
    className: '',
    hidden: false,
    disabled: false,
    open: false,
    value: '',
    checked: false,
    children: [],
    _text: '',
    get textContent() { return this._text + this.children.map((child) => child.textContent).join(''); },
    set textContent(value) { this._text = String(value); this.children = []; },
    append(...items) { this.children.push(...items); },
    addEventListener() {},
    setAttribute() {},
    querySelector() { return null; },
  };
}

function createPanel(file) {
  const elements = new Map();
  for (const id of IDS) {
    const node = element(id === 'researchForce' ? 'input' : 'div');
    node.id = id;
    elements.set(id, node);
  }
  const document = {
    readyState: 'loading',
    getElementById(id) { return elements.get(id) || null; },
    createElement(tag) { return element(tag); },
    createTextNode(value) { return textNode(value); },
    addEventListener() {},
    querySelector() { return null; },
  };
  const sandbox = {document, console, setTimeout, clearTimeout,
    fetch() { return Promise.reject(new Error('no network')); }};
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  sandbox.S = {symbol: 'AAPL'};
  vm.createContext(sandbox);
  vm.runInContext(fs.readFileSync(file, 'utf8'), sandbox);
  return {panel: sandbox.ResearchPanel, sandbox, elements};
}

function shape(node) {
  if (node.nodeType === 3) return ['#text', node.textContent];
  return [node.tagName.toLowerCase(), node.className, node._text, node.children.map(shape)];
}

function clone(value) {
  return value === undefined ? null : JSON.parse(JSON.stringify(value));
}

function snapshot(ctx, label) {
  const elements = {};
  for (const id of IDS) elements[id] = shape(ctx.elements.get(id));
  const props = {};
  for (const id of ['researchBody', 'researchAnalysis', 'researchMarket', 'researchZone',
    'researchHistory', 'researchJob', 'researchScenarios', 'researchLimitsBox', 'researchRun',
    'researchRoot', 'researchRootChoice']) {
    const node = ctx.elements.get(id);
    props[id] = {hidden: node.hidden, disabled: node.disabled, value: node.value};
  }
  const options = ctx.elements.get('researchRootChoice').children.map((child) => ({
    tag: child.tagName.toLowerCase(), text: child.textContent, value: child.value}));
  return {label, elements, props, options, summary: clone(ctx.sandbox.__researchSummary)};
}

const rich = {
  available: true, ticker: 'AAPL', as_of: '2026-11-14T00:00:00Z',
  coverage: {documents: 7, facts: 101, events: 15, excerpts: 0},
  metrics: [
    {id: 'revenue-ttm', label: '최근 4분기 매출', value: 478834000000, unit: 'USD'},
    {id: 'gross-margin-ttm', label: '매출총이익률', value: 48.79, unit: '%'},
    {id: 'zero', label: '영', value: 0, unit: ''},
    {id: 'ratio', label: '비율', value: 1.234, unit: 'ratio'},
    {id: 'bad', label: '결측', value: NaN, unit: '%'},
  ],
  filings: [{form: '10-K', published_at: '2026-10-30T00:00:00Z'}],
  market: {
    vix: {date: '2026-11-13', close: 19.3, change_20d: -3.45, percentile_1y: 77.4},
    short_interest: {settlement: '2026-10-30', shares: 144791472, days_to_cover: 3.36},
    relative: {benchmark: 'SPY', sector_etf: 'XLK', excess: {63: 9.2, 252: 16.29},
      sector_excess: {63: 21.86, 252: 22.02}},
    valuation: {price: {date: '2026-11-13', close: 356.27},
      metrics: [{id: 'pe-ttm', label: '주가수익비율', value: 39.7, unit: 'ratio'},
        {id: 'fcf-yield-ttm', label: '잉여현금흐름 수익률', value: 2.63, unit: '%'},
        {id: 'market-cap', label: '시가총액(근사)', value: 5177380321484.68, unit: 'USD'}]},
  },
  priceZone: {technical: {low: 100, high: 120}, valuation: {low: 90, high: 130},
    psr: {current: 8.5, table: [{multiple: 5, price: 100}, {multiple: 10, price: 200}]},
    overlap: {low: 105, high: 115}, invalidation: 95,
    assumptions: ['가정 하나', '가정 둘', '가정 셋'],
    limitations: ['한계 하나', '한계 둘', '한계 셋']},
  chart: {available: true, ticker: 'AAPL', timeframe: 'D', as_of: '2026-11-14T00:00:00Z',
    verdict: {code: 'wait', label: '조건 대기'}},
  analysis: {
    run_id: 'run-test', as_of: '2026-11-14T00:00:00Z', created_at: '2026-11-14T00:10:00Z',
    headline: '매출 기반과 현금창출이 함께 확인됨',
    summary: '최근 12개월 매출과 현금흐름이 같은 방향임을 확인했습니다.',
    warnings: ['근거에 없는 수치 표현: 12%'],
    limitations: ['시장 기대 자료 없음', '공시 지연'],
    verification: {ok: false},
    history: {run_count: 2, due_paths: [{id: 'hyp-1', claim: '검증할 경로', verify_by: '2026-10-01'}],
      compare: {previous_run_id: 'run-old', current_run_id: 'run-test', new_event_count: 1,
        new_events: [{headline: '10-Q 공시', published_at: '2026-10-30T00:00:00Z'}],
        metric_changes: [{id: 'revenue-ttm', label: '최근 4분기 매출', unit: 'USD',
          previous: 400, current: 440, delta: 40}]}},
    paths: [
      {claim: '매출 자료가 네 분기 연속 존재한다', verify_by: '2027-02-01',
        invalidation: '자료가 사라지면 무효', assumptions: ['예시 가정'],
        steps: [{step: '공시 확인', status: 'confirmed'},
          {step: '현금흐름 확인', status: 'assumed'},
          {step: '시장 확인', status: 'missing'},
          {step: '반대 확인', status: 'contradicted'},
          {step: '기타 확인', status: 'other'}]},
      {claim: '가정 없는 경로', verify_by: '2027-03-01', invalidation: '없음',
        assumptions: [], steps: []},
    ],
    scenarios: {status: 'ready', reason: '사업 동인별 예시 가정', cases: [
      {id: 'bear', title: '성장 둔화', horizon: '2027-11-14', method: 'equity-sales',
        narrative: '매출 전환과 현금 소요를 달리 가정합니다.',
        drivers: ['수주 전환 → 예상 매출 → 자금 소요 → 주당 가치'],
        inputs: {revenue: 1e9, multiple: 2, shares: 1e8, net_cash: -1e8},
        assumptions: [{name: 'shares', value: 1e8, unit: 'shares', rationale: '희석 가정', evidence: ['fact-test']},
          {name: 'revenue', value: 1e9, unit: 'USD', rationale: '매출 가정', evidence: []}],
        invalidation: '수주 전환이 두 분기 지연',
        rerating: {direction: 'flat', rationale: '배수 근거', catalysts: ['반복 매출'],
          risks: ['증자'], evidence: ['fact-test']},
        computed: {price: 19, upside_pct: 0, current_multiple: 2, counterfactual_price: 0,
          multiple_effect_price: 0, rerating_note: '과거와 미래를 구분합니다.',
          current_multiple_basis: {id: 'pe', period: '2026', denominator: {period: '2025'},
            sources: ['fact-a', 'fact-b']}}},
      {id: 'base', title: '점진 개선', horizon: '2028-11-14', method: 'ev-sales',
        narrative: '', drivers: [], inputs: {multiple: 0}, assumptions: [],
        invalidation: '지연', computed: {price: 29, upside_pct: -12.345, current_multiple: 0,
          counterfactual_price: 20, multiple_effect_price: 9, note: ''}},
      {id: 'bull', title: '전환 가속', horizon: '2029-11-14', method: 'earnings',
        narrative: '가속', drivers: ['하나'], inputs: {}, assumptions: [], invalidation: '중단',
        rerating: {rationale: '', catalysts: [], risks: [], evidence: []},
        computed: {price: null, upside_pct: null, note: '메모'}},
    ]},
  },
};

const edge = {
  available: true, ticker: 'AAPL', as_of: '',
  coverage: {documents: 0, facts: 0, events: 0},
  metrics: [],
  filings: [],
  market: {vix: {close: 0, change_20d: 0, percentile_1y: 0},
    short_interest: {settlement: '', shares: 0, days_to_cover: 0},
    relative: {sector_etf: '', excess: {63: 0}, sector_excess: {63: 0}},
    valuation: {metrics: [{id: 'pe-ttm', value: 0}, {id: 'fcf-yield-ttm', value: 0},
      {id: 'market-cap', value: 0}]}},
  priceZone: {technical: {low: 0, high: 0}, valuation: {low: 0, high: 0},
    psr: {current: null, table: [{multiple: 0, price: 0}]}, overlap: {low: 0, high: 0},
    invalidation: 0, assumptions: ['a', 'b', 'c'], limitations: []},
  chart: {available: true, timeframe: '', as_of: '', verdict: {code: 'code'}},
  analysis: {headline: '0', summary: '', warnings: [], limitations: [], verification: {ok: true},
    history: {run_count: 0, compare: {previous_run_id: 'run-0', new_event_count: 0,
      new_events: [], metric_changes: []}, due_paths: []},
    paths: [{claim: '', verify_by: '', invalidation: '', steps: [{step: '', status: 'other'}]}],
    scenarios: {status: 'ready', reason: '', cases: [
      {id: 'base', title: '', horizon: '', method: 'unknown', narrative: undefined,
        drivers: [''], inputs: undefined, assumptions: [],
        invalidation: '', computed: {price: 0, upside_pct: 0, current_multiple: 0,
          counterfactual_price: 0, multiple_effect_price: 0}},
      {id: 'mystery', title: 'T', horizon: 'H', method: 'earnings', narrative: '',
        drivers: [], inputs: {multiple: 0},
        assumptions: [{name: 'revenue', value: 0, unit: 'USD', rationale: '', evidence: []},
          {name: 'shares', value: false, unit: 'shares', rationale: 'r', evidence: ['e']},
          {name: 'gross', value: 0, unit: '', rationale: 'r'}],
        invalidation: 'i', computed: {price: 12, upside_pct: -0.5, current_multiple: 0,
          counterfactual_price: 0, multiple_effect_price: 0, note: 'n'}},
    ]}},
};

const noAnalysis = {
  available: true, ticker: 'AAPL', as_of: '2026-11-14T00:00:00Z',
  coverage: {documents: 1, facts: 2, events: 3}, metrics: [], filings: [], analysis: null,
  market: null, chart: null, priceZone: null,
};

const scenariosNotReady = {
  ...noAnalysis,
  analysis: {headline: 'h', summary: 's', warnings: [], limitations: [], verification: {ok: true},
    history: null, paths: [], scenarios: {status: 'missing', reason: '이유'}},
};

async function runSequence(file) {
  const ctx = createPanel(file);
  const {panel, sandbox} = ctx;
  const snapshots = [];
  const snap = (label) => snapshots.push(snapshot(ctx, label));

  sandbox.S = {symbol: 'AAPL'};
  panel.render(rich);
  snap('rich');
  panel.render(edge);
  snap('edge');
  panel.render(noAnalysis);
  snap('no-analysis');
  panel.render(scenariosNotReady);
  snap('scenarios-not-ready');
  panel.render({available: false, ticker: 'AAPL', reason: 'no-store'});
  snap('no-store');
  panel.render({available: false, ticker: 'AAPL', error: 'boom', message: '서비스 오류'});
  snap('error');
  panel.render({available: true, ticker: 'MSFT', coverage: {}, analysis: null});
  snap('mismatch');

  sandbox.S.symbol = 'AAPL';
  panel.renderJob({ticker: 'AAPL', id: 'job-1', status: 'running', steps: [
    {id: 'filings', label: '공시·재무 수집', status: 'done'},
    {id: 'analysis', label: 'AI 분석·검증', status: 'running'},
    {id: 'other', label: '', status: 'other'}]});
  snap('job-running');
  panel.renderJob({ticker: 'AAPL', id: 'job-1', status: 'done', runId: 'run-1', steps: [
    {id: 'filings', label: '공시·재무 수집', status: 'done'}]});
  snap('job-done');
  panel.renderJob({ticker: 'AAPL', id: 'job-2', status: 'failed', error: 'codex-not-installed',
    steps: [{id: 'analysis', label: 'AI 분석·검증', status: 'failed'}]});
  snap('job-failed');
  panel.renderJob(null);
  snap('job-null');

  sandbox.fetch = () => Promise.resolve({ok: true, status: 200,
    json: () => Promise.resolve({roots: ['/a', '/b', '/c']})});
  await panel.loadRoots();
  snap('roots-three');
  panel.state.rootsLoaded = false;
  sandbox.fetch = () => Promise.resolve({ok: true, status: 200,
    json: () => Promise.resolve({roots: []})});
  await panel.loadRoots();
  snap('roots-empty');
  panel.state.rootsLoaded = false;
  sandbox.fetch = () => Promise.resolve({ok: true, status: 200,
    json: () => Promise.resolve({roots: ['/only']})});
  await panel.loadRoots();
  snap('roots-one');
  return snapshots;
}

function byLabel(snapshots, label) {
  const found = snapshots.find((item) => item.label === label);
  assert(found, '스냅샷이 있어야 한다: ' + label);
  return found;
}

function assertRich(snapshots) {
  const snap = byLabel(snapshots, 'rich');
  const elements = snap.elements;

  assert.deepStrictEqual(elements.researchMetrics, ['div', '', '', [
    ['div', 'researchMetric', '', [
      ['span', 'researchMetricLabel', '최근 4분기 매출', []],
      ['strong', '', '4,788.3억 달러', []],
    ]],
    ['div', 'researchMetric', '', [
      ['span', 'researchMetricLabel', '매출총이익률', []],
      ['strong', '', '48.79%', []],
    ]],
    ['div', 'researchMetric', '', [
      ['span', 'researchMetricLabel', '영', []],
      ['strong', '', '0 ', []],
    ]],
    ['div', 'researchMetric', '', [
      ['span', 'researchMetricLabel', '비율', []],
      ['strong', '', '1.23 ratio', []],
    ]],
    ['div', 'researchMetric', '', [
      ['span', 'researchMetricLabel', '결측', []],
      ['strong', '', '-', []],
    ]],
  ]], '지표 셀의 태그·클래스·문구·순서를 보존한다');

  const market = elements.researchMarket;
  assert.equal(market[3].length, 8, 'VIX·상대·가치·공매도·차트 칩 8개');
  assert.deepStrictEqual(market[3][0], ['div', 'researchMarketItem', '', [
    ['span', '', 'VIX', []],
    ['strong', '', '19.3', []],
    ['span', 'researchMarketNote', '20거래일 -3.45% · 1년 77.4%', []],
  ]], 'VIX 칩의 값·보조 문구 순서');
  assert.deepStrictEqual(market[3][1][3], [
    ['span', '', 'S&P 대비 3개월', []],
    ['strong', '', '+9.2%p', []],
    ['span', 'researchMarketNote', '12개월 +16.29%p', []],
  ], 'S&P 상대 칩');
  assert.deepStrictEqual(market[3][2][3], [
    ['span', '', '업종(XLK) 대비 3개월', []],
    ['strong', '', '+21.86%p', []],
    ['span', 'researchMarketNote', '12개월 +22.02%p', []],
  ], '업종 상대 칩');
  assert.deepStrictEqual(market[3][5], ['div', 'researchMarketItem', '', [
    ['span', '', '시가총액(근사)', []],
    ['strong', '', '5.18조 달러', []],
  ]], '보조 문구가 없으면 span을 만들지 않는다');
  assert.deepStrictEqual(market[3][6], ['div', 'researchMarketItem', '', [
    ['span', '', '공매도 잔고', []],
    ['strong', '', '1.45억주', []],
    ['span', 'researchMarketNote', '결제일 2026-10-30 · 커버 3.36일', []],
  ]], '공매도 칩');
  assert.deepStrictEqual(market[3][7], ['div', 'researchMarketItem', '', [
    ['span', '', '차트 판단(기술적)', []],
    ['strong', '', '조건 대기 · D', []],
    ['span', 'researchMarketNote', '2026-11-14 기준', []],
  ]], '차트 판단 칩을 마지막에 붙인다');

  const paths = elements.researchPaths;
  assert.equal(paths[3].length, 2, '경로 두 개');
  assert.deepStrictEqual(paths[3][0][3][0], ['h4', '', '1. 매출 자료가 네 분기 연속 존재한다', []]);
  assert.deepStrictEqual(paths[3][0][3][1][3][0], ['li', '', '', [
    ['span', 'researchStep researchStep-confirmed', '확인', []],
    ['#text', ' 공시 확인'],
  ]], '단계 배지와 본문 텍스트 노드 순서');
  assert.deepStrictEqual(paths[3][0][3][1][3][4][3][0],
    ['span', 'researchStep researchStep-other', 'other', []],
    '알 수 없는 상태는 상태 문자열을 그대로 쓴다');
  assert.deepStrictEqual(paths[3][0][3][2], ['p', 'hint', '가정: 예시 가정', []]);
  assert.deepStrictEqual(paths[3][0][3][3], ['p', 'hint', '확인 기한 2027-02-01 · 무효화: 자료가 사라지면 무효', []]);
  assert.equal(paths[3][1][3][1][3].length, 0, '단계가 없으면 빈 ul');

  const zoneRows = elements.researchZoneBody[3];
  assert.equal(zoneRows.length, 9, '가격대 행 수');
  assert.deepStrictEqual(zoneRows[0], ['p', 'researchZoneLine', '', [
    ['strong', '', '기술적 지지 ', []],
    ['#text', '$100 ~ $120'],
  ]], '가격대 행은 strong 뒤 텍스트 노드');
  assert.deepStrictEqual(zoneRows[2], ['p', 'researchZoneLine', '', [
    ['strong', '', '현재 PSR ', []],
    ['#text', '8.5배'],
  ]]);
  assert.deepStrictEqual(zoneRows[3], ['p', 'researchZoneLine', 'PSR 배수: 5배 $100 · 10배 $200', []]);
  assert.deepStrictEqual(zoneRows[8], ['p', 'hint', '한계 하나 한계 둘', []]);

  assert.deepStrictEqual(elements.researchHistoryBody[3].map((row) => row[2]), [
    '완료 분석 2회 · 직전 분석 run-old',
    '새 공시 1건',
    '  · 10-Q 공시 (2026-10-30)',
    '  · 최근 4분기 매출: $400 → $440 (+$40)',
    '검증 시점이 지난 경로 1개',
    '  · 검증할 경로 (기한 2026-10-01)',
  ], '이전 분석 비교 문구와 순서');

  const scenarios = elements.researchScenariosBody[3];
  assert.equal(scenarios.length, 3, '시나리오 세 개');
  const first = scenarios[0];
  assert.deepStrictEqual(first[3].map((child) => child[0]), [
    'h4', 'strong', 'p', 'p', 'p', 'p', 'p', 'p', 'p', 'p', 'details', 'p',
  ], '시나리오 카드 자식 순서');
  assert.deepStrictEqual(first[3][1], ['strong', 'researchScenarioPrice',
    '$19 · 2027-11-14 평가 가정 · 기준 주가 대비 0%', []]);
  assert.deepStrictEqual(first[3][5], ['p', 'researchScenarioMultiple',
    '미래 적용 배수 2배 · 현재 비교 배수 2배', []]);
  assert.deepStrictEqual(first[3][6], ['p', 'hint',
    '같은 미래 실적에 현재 배수 유지 시 $0 → 미래 배수 적용 $19 · 배수 변화 기여 $0', []]);
  assert.deepStrictEqual(first[3][10][3][0], ['summary', '', '입력 가정과 근거', []]);
  assert.deepStrictEqual(first[3][10][3][1], ['p', '',
    '현재 배수의 관측 기준: pe · 분모 기간 "2025" · 근거 fact-a, fact-b', []]);
  assert.deepStrictEqual(first[3][10][3][3], ['p', '',
    '예상 희석후 주식수 100,000,000주 (가정) · 희석 가정 · 근거 fact-test', []]);
  assert.deepStrictEqual(first[3][10][3][4], ['p', '',
    '예상 연매출 10억 달러 (가정) · 매출 가정 · 근거 ', []]);
  assert.deepStrictEqual(scenarios[1][3][1], ['strong', 'researchScenarioPrice',
    '$29 · 2028-11-14 평가 가정 · 기준 주가 대비 -12.3%', []]);
  assert.deepStrictEqual(scenarios[1][3][2], ['p', '', '', []]);
  assert.deepStrictEqual(scenarios[1][3][3], ['p', 'hint',
    '계산: (예상 연매출 × EV/매출 + 예상 순현금) ÷ 희석후 주식수', []]);
  assert.deepStrictEqual(scenarios[2][3][1], ['strong', 'researchScenarioPrice',
    '- · 2029-11-14 평가 가정', []]);
  assert.deepStrictEqual(scenarios[2][3][5], ['p', 'researchScenarioMultiple',
    '미래 적용 배수 NaN배 · 현재 비교 배수 확인 불가', []]);

  assert.equal(elements.researchAnalysis[0], 'div');
  assert.equal(snap.summary.ticker, 'AAPL');
  assert.equal(snap.summary.scenarios.status, 'ready');
}

function assertEdge(snapshots) {
  const snap = byLabel(snapshots, 'edge');
  const elements = snap.elements;
  assert.deepStrictEqual(elements.researchMetrics, ['div', '', '계산할 수 있는 지표가 아직 없습니다.', []],
    '지표가 없으면 안내 문구 하나');
  const market = elements.researchMarket[3];
  assert.equal(market.length, 8, '0 값도 칩을 만든다');
  assert.deepStrictEqual(market[0], ['div', 'researchMarketItem', '', [
    ['span', '', 'VIX', []],
    ['strong', '', '0', []],
    ['span', 'researchMarketNote', '20거래일 0% · 1년 0%', []],
  ]], '0은 빈 값으로 취급하지 않는다');
  assert.deepStrictEqual(market[5], ['div', 'researchMarketItem', '', [
    ['span', '', '시가총액(근사)', []],
    ['strong', '', '0억 달러', []],
  ]]);
  assert.deepStrictEqual(market[6], ['div', 'researchMarketItem', '', [
    ['span', '', '공매도 잔고', []],
    ['strong', '', '0만주', []],
    ['span', 'researchMarketNote', '결제일  · 커버 0일', []],
  ]]);
  assert.deepStrictEqual(market[7], ['div', 'researchMarketItem', '', [
    ['span', '', '차트 판단(기술적)', []],
    ['strong', '', 'code · ', []],
  ]], 'as_of가 비면 기준 주석을 만들지 않는다');

  const zoneRows = elements.researchZoneBody[3];
  assert.deepStrictEqual(zoneRows[2], ['p', 'researchZoneLine', '', [
    ['strong', '', '현재 PSR ', []],
    ['#text', '-'],
  ]], 'PSR 현재값 null은 -');
  assert.deepStrictEqual(zoneRows[3], ['p', 'researchZoneLine', 'PSR 배수: 0배 $0', []]);
  assert.equal(zoneRows.length, 8, '무효화 0은 기존처럼 행을 만들지 않는다');
  assert.deepStrictEqual(zoneRows[7], ['p', 'hint', '', []], '한계가 없어도 빈 hint 행을 만든다');

  const scenarios = elements.researchScenariosBody[3];
  assert.deepStrictEqual(scenarios[0][3][0], ['h4', '', '기준 · ', []]);
  assert.deepStrictEqual(scenarios[0][3][2], ['p', '', 'undefined', []],
    '서사가 없으면 기존처럼 문자열 undefined를 표시한다');
  assert.deepStrictEqual(scenarios[0][3][3], ['p', '', '전달 경로: ', []]);
  assert.deepStrictEqual(scenarios[0][3][5], ['p', 'researchScenarioMultiple',
    '미래 적용 배수 NaN배 · 현재 비교 배수 0배', []]);
  assert.deepStrictEqual(scenarios[1][3][4], ['p', 'researchScenarioMultiple',
    '미래 적용 배수 0배 · 현재 비교 배수 0배', []]);
  assert.deepStrictEqual(scenarios[1][3][1], ['strong', 'researchScenarioPrice',
    '$12 · H 평가 가정 · 기준 주가 대비 -0.5%', []]);
  assert.deepStrictEqual(scenarios[1][3][6][3][1], ['p', '',
    '예상 연매출 $0 (가정) ·  · 근거 ', []]);
  assert.deepStrictEqual(scenarios[1][3][6][3][2], ['p', '',
    '예상 희석후 주식수 0주 (가정) · r · 근거 e', []]);
}

function assertJobs(snapshots) {
  const running = byLabel(snapshots, 'job-running');
  assert.deepStrictEqual(running.elements.researchJobSteps, ['div', '', '', [
    ['li', 'researchJobStep researchJobStep-done', '', [
      ['span', 'researchJobMark', '완료', []],
      ['#text', ' 공시·재무 수집'],
    ]],
    ['li', 'researchJobStep researchJobStep-running', '', [
      ['span', 'researchJobMark', '진행', []],
      ['#text', ' AI 분석·검증'],
    ]],
    ['li', 'researchJobStep researchJobStep-other', '', [
      ['span', 'researchJobMark', 'other', []],
      ['#text', ' '],
    ]],
  ]], '작업 단계 배지·텍스트 순서');
  assert.equal(running.elements.researchJob[0], 'div');
  const done = byLabel(snapshots, 'job-done');
  assert.deepStrictEqual(done.elements.researchJobSteps[3][0], ['li', 'researchJobStep researchJobStep-done', '', [
    ['span', 'researchJobMark', '완료', []],
    ['#text', ' 공시·재무 수집'],
  ]]);
  const failed = byLabel(snapshots, 'job-failed');
  assert.equal(failed.elements.researchJob[0], 'div');
}

function assertRoots(snapshots) {
  const three = byLabel(snapshots, 'roots-three');
  assert.deepStrictEqual(three.elements.researchRootChoice, ['div', '', '', [
    ['option', '', '/a', []],
    ['option', '', '/b', []],
    ['option', '', '/c', []],
  ]], '허용 경로 option 순서·문구');
  assert.deepStrictEqual(three.options, [
    {tag: 'option', text: '/a', value: '/a'},
    {tag: 'option', text: '/b', value: '/b'},
    {tag: 'option', text: '/c', value: '/c'},
  ], 'option value를 경로와 함께 보존한다');
  assert.equal(three.props.researchRootChoice.value, '/a');
  assert.equal(three.props.researchRoot.value, '/a');
  assert.deepStrictEqual(three.elements.researchPathHint, ['div', '', 
    '기업 폴더에서 현재 종목 폴더(예: 회사명-AAPL)를 자동으로 찾습니다.', []]);
  const empty = byLabel(snapshots, 'roots-empty');
  assert.deepStrictEqual(empty.elements.researchRootChoice, ['div', '', '', []]);
  assert.deepStrictEqual(empty.options, []);
  assert.equal(empty.props.researchRootChoice.hidden, true);
  const one = byLabel(snapshots, 'roots-one');
  assert.deepStrictEqual(one.elements.researchRootChoice, ['div', '', '', [
    ['option', '', '/only', []],
  ]]);
  assert.deepStrictEqual(one.options, [{tag: 'option', text: '/only', value: '/only'}]);
  assert.deepStrictEqual(one.elements.researchPathHint, ['div', '',
    '기업 폴더에서 현재 종목 폴더(예: 회사명-AAPL)를 자동으로 찾습니다.', []]);
}

function assertMisc(snapshots) {
  const noAnalysis = byLabel(snapshots, 'no-analysis');
  assert.equal(noAnalysis.elements.researchAnalysis[0], 'div');
  const notReady = byLabel(snapshots, 'scenarios-not-ready');
  assert.deepStrictEqual(notReady.elements.researchScenariosNote, ['div', '', '이유', []]);
  const noStore = byLabel(snapshots, 'no-store');
  assert.equal(noStore.elements.researchBody[0], 'div');
  const error = byLabel(snapshots, 'error');
  assert.equal(error.elements.researchStatus[2], '분석 서비스 오류: 서비스 오류');
}

async function main() {
  const probe = createPanel(PANEL);
  assert.deepStrictEqual(Object.keys(probe.panel).sort(), [
    'importFiles', 'importPath', 'load', 'loadRoots', 'render', 'renderJob',
    'startAnalysis', 'state', 'syncSymbol',
  ], '기존 공개 전역 표면을 유지한다');
  const current = await runSequence(PANEL);
  assertRich(current);
  assertEdge(current);
  assertJobs(current);
  assertRoots(current);
  assertMisc(current);

  const baseline = process.env.RESEARCH_PANEL_BASELINE;
  if (baseline) {
    assert(fs.existsSync(baseline), '기준 사본이 있어야 한다: ' + baseline);
    const before = await runSequence(baseline);
    assert.deepStrictEqual(current, before, '기준 사본과 DOM 출력이 같아야 한다');
    console.log('기준 사본 A/B 동일: ' + before.length + '개 스냅샷');
  } else {
    console.log('RESEARCH_PANEL_BASELINE 미지정: A/B는 생략하고 구조 검사만 수행');
  }
  console.log('AI 중장기 분석 패널 DOM 조립 회귀 검사 통과');
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
