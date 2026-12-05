// AI 중장기 분석 패널의 렌더링 계약과 화면 연결 검사 (가짜 DOM, 네트워크 없음)
const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const root = path.resolve(__dirname, '..');
const html = fs.readFileSync(path.join(root, 'results/dashboard/chart-first.html'), 'utf8');
const refresh = fs.readFileSync(path.join(root, 'results/dashboard/workspace-refresh.js'), 'utf8');

assert(html.includes('id="groupResearch"'), '분석 그룹이 있어야 한다');
assert(html.includes('id="researchPanel"'), '분석 패널이 있어야 한다');
assert(html.includes('id="researchMetrics"') && html.includes('id="researchPaths"'), '지표·경로 컨테이너가 있어야 한다');
assert(html.includes('src="research-panel.js"'), '패널 스크립트가 연결되어야 한다');
assert(refresh.includes("groups.splice(1, 0, $('groupResearch'))"), '상세 창으로 이동해야 한다');

function node(tag) {
  let text = '';
  return {
    tagName: tag, className: '', hidden: false, children: [], listeners: {},
    get textContent() { return text; },
    set textContent(value) { text = value; this.children = []; },
    append(...items) { this.children.push(...items); },
    addEventListener(event, listener) { this.listeners[event] = listener; },
  };
}

const elements = new Map();
for (const id of ['researchStatus', 'researchBody', 'researchAsOf', 'researchAnalysis', 'researchHeadline',
  'researchSummary', 'researchPaths', 'researchLimitsBox', 'researchLimits', 'researchMetrics',
  'researchSources', 'researchHint', 'researchLoad', 'groupResearch', 'researchMarket',
  'researchHistory', 'researchHistoryBody', 'researchRun', 'researchLoad', 'researchJob',
  'researchJobStatus', 'researchJobSteps', 'researchRunHint', 'researchRoot', 'researchRootChoice', 'researchImportPath', 'researchPathHint', 'researchForce', 'researchZone', 'researchZoneBody',
  'researchScenarios', 'researchScenariosBody', 'researchScenariosNote']) {
  elements.set(id, node('div'));
}

const document = {
  readyState: 'complete',
  getElementById: (id) => elements.get(id) || null,
  createElement: node,
  createTextNode: (text) => ({ textContent: text }),
  addEventListener() {},
  querySelector: () => null,
};

const sandbox = { document, console, setTimeout, clearTimeout,
  onSymbolChange(symbol) { sandbox.S.symbol = symbol; },
  fetch: () => Promise.reject(new Error('no network')) };
sandbox.__CF = {onSymbolChange: sandbox.onSymbolChange};
sandbox.window = sandbox;
sandbox.globalThis = sandbox;
vm.createContext(sandbox);
vm.runInContext(fs.readFileSync(path.join(root, 'results/dashboard/research-panel.js'), 'utf8'), sandbox);
const panel = sandbox.ResearchPanel;
assert(panel && typeof panel.render === 'function', 'ResearchPanel.render 공개');

const analysis = {
  headline: '매출 기반이 넓어짐',
  summary: '최근 12개월 매출과 현금흐름을 확인했습니다.',
  warnings: ['근거에 없는 수치 표현: 12%'],
  limitations: ['시장 기대 자료 없음'],
  verification: { ok: true },
  paths: [{
    claim: '매출 자료가 네 분기 연속 존재한다', verify_by: '2027-02-01',
    invalidation: '자료가 사라지면 무효', assumptions: ['예시 가정'],
    steps: [{ step: '공시 확인', status: 'confirmed', note: '' },
      { step: '현금흐름 확인', status: 'assumed', note: '' }],
  }],
};

