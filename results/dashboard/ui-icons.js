/* 앱 내부 제작 선형 아이콘. 장식만 추가하고 기존 텍스트·이벤트는 유지한다. */
(function () {
  'use strict';
  const paths = {
    search:'<circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 4.5 4.5"/>',
    refresh:'<path d="M20 7v5h-5M4 17v-5h5M5.4 7a8 8 0 0 1 13.2-1L20 8M4 16l1.4 2A8 8 0 0 0 18.6 17"/>',
    auto:'<path d="M8 4H5a1 1 0 0 0-1 1v3M16 4h3a1 1 0 0 1 1 1v3M4 16v3a1 1 0 0 0 1 1h3M20 16v3a1 1 0 0 1-1 1h-3M2 12h5l3-5 4 10 3-5h5"/>',
    help:'<circle cx="12" cy="12" r="9"/><path d="M9.5 9a2.5 2.5 0 1 1 4.2 1.8c-1 .7-1.7 1.1-1.7 2.7M12 17h.01"/>',
    sliders:'<path d="M4 7h3m4 0h9M4 17h9m4 0h3"/><circle cx="9" cy="7" r="2"/><circle cx="15" cy="17" r="2"/>',
    analysis:'<rect x="3" y="3" width="18" height="18" rx="4"/><path d="M7 16v-4m5 4V8m5 8v-6"/>',
    plus:'<path d="M12 5v14M5 12h14"/>',
    minus:'<path d="M5 12h14"/>',
    recent:'<path d="m5 7 5 5-5 5m6-10 5 5-5 5M20 5v14"/>',
    list:'<path d="M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01"/>',
    folder:'<path d="M3 8V6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>',
    close:'<path d="m6 6 12 12M18 6 6 18"/>',
    eye:'<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>',
    chart:'<path d="M4 4v16h16M8 14l4-5 4 3 5-7"/>',
    bookmark:'<path d="M6 4h12v17l-6-4-6 4Z"/>',
    more:'<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>',
    /* Lucide 기하 참고(ISC, Feather 파생 MIT). 굵기 1.7·currentColor 는 아래 공통 래퍼가 담당한다. */
    star:'<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16Z"/>',
    radio:'<path d="M4.9 19.1C1 15.2 1 8.8 4.9 4.9M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5M19.1 4.9C23 8.8 23 15.2 19.1 19.1"/><circle cx="12" cy="12" r="2"/>',
    candlestick:'<path d="M9 5v4M9 15v2M17 3v2M17 13v3M3 3v16a2 2 0 0 0 2 2h16"/><rect x="7" y="9" width="4" height="6" rx="1"/><rect x="15" y="5" width="4" height="8" rx="1"/>',
    layers:'<path d="m12 3 9 4.5-9 4.5-9-4.5L12 3Z"/><path d="m3 12 9 4.5 9-4.5"/><path d="m3 16.5 9 4.5 9-4.5"/>'
  };
  const urls = Object.fromEntries(Object.entries(paths).map(([name, shape]) => [name,
    'url("data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">'+shape+'</svg>') + '")']));
  document.addEventListener('DOMContentLoaded', () => {
    /* 아이콘은 ::before 마스크(의사 요소)라 접근성 트리에 노출되지 않는다.
       요소에 aria-hidden 을 붙이면 버튼의 접근 이름까지 사라지므로 붙이지 않는다. */
    function decorate(el, name, label, iconOnly = false) {
      if (!el || !urls[name]) return;
      el.dataset.uiIcon = name;
      el.style.setProperty('--ui-icon', urls[name]);
      if (label) { el.setAttribute('aria-label', label); el.title = label; }
      if (iconOnly) el.classList.add('uiIconOnly');
    }
    const byId = (id, icon, label, only) => decorate(document.getElementById(id), icon, label, only);
    byId('btnLookup','search','종목 조회',true);
    byId('btnRefresh','refresh','시세 새로고침');
    byId('btnAuto','radio'); // ON/OFF 접근 이름은 기존 동적 문구를 따른다. 아이콘만 붙인다.
    byId('btnHelp','help','도움말',true);
    byId('openSettings','sliders','표시 설정');
    byId('openAnalysis','analysis','상세 보기');
    byId('openScreener','list');
    byId('openSector','layers');
    byId('zoomOut','minus','차트 축소',true);
    byId('zoomIn','plus','차트 확대',true);
    byId('btnRecent','recent','최근 봉으로 이동');
    byId('wlAddSymbol','plus','선택 카테고리에 종목 추가');
    // 요소가 없으면 뒤쪽 장식까지 멈추지 않도록 조용히 건너뛴다(기존 null 가드와 같은 태도).
    const addSymbol = document.getElementById('wlAddSymbol');
    if (addSymbol) addSymbol.textContent = '종목 추가';
    byId('wlAddGroup','folder','관심종목 그룹 추가');
    byId('wlManageGroup','list','관심종목 그룹 관리');
    byId('wlRefresh','refresh','관심종목 목록 새로고침');
    byId('tglObs','eye'); byId('tglSig','candlestick');
    for (const el of document.querySelectorAll('.helpTrigger')) decorate(el,'help',null,true);
    for (const el of document.querySelectorAll('.dialogHead>button')) decorate(el,'close',null,false);
    for (const id of ['wlSymbolClose','wlGroupClose','wlManageClose','patternClose','helpClose']) byId(id,'close');
    decorate(document.querySelector('.watchTitle h2'),'star');
    decorate(document.querySelector('.watchManage>summary'),'more','관심종목 관리');
    document.documentElement.dataset.uiStyle = 'apple';
  });
})();
