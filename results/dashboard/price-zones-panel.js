'use strict';
/* 가격 구간 패널: 계산된 갭·지지저항·매물대를 목록과 차트 선으로 표시한다.
   표시 항목은 사용자가 선택하며, 이 값은 종합판단 계산에 자동으로 들어가지 않는다. */
(function () {
  var pref = { gaps: true, levels: true, clusters: true };

  function fmt(p) { return typeof fmtP === 'function' ? fmtP(p) : String(Math.round(p * 100) / 100); }
  function fmtTime(t) { return typeof fmtT === 'function' ? fmtT(t) : String(t); }

  function row(text, cls) {
    var li = document.createElement('li');
    if (cls) li.className = cls;
    li.textContent = text;
    return li;
  }

  function fillText(state) {
    return state === 'full' ? '전체 채움' : state === 'partial' ? '일부 채움' : '미채움';
  }

  function near(list, price, key, limit) {
    return list.slice().sort(function (a, b) {
      return Math.abs((a[key] || 0) - price) - Math.abs((b[key] || 0) - price);
    }).slice(0, limit);
  }

  var _pzCacheKey = '', _pzCacheData = null;
  function render() {
    var box = document.getElementById('priceZonesBody');
    if (!box) return;
    var obs = typeof currentObs === 'function' ? currentObs() : null;
    var frame = obs && obs.f;
    var len = frame && frame.candles ? frame.candles.length : 0;
    var last = len ? frame.candles[len - 1] : null;
    var key = frame && len ? [frame.symbol || '', frame.tf || '', frame.dataRevision || '', len, last && last.time, last && last.close, obs.oi, pref.gaps, pref.levels, pref.clusters].join('|') : '';
    var data = null;
    if (key && key === _pzCacheKey && _pzCacheData) {
      data = _pzCacheData;
    } else {
      data = frame && frame.candles && typeof PriceZones !== 'undefined'
        ? PriceZones.build(frame.candles, obs.oi) : null;
      _pzCacheKey = key;
      _pzCacheData = data;
    }
    var summary = document.getElementById('priceZonesSummary');
    box.replaceChildren();
    if (!data) {
      window.__chartZoneData = null;
      if (typeof window.__redrawChartZones === 'function') window.__redrawChartZones();
      if (summary) summary.textContent = '가격 구간을 계산할 봉이 부족해요.';
      return;
    }
    if (summary) {
      summary.textContent = '기준 봉 ' + fmtTime(data.to) + ' · 갭 ' + data.gaps.length + '곳 · 지지저항 후보 ' + data.levels.length + '개 · 매물대 ' + data.clusters.length + '구간';
    }

    var visualGaps = [], visualLevels = [], visualClusters = [];

    if (pref.gaps) {
      var g = document.createElement('ul');
      g.className = 'zoneList';
      var pending = data.gaps.filter(function (x) { return x.state !== 'full'; });
      var shown = near(pending.map(function (x) { return { z: x, mid: (x.low + x.high) / 2 }; }), data.close, 'mid', 3);
      var filled = data.gaps.length - pending.length;
      if (!pending.length) g.appendChild(row('최근 미채움 갭이 없어요.', 'zoneEmpty'));
      shown.forEach(function (item) {
        var x = item.z;
        var dir = x.dir === 'up' ? '갭상승' : '갭하락';
        g.appendChild(row(dir + ' ' + fmt(x.low) + ' ~ ' + fmt(x.high) + ' · ' + fillText(x.state) + ' · ' + fmtTime(x.time)));
        visualGaps.push(x);
      });
      if (pending.length > shown.length) g.appendChild(row('가까운 3곳만 차트에 표시했어요. 나머지 ' + (pending.length - shown.length) + '곳은 목록에만 있어요.', 'zoneEmpty'));
      if (filled) g.appendChild(row('채워진 갭 ' + filled + '곳은 표시하지 않았어요.', 'zoneEmpty'));
      box.appendChild(group('미채움 갭', g));
    }

    if (pref.levels) {
      var l = document.createElement('ul');
      l.className = 'zoneList';
      if (!data.levels.length) l.appendChild(row('반복해서 반응한 가격대가 아직 없어요.', 'zoneEmpty'));
      var picked = near(data.levels, data.close, 'price', 4);
      picked.forEach(function (x) {
        l.appendChild(row(x.role + ' ' + fmt(x.price) + ' · ' + x.touches + '회 반응 · 마지막 ' + fmtTime(x.lastTime)));
        visualLevels.push(x);
      });
      if (data.levels.length > picked.length) l.appendChild(row('가까운 4개만 차트에 표시했어요.', 'zoneEmpty'));
      box.appendChild(group('지지·저항 후보', l));
    }

    if (pref.clusters) {
      var c = document.createElement('ul');
      c.className = 'zoneList';
      if (!data.clusters.length) c.appendChild(row('거래가 몰린 구간이 아직 없어요.', 'zoneEmpty'));
      near(data.clusters, data.close, 'low', 3).forEach(function (x) {
        c.appendChild(row(fmt(x.low) + ' ~ ' + fmt(x.high) + ' · 거래량 비중 ' + (x.share * 100).toFixed(1) + '%' + (x.peak ? ' · 최다' : '')));
        visualClusters.push(x);
      });
      box.appendChild(group('매물대', c));
    }

    window.__chartZoneData = { close: data.close, gaps: visualGaps, levels: visualLevels, clusters: visualClusters };
    if (typeof window.__redrawChartZones === 'function') window.__redrawChartZones();
  }

  function group(title, list) {
    var wrap = document.createElement('div');
    wrap.className = 'zoneGroup';
    var h = document.createElement('h3');
    h.textContent = title;
    wrap.appendChild(h);
    wrap.appendChild(list);
    return wrap;
  }

  function bind(id, key) {
    var el = document.getElementById(id);
    if (!el) return;
    el.checked = pref[key];
    el.onchange = function () { pref[key] = el.checked; render(); };
  }

  function init() {
    bind('zoneShowGaps', 'gaps');
    bind('zoneShowLevels', 'levels');
    bind('zoneShowClusters', 'clusters');
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();

  window.PriceZonesPanel = {
    render: render,
    clear: function () {
      window.__chartZoneData = null;
      if (typeof window.__redrawChartZones === 'function') window.__redrawChartZones();
    },
    pref: pref,
  };
})();