panel.render({
  available: true, ticker: 'AAPL', as_of: '2026-11-14T00:00:00Z',
  coverage: { documents: 7, facts: 101, events: 15 },
  metrics: [{ id: 'revenue-ttm', label: '최근 4분기 매출', value: 478834000000, unit: 'USD' },
    { id: 'gross-margin-ttm', label: '매출총이익률', value: 48.79, unit: '%' }],
  filings: [{ form: '10-K', published_at: '2026-10-30T00:00:00Z' }],
  market: { vix: { date: '2026-11-13', close: 19.3, change_20d: 8.4, percentile_1y: 63 },
    short_interest: { settlement: '2026-10-30', shares: 144791472, days_to_cover: 3.36 },
    relative: { benchmark: 'SPY', sector_etf: 'XLK', excess: { 63: 9.2, 252: 16.29 },
      sector_excess: { 63: 21.86, 252: 22.02 } },
    valuation: { price: { date: '2026-11-13', close: 356.27 },
      metrics: [{ id: 'pe-ttm', label: '주가수익비율', value: 39.7, unit: 'ratio' },
        { id: 'fcf-yield-ttm', label: '잉여현금흐름 수익률', value: 2.63, unit: '%' },
        { id: 'market-cap', label: '시가총액(근사)', value: 5177380321484.68, unit: 'USD' }] } },
  limitations: [],
  chart: { available: true, ticker: 'AAPL', timeframe: 'D', as_of: '2026-11-14T00:00:00Z',
    verdict: { code: 'wait', label: '조건 대기', ruleVersion: 'entry-model-v1' }, note: '기술적 분석 · 펀더멘털 미반영' },
  analysis: { ...analysis, history: { run_count: 2, due_paths: [{ id: 'hyp-1', claim: '검증할 경로', verify_by: '2026-10-01' }],
    compare: { previous_run_id: 'run-old', current_run_id: 'run-new', new_event_count: 1,
      new_events: [{ headline: '10-Q 공시', published_at: '2026-10-30T00:00:00Z' }],
      metric_changes: [{ id: 'revenue-ttm', label: '최근 4분기 매출', unit: 'USD', previous: 400, current: 440, delta: 40 }] } } },
});
assert.equal(elements.get('researchBody').hidden, false, '자료가 있으면 본문을 연다');
assert(elements.get('researchHeadline').textContent.includes('매출 기반'));
assert(elements.get('researchMetrics').children.length === 2, '지표 두 개를 그린다');
assert(elements.get('researchMetrics').children[0].children[1].textContent.includes('4,788.3억'), '금액을 한국어 단위로 표시');
assert(elements.get('researchMetrics').children[1].children[1].textContent === '48.79%');
assert(elements.get('researchPaths').children.length === 1, '경로 하나를 그린다');
assert(elements.get('researchHint').textContent.includes('근거에 없는 수치 표현'), '수치 경고를 노출');
assert(elements.get('researchStatus').textContent.includes('공시 7건'));
assert.equal(elements.get('researchHistory').hidden, false, '이전 분석 비교를 표시');
assert(elements.get('researchHistoryBody').children.some((row) => row.textContent.includes('새 공시 1건')));
assert(elements.get('researchHistoryBody').children.some((row) => row.textContent.includes('검증 시점이 지난 경로')));
assert(elements.get('researchMarket').children.length === 8, 'VIX·공매도·상대 성과·가치·차트 칩을 그린다');
assert(elements.get('researchMarket').children.some((chip) => chip.children[0].textContent === '차트 판단(기술적)'), '차트 판단 칩');
assert(elements.get('researchMarket').children.some((chip) => chip.children[1].textContent === '5.18조 달러'), '시가총액 표기');
assert(elements.get('researchMarket').children.some((chip) => chip.children[1].textContent === '+9.2%p'), 'S&P 대비 칩 값');

panel.render({
  available: true, ticker: 'AAPL', as_of: '2026-11-14T00:00:00Z',
  coverage: { documents: 7, facts: 101, events: 15 }, metrics: [], filings: [], analysis: null,
});
assert(elements.get('researchAnalysis').hidden, '분석이 없으면 분석 영역을 숨긴다');
assert(elements.get('researchHint').textContent.includes('저장된 AI 분석이 없습니다'));

panel.render({ available: false, reason: 'no-store' });
assert.equal(elements.get('researchBody').hidden, true);
assert(elements.get('researchStatus').textContent.includes('수집'));

