/* AI 중장기 분석 패널. 읽기 전용 요약만 표시하며 차트·판단 자료를 바꾸지 않는다. */
(function (root) {
  'use strict';
  var STATE = {loading: false, symbol: null, data: null, source: null,
               cache: Object.create(null), jobs: Object.create(null), epoch: 0, request: 0};
  var SERVICE = String(root.CHART_RESEARCH_URL || 'http://127.0.0.1:8765').replace(/\/+$/, '');
  var OFFLINE = '분석 도구가 꺼져 있습니다. 터미널에서 python3 scripts/research_service.py --port 8765 를 실행하세요.';

  /* 반복되는 텍스트 요소 조립과 목록 채우기만 맡는다. 데이터·상태에는 관여하지 않는다. */
  function el(tag, className, text) {
    var node = document.createElement(tag);
    if (className) node.className = className;
    /* 세 번째 인자를 넘겼을 때만 textContent를 설정해 undefined도 기존처럼 보존한다. */
    if (arguments.length > 2) node.textContent = text;
    return node;
  }

  function add(parent, tag, className, text) {
    var node = el(tag, className, text);
    parent.append(node);
    return node;
  }

  function appendText(parent, text) {
    parent.append(document.createTextNode(text));
  }

  function renderList(parent, items, build) {
    parent.textContent = '';
    (items || []).forEach(function (item, index) {
      var node = build(item, index);
      if (node) parent.append(node);
    });
  }

  function $(id) { return document.getElementById(id); }

  function symbolKey(value) { return String(value || '').trim().toUpperCase(); }

  function selectedSymbol() {
    if (typeof S !== 'undefined' && S.symbol) return symbolKey(S.symbol);
    if (typeof root.curSym === 'function') {
      var current = root.curSym();
      return symbolKey(current && typeof current === 'object' ? current.symbol : current);
    }
    return '';
  }

  function isCurrent(symbol, epoch) {
    return STATE.symbol === symbol && STATE.epoch === epoch && selectedSymbol() === symbol;
  }

  function refreshVerdict() {
    try {
      if (typeof root.VerdictPanel === 'object' && typeof root.currentObs === 'function') {
        root.VerdictPanel.render(root.currentObs());
      }
    } catch (e) { /* 총괄 표시 실패는 패널을 막지 않는다 */ }
  }

  function clearView() {
    root.__researchSummary = null;
    ['researchAsOf', 'researchHeadline', 'researchSummary', 'researchPaths', 'researchMetrics',
      'researchLimits', 'researchSources', 'researchHint', 'researchMarket', 'researchZoneBody',
      'researchHistoryBody', 'researchJobStatus', 'researchJobSteps', 'researchScenariosBody',
      'researchScenariosNote'].forEach(function (id) {
      var node = $(id); if (node) node.textContent = '';
    });
    ['researchBody', 'researchAnalysis', 'researchMarket', 'researchZone', 'researchHistory',
      'researchJob', 'researchScenarios'].forEach(function (id) {
      var node = $(id); if (node) node.hidden = true;
    });
    var run = $('researchRun'); if (run) run.disabled = false;
  }

  function activateSymbol(symbol) {
    if (STATE.symbol === symbol) return false;
    if (STATE.jobTimer) clearTimeout(STATE.jobTimer);
    STATE.epoch++;
    STATE.request++;
    STATE.jobRequest = (STATE.jobRequest || 0) + 1;
    STATE.symbol = symbol;
    STATE.data = null;
    STATE.source = null;
    STATE.loading = false;
    STATE.promise = null;
    STATE.jobId = null;
    STATE.jobTimer = null;
    STATE.starting = false;
    clearView();
    statusText(symbol ? symbol + ' 저장 자료를 확인하는 중이에요.' : '차트 종목을 먼저 선택하세요.');
    return true;
  }

  function showCached(symbol) {
    var cached = STATE.cache[symbol];
    if (cached && selectedSymbol() === symbol) {
      STATE.source = cached.source;
      render(cached.data);
    }
    var job = STATE.jobs[symbol];
    if (job) renderJob(job);
  }

  function validSummary(result, symbol, service) {
    var data = result.data;
    if (!result.ok || !data || data.error || symbolKey(data.ticker) !== symbol ||
        (service && data.contract !== 'momentum-v1') || typeof data.available !== 'boolean') {
      throw new Error('summary-invalid');
    }
    if (data.available && (!data.coverage || !Array.isArray(data.metrics))) throw new Error('summary-invalid');
    if (data.chart && data.chart.available && symbolKey(data.chart.ticker) !== symbol) throw new Error('chart-ticker-invalid');
    return data;
  }

  function validJob(result, symbol, jobId) {
    var data = result.data;
    var job = data && data.job ? data.job : data;
    if (!result.ok || !data || symbolKey(data.ticker) !== symbol || !job ||
        symbolKey(job.ticker) !== symbol || !job.id || (jobId && job.id !== jobId) ||
        ['running', 'done', 'failed'].indexOf(job.status) < 0) throw new Error('job-invalid');
    return job;
  }

  function fmtValue(item) {
    var value = item.value;
    if (typeof value !== 'number' || !isFinite(value)) return '-';
    if (item.unit === '%') return value.toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '%';
    if (item.unit === 'USD/shares') return '$' + value.toLocaleString('ko-KR', {maximumFractionDigits: 2});
    if (item.unit === 'USD') {
      var abs = Math.abs(value);
      if (abs >= 1e12) return (value / 1e12).toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '조 달러';
      if (abs >= 1e8) return (value / 1e8).toLocaleString('ko-KR', {maximumFractionDigits: 1}) + '억 달러';
      return '$' + Math.round(value).toLocaleString('ko-KR');
    }
    return value.toLocaleString('ko-KR', {maximumFractionDigits: 2}) + ' ' + (item.unit || '');
  }

  function fmtTime(iso) {
    if (!iso || typeof iso !== 'string') return '';
    var match = iso.match(/^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})/);
    return match ? match[1] + ' ' + match[2] + ' UTC' : iso;
  }

  function statusText(text) {
    var node = $('researchStatus');
    if (node) node.textContent = text;
  }

  function renderMetrics(metrics) {
    var box = $('researchMetrics');
    if (!box) return;
    if (!metrics || !metrics.length) {
      box.textContent = '계산할 수 있는 지표가 아직 없습니다.';
      return;
    }
    renderList(box, metrics, function (item) {
      var cell = el('div', 'researchMetric');
      cell.append(el('span', 'researchMetricLabel', item.label), el('strong', null, fmtValue(item)));
      return cell;
    });
  }

  function renderMarket(market) {
    var box = $('researchMarket');
    if (!box) return;
    box.textContent = '';
    if (!market || (!market.vix && !market.short_interest)) { box.hidden = true; return; }
    function chip(label, value, note) {
      var item = el('div', 'researchMarketItem');
      item.append(el('span', null, label), el('strong', null, value));
      if (note) item.append(el('span', 'researchMarketNote', note));
      box.append(item);
    }
    if (market.vix) {
      var vixNote = [];
      if (market.vix.change_20d !== null && market.vix.change_20d !== undefined) {
        vixNote.push('20거래일 ' + (market.vix.change_20d > 0 ? '+' : '') + market.vix.change_20d + '%');
      }
      if (market.vix.percentile_1y !== null && market.vix.percentile_1y !== undefined) {
        vixNote.push('1년 ' + market.vix.percentile_1y + '%');
      }
      chip('VIX', String(market.vix.close), vixNote.join(' · '));
    }
    function signed(value) {
      return (value > 0 ? '+' : '') + value.toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '%p';
    }
    if (market.relative && market.relative.excess && market.relative.excess['63'] !== undefined) {
      var yearExcess = market.relative.excess['252'];
      chip('S&P 대비 3개월', signed(market.relative.excess['63']),
        yearExcess === undefined ? '' : '12개월 ' + signed(yearExcess));
    }
    if (market.relative && market.relative.sector_excess && market.relative.sector_excess['63'] !== undefined) {
      var sectorYear = market.relative.sector_excess['252'];
      chip('업종(' + (market.relative.sector_etf || 'ETF') + ') 대비 3개월',
        signed(market.relative.sector_excess['63']),
        sectorYear === undefined ? '' : '12개월 ' + signed(sectorYear));
    }
    if (market.valuation && market.valuation.metrics) {
      var byId = {};
      market.valuation.metrics.forEach(function (item) { byId[item.id] = item; });
      if (byId['pe-ttm']) chip('주가수익비율', byId['pe-ttm'].value + '배', '최근 12개월');
      if (byId['fcf-yield-ttm']) chip('잉여현금흐름 수익률', byId['fcf-yield-ttm'].value + '%', '최근 12개월');
      if (byId['market-cap']) {
        var cap = byId['market-cap'].value;
        var capText = cap >= 1e12 ? (cap / 1e12).toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '조 달러'
          : (cap / 1e8).toLocaleString('ko-KR', {maximumFractionDigits: 1}) + '억 달러';
        chip('시가총액(근사)', capText, '');
      }
    }
    if (market.short_interest) {
      var shares = market.short_interest.shares;
      var text = shares >= 1e8 ? (shares / 1e8).toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '억주'
        : (shares / 1e4).toLocaleString('ko-KR', {maximumFractionDigits: 1}) + '만주';
      var note = ['결제일 ' + market.short_interest.settlement];
      if (market.short_interest.days_to_cover !== null && market.short_interest.days_to_cover !== undefined) {
        note.push('커버 ' + market.short_interest.days_to_cover + '일');
      }
      chip('공매도 잔고', text, note.join(' · '));
    }
    box.hidden = false;
  }

  function renderPaths(paths) {
    var box = $('researchPaths');
    if (!box) return;
    renderList(box, paths, function (path, index) {
      var card = el('article', 'researchPath');
      card.append(el('h4', null, (index + 1) + '. ' + path.claim));
      var list = el('ul');
      renderList(list, path.steps, function (step) {
        var label = {confirmed: '확인', assumed: '가정', missing: '자료 없음', contradicted: '반대'}[step.status] || step.status;
        var li = el('li');
        li.append(el('span', 'researchStep researchStep-' + step.status, label));
        appendText(li, ' ' + step.step);
        return li;
      });
      card.append(list);
      if (path.assumptions && path.assumptions.length) {
        card.append(el('p', 'hint', '가정: ' + path.assumptions.join(' · ')));
      }
      card.append(el('p', 'hint', '확인 기한 ' + path.verify_by + ' · 무효화: ' + path.invalidation));
      return card;
    });
  }

  function metricText(value, unit) {
    if (unit === '%') return value.toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '%';
    if (unit === 'USD') return fmtValue({value: value, unit: 'USD'});
    return value.toLocaleString('ko-KR', {maximumFractionDigits: 2}) + (unit ? ' ' + unit : '');
  }

  var STEP_MARK = {pending: '대기', running: '진행', done: '완료', failed: '실패'};

  function renderJob(job) {
    if (job && selectedSymbol() && symbolKey(job.ticker) !== selectedSymbol()) return;
    var box = $('researchJob');
    var status = $('researchJobStatus');
    var list = $('researchJobSteps');
    if (!box || !status || !list) return;
    if (!job) { box.hidden = true; return; }
    box.hidden = false;
    renderList(list, job.steps, function (step) {
      var item = el('li', 'researchJobStep researchJobStep-' + step.status);
      item.append(el('span', 'researchJobMark', STEP_MARK[step.status] || step.status));
      appendText(item, ' ' + step.label);
      return item;
    });
    var running = job.status === 'running';
    if (job.status === 'failed') {
      var message = job.error || '알 수 없는 오류';
      if (message.indexOf('codex-not-installed') >= 0 || message.indexOf('codex-command-missing') >= 0) {
        message = 'Codex CLI를 찾지 못했습니다. 터미널에서 codex --version으로 확인하거나 CHART_CODEX_COMMAND에 실행 파일 경로를 지정하세요.';
      }
      status.textContent = '분석 실패: ' + message;
    } else if (running) {
      var active = (job.steps || []).find(function (step) { return step.status === 'running'; });
      status.textContent = '분석 중' + (active ? ' · ' + active.label : '') + ' …';
    } else {
      status.textContent = '분석 완료' + (job.runId ? ' · ' + job.runId : '');
    }
    var run = $('researchRun');
    if (run) run.disabled = running;
  }

  function pollJob(jobId, symbol, epoch) {
    if (!jobId || !isCurrent(symbol, epoch)) return;
    if (STATE.jobTimer) clearTimeout(STATE.jobTimer);
    STATE.jobId = jobId;
    var request = STATE.jobRequest = (STATE.jobRequest || 0) + 1;
    function active() { return isCurrent(symbol, epoch) && STATE.jobRequest === request; }
    var tick = function () {
      if (!active()) return;
      readJson(SERVICE + '/analysis-job?id=' + encodeURIComponent(jobId), 4000)
        .then(function (result) {
          if (!active()) return;
          var job = validJob(result, symbol, jobId);
          STATE.jobs[symbol] = job;
          renderJob(job);
          if (job.status === 'running') {
            STATE.jobTimer = setTimeout(tick, 2000);
          } else {
            STATE.jobId = null;
            if (job.status === 'done') load();
          }
        })
        .catch(function () {
          if (!active()) return;
          STATE.jobId = null;
          statusText('분석 상태를 확인하지 못했습니다. 잠시 후 새로고침하세요.');
          var run = $('researchRun'); if (run) run.disabled = false;
        });
    };
    tick();
  }

  function readFileText(file) {
    if (file && typeof file.text === 'function') return file.text();
    return new Promise(function (resolve, reject) {
      var reader = new FileReader();
      reader.onload = function () { resolve(String(reader.result || '')); };
      reader.onerror = function () { reject(reader.error || new Error('read-failed')); };
      reader.readAsText(file);
    });
  }

  function importFiles(list) {
    var symbol = selectedSymbol();
    if (!symbol) { statusText('차트 종목을 먼저 선택하세요.'); return Promise.resolve(false); }
    activateSymbol(symbol);
    var epoch = STATE.epoch;
    var files = Array.prototype.slice.call(list || []).filter(Boolean);
    if (!files.length) return Promise.resolve(false);
    if (files.length > 100) { statusText('한 번에 100개까지만 불러올 수 있습니다.'); return Promise.resolve(false); }
    statusText('개인 자료를 읽는 중이에요.');
    return Promise.all(files.map(function (file) {
      return readFileText(file).then(function (text) {
        return {
          name: file.name,
          path: file.webkitRelativePath || file.name,
          modified: file.lastModified || null,
          text: text
        };
      });
    })).then(function (payload) {
      return readJson(SERVICE + '/import', 20000, {
        method: 'POST', body: JSON.stringify({code: symbol, files: payload})
      });
    }).then(function (result) {
      var data = result.data || {};
      if (!isCurrent(symbol, epoch)) return false;
      if (!result.ok || !data.imported || symbolKey(data.ticker) !== symbol) throw new Error(data.message || data.error || ('HTTP ' + result.status));
      var imported = data.imported;
      statusText('개인 자료 ' + imported.documents + '건 · 문단 ' + imported.excerpts + '개를 불러왔습니다.');
      load();
      return true;
    }).catch(function (error) {
      if (!isCurrent(symbol, epoch)) return false;
      statusText('개인 자료를 불러오지 못했습니다: ' + (error && error.message ? error.message : '서비스 연결 실패'));
      return false;
    });
  }

  function loadRoots() {
    var input = $('researchRoot');
    var hint = $('researchPathHint');
    if (!input || !hint) return Promise.resolve();
    if (STATE.rootsLoaded) return Promise.resolve();
    STATE.rootsLoaded = true;
    return readJson(SERVICE + '/import-roots', 2500).then(function (result) {
      var roots = (result.data && result.data.roots) || [];
      var choice = $('researchRootChoice');
      if (choice) {
        renderList(choice, roots, function (root) {
          var option = el('option', null, root);
          option.value = root;
          return option;
        });
        choice.hidden = roots.length < 2;
        if (roots.length) {
          choice.value = roots[0];
          choice.onchange = function () { input.value = choice.value; };
        }
      }
      if (roots.length) {
        if (!input.value) input.value = roots[0];
        hint.textContent = '기업 폴더에서 현재 종목 폴더(예: 회사명-' +
          ((typeof S !== 'undefined' && S.symbol) || 'TICKER') + ')를 자동으로 찾습니다.';
      } else {
        hint.textContent = '기업 폴더 경로가 설정되지 않았습니다. tools/configure-import-roots.py로 허용 경로를 먼저 등록하세요.';
      }
    }).catch(function () {
      hint.textContent = '분석 서비스에 연결할 수 없어 경로 가져오기를 사용할 수 없습니다.';
    });
  }

  function importPath() {
    var symbol = selectedSymbol();
    if (!symbol) { statusText('차트 종목을 먼저 선택하세요.'); return; }
    activateSymbol(symbol);
    var epoch = STATE.epoch;
    var input = $('researchRoot');
    statusText('기업 폴더를 확인하는 중이에요.');
    return readJson(SERVICE + '/import-path', 60000, {
      method: 'POST',
      body: JSON.stringify({code: symbol, root: input ? input.value.trim() : ''})
    }).then(function (result) {
      var data = result.data || {};
      if (!isCurrent(symbol, epoch)) return false;
      if (!result.ok || !data.imported || symbolKey(data.ticker) !== symbol) {
        throw new Error(data.message || data.error || ('HTTP ' + result.status));
      }
      var imported = data.imported;
      statusText('기업 폴더 ' + imported.folder + '에서 문서 ' + imported.documents +
        '건 · 문단 ' + imported.excerpts + '개를 불러왔습니다.');
      load();
      return true;
    }).catch(function (error) {
      if (!isCurrent(symbol, epoch)) return false;
      statusText('기업 폴더를 불러오지 못했습니다: ' +
        (error && error.message ? error.message : '서비스 연결 실패'));
      return false;
    });
  }

  function startAnalysis() {
    var symbol = selectedSymbol();
    if (!symbol) { statusText('차트 종목을 먼저 선택하세요.'); return; }
    activateSymbol(symbol);
    if (STATE.jobId || STATE.starting) return;
    var epoch = STATE.epoch;
    STATE.starting = true;
    STATE.jobRequest = (STATE.jobRequest || 0) + 1;
    var run = $('researchRun');
    if (run) run.disabled = true;
    statusText('분석을 시작하는 중이에요.');
    return readJson(SERVICE + '/analyze', 5000, {method: 'POST',
      body: JSON.stringify({code: symbol, force: !!($('researchForce') && $('researchForce').checked)})})
      .then(function (result) {
        if (!isCurrent(symbol, epoch)) return;
        var data = result.data || {};
        if (symbolKey(data.ticker) !== symbol || !data.jobId || (!result.ok && result.status !== 409)) {
          throw new Error(data.message || data.error || ('HTTP ' + result.status));
        }
        if (data.job) STATE.jobs[symbol] = validJob(result, symbol, data.jobId);
        pollJob(data.jobId, symbol, epoch);
      })
      .catch(function (error) {
        if (!isCurrent(symbol, epoch)) return;
        if (run) run.disabled = false;
        statusText('분석을 시작하지 못했습니다: ' + (error && error.message ? error.message : '서비스 연결 실패'));
      }).finally(function () { if (isCurrent(symbol, epoch)) STATE.starting = false; });
  }

  function resumeJob() {
    var symbol = selectedSymbol(), epoch = STATE.epoch;
    if (!symbol || STATE.jobId || STATE.starting) return Promise.resolve();
    var request = STATE.jobRequest = (STATE.jobRequest || 0) + 1;
    return readJson(SERVICE + '/analysis-jobs?code=' + encodeURIComponent(symbol), 2500)
      .then(function (result) {
        if (!isCurrent(symbol, epoch) || STATE.jobRequest !== request) return;
        if (!result.ok || !result.data || symbolKey(result.data.ticker) !== symbol) throw new Error('job-invalid');
        if (!result.data.job) {
          delete STATE.jobs[symbol];
          renderJob(null);
          var run = $('researchRun'); if (run) run.disabled = false;
          return;
        }
        var job = validJob(result, symbol);
        STATE.jobs[symbol] = job;
        renderJob(job);
        if (job.status === 'running') pollJob(job.id, symbol, epoch);
      })
      .catch(function () {});
  }

  function renderChartSignal(chart) {
    var box = $('researchMarket');
    if (!box || !chart || !chart.available) return;
    var item = el('div', 'researchMarketItem');
    item.append(el('span', null, '차트 판단(기술적)'),
      el('strong', null, (chart.verdict.label || chart.verdict.code) + ' · ' + chart.timeframe));
    if (chart.as_of) item.append(el('span', 'researchMarketNote', chart.as_of.slice(0, 10) + ' 기준'));
    box.append(item);
    box.hidden = false;
  }

  function fmtPrice(value) {
    return typeof value === 'number' ? '$' + value.toLocaleString('ko-KR', {maximumFractionDigits: 2}) : '-';
  }

  function renderZone(zone) {
    var box = $('researchZone');
    var body = $('researchZoneBody');
    if (!box || !body) return;
    body.textContent = '';
    if (!zone) { box.hidden = true; return; }
    function line(label, value) {
      var row = el('p', 'researchZoneLine');
      row.append(el('strong', null, label + ' '));
      appendText(row, value);
      body.append(row);
    }
    if (zone.technical) line('기술적 지지', fmtPrice(zone.technical.low) + ' ~ ' + fmtPrice(zone.technical.high));
    if (zone.valuation) line('일률 배수 민감도 · 적정가 아님', fmtPrice(zone.valuation.low) + ' ~ ' + fmtPrice(zone.valuation.high));
    if (zone.psr && zone.psr.table) {
      line('현재 PSR', (zone.psr.current === null ? '-' : zone.psr.current + '배'));
      add(body, 'p', 'researchZoneLine', 'PSR 배수: ' + zone.psr.table.map(function (row) {
        return row.multiple + '배 ' + fmtPrice(row.price);
      }).join(' · '));
    }
    if (zone.overlap) line('겹치는 구간', fmtPrice(zone.overlap.low) + ' ~ ' + fmtPrice(zone.overlap.high));
    if (zone.invalidation) line('무효화 기준', '최근 10봉 저점 ' + fmtPrice(zone.invalidation) + ' 이탈');
    (zone.assumptions || []).slice(0, 2).forEach(function (text) {
      add(body, 'p', 'hint', '가정: ' + text);
    });
    add(body, 'p', 'hint', (zone.limitations || []).slice(0, 2).join(' '));
    box.hidden = false;
  }

  function renderScenarios(scenarios) {
    var box = $('researchScenarios'), body = $('researchScenariosBody'), note = $('researchScenariosNote');
    if (!box || !body || !note) return;
    body.textContent = '';
    box.hidden = false;
    if (!scenarios || scenarios.status !== 'ready') {
      note.textContent = scenarios && scenarios.reason ? scenarios.reason
        : '이전 분석에는 금액 시나리오가 없습니다. 저장된 사업 분석은 그대로 표시합니다.';
      return;
    }
    note.textContent = '미래 입력은 AI가 제시한 조건부 가정이며 사실·확정 목표가가 아닙니다. 산술은 서버가 재계산했습니다. ' + (scenarios.reason || '');
    var names = {bear: '하락', base: '기준', bull: '상승'};
    var inputs = {revenue: '예상 연매출', multiple: '평가 배수', shares: '예상 희석후 주식수',
      net_cash: '예상 순현금', net_income: '예상 순이익'};
    var methods = {
      'equity-sales': '예상 연매출 × PSR ÷ 희석후 주식수',
      'ev-sales': '(예상 연매출 × EV/매출 + 예상 순현금) ÷ 희석후 주식수',
      earnings: '예상 순이익 × P/E ÷ 희석후 주식수'
    };
    renderList(body, scenarios.cases, function (item) {
      var computed = item.computed || {};
      var card = el('article', 'researchScenario');
      add(card, 'h4', null, (names[item.id] || item.id) + ' · ' + item.title);
      var priceText = fmtPrice(computed.price) + ' · ' + item.horizon + ' 평가 가정';
      if (typeof computed.upside_pct === 'number') {
        priceText += ' · 기준 주가 대비 ' + (computed.upside_pct > 0 ? '+' : '')
          + computed.upside_pct.toLocaleString('ko-KR', {maximumFractionDigits: 1}) + '%';
      }
      add(card, 'strong', 'researchScenarioPrice', priceText);
      add(card, 'p', null, item.narrative);
      (item.drivers || []).forEach(function (driver) {
        add(card, 'p', null, '전달 경로: ' + driver);
      });
      add(card, 'p', 'hint', '계산: ' + (methods[item.method] || item.method));
      add(card, 'p', 'researchScenarioMultiple', '미래 적용 배수 '
        + Number(item.inputs && item.inputs.multiple).toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '배'
        + ' · 현재 비교 배수 ' + (typeof computed.current_multiple === 'number'
          ? computed.current_multiple.toLocaleString('ko-KR', {maximumFractionDigits: 2}) + '배'
          : '확인 불가'));
      if (typeof computed.counterfactual_price === 'number') {
        add(card, 'p', 'hint', '같은 미래 실적에 현재 배수 유지 시 ' + fmtPrice(computed.counterfactual_price)
          + ' → 미래 배수 적용 ' + fmtPrice(computed.price) + ' · 배수 변화 기여 '
          + fmtPrice(computed.multiple_effect_price));
      }
      if (item.rerating) {
        add(card, 'p', null, '재평가 가정: ' + item.rerating.rationale);
        add(card, 'p', 'hint', '배수 변화 조건: ' + (item.rerating.catalysts || []).join(' · ')
          + ' / 위험: ' + (item.rerating.risks || []).join(' · '));
      }
      if (computed.rerating_note) add(card, 'p', 'hint', computed.rerating_note);
      var details = el('details');
      add(details, 'summary', null, '입력 가정과 근거');
      if (computed.current_multiple_basis) {
        var basis = computed.current_multiple_basis;
        add(details, 'p', null, '현재 배수의 관측 기준: ' + basis.id + ' · 분모 기간 '
          + JSON.stringify(basis.denominator && basis.denominator.period || basis.period || {})
          + ' · 근거 ' + (basis.sources || []).join(', '));
      }
      if (item.rerating) {
        add(details, 'p', null, '재평가 근거: ' + (item.rerating.evidence || []).join(', '));
      }
      (item.assumptions || []).forEach(function (assumption) {
        var valueText = assumption.unit === 'USD'
          ? fmtValue({value: assumption.value, unit: 'USD'})
          : Number(assumption.value).toLocaleString('ko-KR', {maximumFractionDigits: 2})
            + (assumption.unit === 'shares' ? '주' : '배');
        add(details, 'p', null, (inputs[assumption.name] || assumption.name) + ' ' + valueText
          + ' (가정) · ' + assumption.rationale + ' · 근거 ' + (assumption.evidence || []).join(', '));
      });
      card.append(details);
      add(card, 'p', 'hint', '무효화: ' + item.invalidation);
      if (computed.note) add(card, 'p', 'hint', computed.note);
      return card;
    });
  }

  function renderHistory(history) {
    var box = $('researchHistory');
    var body = $('researchHistoryBody');
    if (!box || !body) return;
    body.textContent = '';
    if (!history) { box.hidden = true; return; }
    var lines = [];
    if (history.compare) {
      lines.push('완료 분석 ' + history.run_count + '회 · 직전 분석 ' + history.compare.previous_run_id);
      if (history.compare.new_event_count) {
        lines.push('새 공시 ' + history.compare.new_event_count + '건');
      }
      (history.compare.new_events || []).slice(0, 3).forEach(function (item) {
        lines.push('  · ' + item.headline + ' (' + (item.published_at || '').slice(0, 10) + ')');
      });
      (history.compare.metric_changes || []).forEach(function (item) {
        var delta = item.delta > 0 ? '+' : '';
        lines.push('  · ' + item.label + ': ' + metricText(item.previous, item.unit) + ' → ' +
          metricText(item.current, item.unit) + ' (' + delta + metricText(item.delta, item.unit) + ')');
      });
      if (!history.compare.new_event_count && !(history.compare.metric_changes || []).length) {
        lines.push('  · 직전 분석 이후 바뀐 공시·지표가 없습니다.');
      }
    } else {
      lines.push('이전 완료 분석이 없습니다. 다음 분석부터 비교할 수 있습니다.');
    }
    if (history.due_paths && history.due_paths.length) {
      lines.push('검증 시점이 지난 경로 ' + history.due_paths.length + '개');
      history.due_paths.forEach(function (item) { lines.push('  · ' + item.claim + ' (기한 ' + item.verify_by + ')'); });
    }
    renderList(body, lines, function (text) {
      return el('p', 'researchHistoryLine', text);
    });
    box.hidden = false;
  }

  function render(data) {
    var selected = selectedSymbol();
    if (selected && (!data || symbolKey(data.ticker) !== selected)) return;
    var body = $('researchBody');
    root.__researchSummary = null;
    if (data && data.available && data.ticker && data.analysis && data.analysis.headline) {
      root.__researchSummary = {ticker: data.ticker, headline: data.analysis.headline,
        paths: (data.analysis.paths || []).length, asOf: data.analysis.as_of || data.analysis.created_at,
        scenarios: data.analysis.scenarios || null, verification: data.analysis.verification,
        warnings: data.analysis.warnings || []};
    }
    refreshVerdict();
    var asOf = $('researchAsOf');
    if (asOf) asOf.textContent = '';
    STATE.data = data;
    if (!data || !data.available) {
      if (body) body.hidden = true;
      if (data && data.error) {
        statusText('분석 서비스 오류: ' + (data.message || data.error));
      } else if (data && data.reason === 'no-store') {
        statusText('아직 수집된 자료가 없습니다. 터미널에서 공시 수집을 먼저 실행하세요.');
      } else {
        statusText('이 종목의 중장기 자료가 아직 없습니다. 공시·재무 수집 후 다시 확인하세요.');
      }
      return;
    }
    var sourceLabel = STATE.source === 'service' ? ' · 분석 서비스' : STATE.source === 'builtin' ? ' · 내장 경로' : '';
    statusText('공시 ' + data.coverage.documents + '건 · 사건 ' + data.coverage.events +
      '건 · 수치 ' + data.coverage.facts + '건 · 발표 자료 ' + (data.coverage.excerpts || 0) + '문단을 확인했습니다.' + sourceLabel);
    if (asOf) asOf.textContent = data.ticker + ' · 자료 확인 시각 ' + fmtTime(data.as_of)
      + (data.analysis ? ' · 저장 분석 기준 ' + fmtTime(data.analysis.as_of || data.analysis.created_at) : '')
      + ' · 미국 주식 중장기 관점';
    renderMarket(data.market);
    renderChartSignal(data.chart);
    renderZone(data.priceZone);
    renderMetrics(data.metrics);
    var analysisBox = $('researchAnalysis');
    var hints = [];
    if (data.analysis) {
      $('researchHeadline').textContent = data.analysis.headline;
      $('researchSummary').textContent = data.analysis.summary;
      renderScenarios(data.analysis.scenarios);
      renderPaths(data.analysis.paths);
      var limitsBox = $('researchLimitsBox');
      var limits = $('researchLimits');
      renderList(limits, data.analysis.limitations, function (text) {
        return el('li', null, text);
      });
      if (limitsBox) limitsBox.hidden = !(data.analysis.limitations || []).length;
      renderHistory(data.analysis.history);
      analysisBox.hidden = false;
      if (data.analysis.warnings && data.analysis.warnings.length) {
        hints.push('근거에 없는 수치 표현 ' + data.analysis.warnings.length + '건이 있어 검토가 필요합니다.');
      }
      if (!data.analysis.verification.ok) hints.push('인용 검증에 실패한 분석입니다. 판단에 사용하지 마세요.');
    } else {
      analysisBox.hidden = true;
      hints.push('저장된 AI 분석이 없습니다. 근거 지표만 표시합니다.');
    }
    var sources = $('researchSources');
    if (sources) {
      var forms = (data.filings || []).map(function (item) {
        return item.form + ' ' + (item.published_at || '').slice(0, 10);
      });
      sources.textContent = forms.length ? '최근 공시: ' + forms.join(', ') : '';
    }
    var hint = $('researchHint');
    if (hint) hint.textContent = hints.join(' ');
    body.hidden = false;
  }

  function readJson(url, timeoutMs, options) {
    var controller = typeof AbortController === 'function' ? new AbortController() : null;
    var timer = controller ? setTimeout(function () { controller.abort(); }, timeoutMs) : null;
    var opts = options || {};
    return fetch(url, {cache: 'no-store', signal: controller ? controller.signal : undefined,
      method: opts.method || 'GET',
      headers: opts.body ? {'Content-Type': 'application/json'} : undefined,
      body: opts.body})
      .then(function (response) {
        return response.json().then(function (data) {
          return {ok: response.ok, status: response.status, data: data};
        });
      })
      .finally(function () { if (timer) clearTimeout(timer); });
  }

  function load() {
    var symbol = selectedSymbol();
    if (!symbol) { activateSymbol(null); refreshVerdict(); return Promise.resolve(); }
    if (activateSymbol(symbol)) { showCached(symbol); refreshVerdict(); }
    if (STATE.loading) return STATE.promise;
    var epoch = STATE.epoch, request = ++STATE.request;
    function active() { return isCurrent(symbol, epoch) && STATE.request === request; }
    function accept(result, source) {
      if (!active()) return;
      var data = validSummary(result, symbol, source === 'service');
      if (!data.available && STATE.cache[symbol]) {
        showCached(symbol);
        statusText(symbol + ' 저장 자료 표시 중 · 현재 자료를 확인하지 못했습니다.');
        return;
      }
      STATE.source = source;
      render(data);
      if (data.available) STATE.cache[symbol] = {data: data, source: source};
    }
    STATE.loading = true;
    if (!STATE.data) statusText(symbol + ' 저장 자료를 확인하는 중이에요.');
    STATE.promise = readJson(SERVICE + '/summary?code=' + encodeURIComponent(symbol), 2500)
      .then(function (result) { accept(result, 'service'); })
      .catch(function () {
        if (!active()) return;
        return readJson('/api/research?code=' + encodeURIComponent(symbol), 5000)
          .then(function (result) { accept(result, 'builtin'); });
      })
      .catch(function () {
        if (!active()) return;
        if (STATE.cache[symbol]) {
          showCached(symbol);
          statusText(symbol + ' 저장 자료 표시 중 · 다시 불러오지 못했습니다. ' + OFFLINE);
        } else {
          clearView();
          if (STATE.jobs[symbol]) renderJob(STATE.jobs[symbol]);
          refreshVerdict();
          statusText(OFFLINE);
        }
      })
      .finally(function () {
        if (active()) { STATE.loading = false; STATE.promise = null; }
      });
    return STATE.promise;
  }

  function syncSymbol() {
    var symbol = selectedSymbol();
    if (!symbol) return load();
    if (activateSymbol(symbol)) { showCached(symbol); refreshVerdict(); }
    resumeJob();
    return load();
  }

  function installSymbolHook() {
    if (typeof root.onSymbolChange !== 'function') return;
    var original = root.onSymbolChange;
    var wrapped = function (symbol) {
      activateSymbol(symbolKey(symbol));
      try { return original.apply(this, arguments); }
      finally { showCached(selectedSymbol()); syncSymbol(); }
    };
    root.onSymbolChange = wrapped;
    if (root.__CF && root.__CF.onSymbolChange === original) root.__CF.onSymbolChange = wrapped;
  }

  function openAnalysis() {
    var details = document.querySelector('#verdictPanel .verdictDetails:not(.researchQuick)');
    if (details) details.click();
    var group = $('groupResearch');
    if (group) {
      group.open = true;
      setTimeout(function () { group.scrollIntoView({block: 'start'}); }, 60);
    }
    syncSymbol();
  }

  function init() {
    var button = $('researchLoad');
    if (button) button.addEventListener('click', load);
    var runButton = $('researchRun');
    if (runButton) runButton.addEventListener('click', startAnalysis);
    var pathButton = $('researchImportPath');
    if (pathButton) pathButton.addEventListener('click', importPath);
    var importButton = $('researchImport');
    var folder = $('researchFolder');
    if (importButton && folder) {
      importButton.addEventListener('click', function () { folder.click(); });
      folder.addEventListener('change', function () {
        importFiles(folder.files);
        folder.value = '';
      });
    }
    var panel = $('verdictPanel');
    if (panel && !$('researchQuick')) {
      var quick = document.createElement('button');
      quick.type = 'button';
      quick.id = 'researchQuick';
      quick.className = 'verdictDetails researchQuick';
      quick.textContent = 'AI 분석 ›';
      quick.setAttribute('aria-haspopup', 'dialog');
      quick.setAttribute('aria-controls', 'analysisDialog groupResearch');
      quick.addEventListener('click', openAnalysis);
      var existing = panel.querySelector('.verdictDetails:not(.researchQuick)');
      if (existing) panel.insertBefore(quick, existing);
      else panel.append(quick);
    }
    var group = $('groupResearch');
    if (group) group.addEventListener('toggle', function () {
      if (!group.open) return;
      loadRoots();
      syncSymbol();
    });
    installSymbolHook();
    syncSymbol();
  }

  root.ResearchPanel = {load: load, render: render, renderJob: renderJob,
                        startAnalysis: startAnalysis, importFiles: importFiles,
                        importPath: importPath, loadRoots: loadRoots, syncSymbol: syncSymbol, state: STATE};
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})(typeof globalThis !== 'undefined' ? globalThis : window);