console.log('AI 중장기 분석 패널 렌더링·연결 검사 통과');

async function networkChecks() {
  const summary = {
    contract: 'momentum-v1', available: true, ticker: 'AAPL', as_of: '2026-11-14T00:00:00Z',
    coverage: { documents: 7, facts: 101, events: 15, excerpts: 34 }, metrics: [], filings: [], analysis: null,
  };
  sandbox.S = {symbol: 'AAPL', tf: 'D'};
  sandbox.curSym = () => 'AAPL';
  panel.state.loading = false;
  let calls = [];
  sandbox.fetch = (url) => {
    calls.push(String(url));
    return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(summary) });
  };
  await panel.load();
  assert(calls[0].includes('8765'), '서비스 주소를 먼저 호출한다');
  assert.equal(panel.state.source, 'service');
  assert(elements.get('researchStatus').textContent.includes('분석 서비스'));

  calls = [];
  panel.state.data = null;
  sandbox.fetch = (url) => {
    calls.push(String(url));
    if (String(url).includes('8765')) return Promise.reject(new Error('down'));
    return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(summary) });
  };
  await panel.load();
  assert(calls.length >= 2 && calls[1].includes('/api/research'), '실패하면 내장 경로로 대체한다');
  assert.equal(panel.state.source, 'builtin');
  assert(elements.get('researchStatus').textContent.includes('내장 경로'));

  sandbox.fetch = () => Promise.reject(new Error('down'));
  await panel.load();
  assert(elements.get('researchStatus').textContent.includes('분석 도구가 꺼져'));
}

async function importCheck() {
  sandbox.S = {symbol: 'AAPL', tf: 'D'};
  const pathCalls = [];
  elements.get('researchRoot').value = '/media/Companies';
  sandbox.fetch = (url, opts) => {
    const target = String(url);
    pathCalls.push({url: target, opts: opts || {}});
    if (target.includes('/import-path') || target.includes('/import-roots')) {
      return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve({
        contract: 'momentum-v1', imported: {folder: '/media/Companies/Acme-ACME', documents: 4, excerpts: 9},
        ticker: 'AAPL' }) });
    }
    return new Promise(() => {});  // 새로고침 요청은 대기시켜 상태 문구를 유지한다.
  };
  const pathOk = await panel.importPath();
  assert.equal(pathOk, true, '경로 가져오기 성공');
  const pathBody = JSON.parse(pathCalls[0].opts.body);
  assert.equal(pathBody.code, 'AAPL');
  assert.equal(pathBody.root, '/media/Companies');
}

panel.renderJob({ ticker: 'AAPL', id: 'job-1', status: 'running', steps: [
  { id: 'filings', label: '공시·재무 수집', status: 'done' },
  { id: 'analysis', label: 'AI 분석·검증', status: 'running' }] });
assert.equal(elements.get('researchJob').hidden, false);
assert(elements.get('researchJobStatus').textContent.includes('분석 중'));
assert.equal(elements.get('researchJobSteps').children.length, 2);
assert.equal(elements.get('researchRun').disabled, true, '실행 중에는 버튼을 잠근다');

panel.renderJob({ ticker: 'AAPL', id: 'job-1', status: 'done', runId: 'run-1', steps: [
  { id: 'filings', label: '공시·재무 수집', status: 'done' },
  { id: 'analysis', label: 'AI 분석·검증', status: 'done' }] });
assert(elements.get('researchJobStatus').textContent.includes('분석 완료'));

panel.renderJob({ ticker: 'AAPL', id: 'job-2', status: 'failed', error: 'ProviderError: codex-not-installed',
  steps: [{ id: 'analysis', label: 'AI 분석·검증', status: 'failed' }] });
assert(elements.get('researchJobStatus').textContent.includes('Codex CLI를 찾지 못했습니다'));
assert.equal(elements.get('researchRun').disabled, false);

const response = (data, status = 200) => ({ok: status >= 200 && status < 300, status,
  json: () => Promise.resolve(data)});
function savedSummary(ticker, headline = ticker + ' 저장 분석') {
  return {contract: 'momentum-v1', available: true, ticker, as_of: '2026-11-14T00:00:00Z',
    coverage: {documents: 2, facts: 3, events: 4}, metrics: [], filings: [],
    analysis: {...analysis, headline}};
}
function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return {promise, resolve, reject};
}
const flush = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };

async function initialReadCheck() {
  const initialCalls = [];
  const initial = {document, console, setTimeout, clearTimeout, S: {symbol: 'INITIAL'},
    fetch(url, opts) {
      initialCalls.push({url: String(url), opts});
      return Promise.resolve(response(String(url).includes('/analysis-jobs')
        ? {ticker: 'INITIAL', job: null} : savedSummary('INITIAL')));
    }};
  initial.window = initial; initial.globalThis = initial;
  vm.createContext(initial);
  vm.runInContext(fs.readFileSync(path.join(root, 'results/dashboard/research-panel.js'), 'utf8'), initial);
  await initial.ResearchPanel.state.promise;
  assert(initialCalls.some(call => call.url.includes('/summary?code=INITIAL')), '최초 화면에서도 저장 분석을 자동으로 읽는다');
  assert.equal(initial.__researchSummary.ticker, 'INITIAL');
  assert(initialCalls.every(call => !call.opts || call.opts.method === 'GET'), '최초 자동 읽기에서도 새 분석을 실행하지 않는다');
  console.log('최초 화면 저장 분석 자동 읽기 검사 통과');
}

async function symbolChecks() {
  const calls = [];
  sandbox.fetch = (url, opts) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    calls.push({url: target, opts});
    return Promise.resolve(response(target.includes('/analysis-jobs')
      ? {contract: 'momentum-v1', ticker, job: null} : savedSummary(ticker)));
  };
  sandbox.onSymbolChange('VOYG');
  await panel.state.promise;
  assert.equal(panel.state.data.ticker, 'VOYG', '종목 선택만으로 저장 분석을 읽는다');
  assert.equal(sandbox.__researchSummary.ticker, 'VOYG');
  assert(!calls.some(call => call.opts && call.opts.method === 'POST'), '자동 읽기는 분석을 새로 실행하지 않는다');

  sandbox.__CF.onSymbolChange('MRLN');
  assert.equal(panel.state.data, null, '새 종목 조회 전에 이전 본문을 비운다');
  assert.equal(sandbox.__researchSummary, null, '이전 종목 총괄 요약을 즉시 제거한다');
  assert.equal(elements.get('researchBody').hidden, true);
  assert.equal(elements.get('researchJob').hidden, true, '이전 종목 작업 표시를 비운다');
  assert.equal(elements.get('researchJobStatus').textContent, '');
  assert.equal(elements.get('researchAsOf').textContent, '');
  await panel.state.promise;
  assert.equal(panel.state.data.ticker, 'MRLN', '시험 제어용 전환도 같은 훅을 거친다');

  sandbox.fetch = () => Promise.reject(new Error('down'));
  sandbox.onSymbolChange('VOYG');
  assert.equal(panel.state.data.ticker, 'VOYG', '되돌아오면 해당 종목 캐시를 즉시 복원한다');
  assert.equal(sandbox.__researchSummary.ticker, 'VOYG');
  await panel.state.promise;
  assert.equal(panel.state.data.ticker, 'VOYG', '연결 실패에도 같은 종목 정상 캐시를 보존한다');
  assert(elements.get('researchStatus').textContent.includes('저장 자료 표시 중'));

  sandbox.onSymbolChange('NO-CACHE');
  await panel.state.promise;
  assert.equal(panel.state.data, null, '새 종목 실패에 다른 종목 캐시를 표시하지 않는다');
  assert.equal(sandbox.__researchSummary, null);
  assert.equal(elements.get('researchBody').hidden, true);

  const old = deferred(), next = deferred();
  sandbox.fetch = (url) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    if (target.includes('/analysis-jobs')) return Promise.resolve(response({ticker, job: null}));
    return ticker === 'SLOW' ? old.promise : next.promise;
  };
  sandbox.onSymbolChange('SLOW');
  const oldRequest = panel.state.promise;
  sandbox.onSymbolChange('FAST');
  const newRequest = panel.state.promise;
  assert.equal(panel.state.symbol, 'FAST');
  old.resolve(response(savedSummary('SLOW')));
  await oldRequest;
  assert.equal(panel.state.loading, true, '이전 요청 finally가 새 종목 로딩 상태를 해제하지 않는다');
  assert.equal(panel.state.data, null, '늦은 이전 응답을 표시하지 않는다');
  next.resolve(response(savedSummary('FAST')));
  await newRequest;
  assert.equal(sandbox.__researchSummary.ticker, 'FAST');

  const olderSameSymbol = deferred();
  sandbox.fetch = (url) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    if (target.includes('/analysis-jobs')) return Promise.resolve(response({ticker, job: null}));
    return ticker === 'ABA' ? olderSameSymbol.promise : Promise.resolve(response(savedSummary(ticker)));
  };
  sandbox.onSymbolChange('ABA');
  const staleABA = panel.state.promise;
  sandbox.onSymbolChange('MIDDLE');
  await panel.state.promise;
  sandbox.fetch = (url) => {
    const ticker = new URL(String(url), 'http://local').searchParams.get('code');
    return Promise.resolve(response(String(url).includes('/analysis-jobs') ? {ticker, job: null}
      : savedSummary(ticker, '새 분석')));
  };
  sandbox.onSymbolChange('ABA');
  await panel.state.promise;
  olderSameSymbol.resolve(response(savedSummary('ABA', '오래된 분석')));
  await staleABA;
  assert.equal(sandbox.__researchSummary.headline, '새 분석', 'A→B→A에서도 이전 A 요청을 거부한다');

  let fallbackCalls = 0;
  sandbox.fetch = (url) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    if (target.includes('/analysis-jobs')) return Promise.resolve(response({ticker, job: null}));
    if (target.includes('8765')) return Promise.resolve(response(savedSummary('WRONG')));
    fallbackCalls++;
    const builtin = savedSummary(ticker); delete builtin.contract;
    return Promise.resolve(response(builtin));
  };
  sandbox.onSymbolChange('BUILTIN');
  await panel.state.promise;
  assert.equal(fallbackCalls, 1, '서비스의 타종목 응답은 내장 경로로 대체한다');
  assert.equal(panel.state.data.ticker, 'BUILTIN');
  assert.equal(panel.state.source, 'builtin', '내장 경로는 contract 없이 종목으로 검증한다');

  sandbox.fetch = () => Promise.resolve(response(savedSummary('WRONG')));
  sandbox.onSymbolChange('MISMATCH');
  await panel.state.promise;
  assert.equal(panel.state.data, null, '내장 경로의 타종목 응답도 거부한다');
  assert.equal(sandbox.__researchSummary, null);
  assert.equal(panel.state.cache.MISMATCH, undefined, '잘못된 응답은 캐시에 저장하지 않는다');

  sandbox.fetch = () => Promise.resolve(response(savedSummary('HTTP-ERROR'), 500));
  sandbox.onSymbolChange('HTTP-ERROR');
  await panel.state.promise;
  assert.equal(panel.state.data, null, '정상 형태여도 HTTP 실패 응답은 표시하지 않는다');

  sandbox.S.symbol = 'BUILTIN';
  sandbox.fetch = () => Promise.resolve(response({contract: 'momentum-v1', ticker: 'BUILTIN',
    available: false, reason: 'no-evidence'}));
  await panel.load();
  assert.equal(panel.state.data.ticker, 'BUILTIN', '자료 없음 응답에서도 같은 종목 정상 캐시를 보존한다');
  panel.render({...savedSummary('BUILTIN'), analysis: null});
  assert.equal(sandbox.__researchSummary, null, '새 응답에 분석이 없으면 총괄 요약도 제거한다');
  panel.render(savedSummary('WRONG'));
  assert.equal(panel.state.data.ticker, 'BUILTIN', '직접 렌더에도 타종목 혼입을 막는다');
  console.log('종목별 자동 읽기·캐시·응답 경합·반환 종목 검증 통과');
}

async function jobRaceChecks() {
  const start = deferred();
  let startBody;
  elements.get('researchForce').checked = true;
  sandbox.fetch = (url, opts) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    if (target.endsWith('/analyze')) { startBody = JSON.parse(opts.body); return start.promise; }
    if (target.includes('/analysis-jobs')) return Promise.resolve(response({ticker, job: null}));
    return Promise.resolve(response(savedSummary(ticker)));
  };
  sandbox.onSymbolChange('START-OLD');
  await panel.state.promise;
  const starting = panel.startAnalysis();
  assert.equal(startBody.force, true, '재수집 선택을 분석 실행에 전달한다');
  sandbox.onSymbolChange('JOB-NEW');
  await panel.state.promise;
  start.resolve(response({ticker: 'START-OLD', jobId: 'old-job'}));
  await starting;
  assert.equal(panel.state.jobId, null, '이전 종목 시작 응답이 새 종목 작업을 붙잡지 않는다');
  assert.equal(elements.get('researchRun').disabled, false);

  const poll = deferred();
  let pollCalls = 0;
  sandbox.fetch = (url) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    if (target.includes('/analysis-jobs')) return Promise.resolve(response({ticker,
      job: ticker === 'POLL-OLD' ? {ticker, id: 'poll-old', status: 'running', steps: []} : null}));
    if (target.includes('/analysis-job?')) { pollCalls++; return poll.promise; }
    if (ticker === 'POLL-OLD') return Promise.reject(new Error('summary-down'));
    return Promise.resolve(response(savedSummary(ticker)));
  };
  sandbox.onSymbolChange('POLL-OLD');
  await panel.state.promise;
  await flush();
  assert.equal(pollCalls, 1, '종목의 진행 작업을 자동 복구한다');
  assert.equal(elements.get('researchJob').hidden, false, '요약 조회 실패와 무관하게 같은 종목 진행 작업을 보존한다');
  assert.equal(elements.get('researchRun').disabled, true);
  sandbox.onSymbolChange('POLL-NEW');
  await panel.state.promise;
  poll.resolve(response({ticker: 'POLL-OLD', id: 'poll-old', status: 'done', steps: []}));
  await flush();
  assert.equal(panel.state.data.ticker, 'POLL-NEW');
  assert.equal(elements.get('researchJob').hidden, true, '이전 종목 완료 상태를 새 종목에 그리지 않는다');
  assert.equal(panel.state.jobId, null);
  assert.equal(panel.state.jobTimer, null, '이전 작업이 다음 조회 타이머를 남기지 않는다');

  const imported = deferred();
  sandbox.fetch = (url) => {
    const target = String(url), ticker = new URL(target, 'http://local').searchParams.get('code');
    if (target.endsWith('/import-path')) return imported.promise;
    return Promise.resolve(response(target.includes('/analysis-jobs') ? {ticker, job: null} : savedSummary(ticker)));
  };
  const importing = panel.importPath();
  sandbox.onSymbolChange('IMPORT-NEW');
  await panel.state.promise;
  const expectedStatus = elements.get('researchStatus').textContent;
  imported.resolve(response({ticker: 'POLL-NEW', imported: {folder: 'old', documents: 1, excerpts: 1}}));
  assert.equal(await importing, false);
  assert.equal(elements.get('researchStatus').textContent, expectedStatus, '늦은 가져오기 결과도 새 종목 문구를 바꾸지 않는다');
  console.log('작업 복구·시작·완료·가져오기 응답 격리 검사 통과');
}

importCheck().then(() => {
  console.log('개인 자료 폴더 전송 검사 통과');
  return networkChecks();
}).then(() => {
  console.log('AI 중장기 분석 패널 서비스·내장 대체 검사 통과');
  return initialReadCheck();
}).then(symbolChecks).then(jobRaceChecks).catch((error) => {
  console.error(error);
  process.exit(1);
});
