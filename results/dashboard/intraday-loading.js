/* 봉 수집과 상태 조회를 분리한다. 이 모듈은 공급처 수집을 시작하지 않는다. */
(function(root){
  'use strict';
  var timer=null,ctl=null,epoch=0,active=null;
  function stop(){epoch++;if(timer)clearTimeout(timer);timer=null;if(ctl)ctl.abort();ctl=null;active=null;}
  function describe(p,automatic){
    if(p.status==='collecting')return '원천 1분봉 '+Number(p.rows||0).toLocaleString('ko-KR')+'개 · '+Number(p.pages||0)+'페이지 수신 · 4시간봉 '+Number(p.bars||0)+' / 목표 '+Number(p.targetBars||260)+'개 확보. 부분 자료는 완성된 차트로 표시하지 않습니다.';
    if(p.status==='ready')return '원천 자료 수집 완료 · 차트 계산 결과를 확인하고 있습니다.';
    if(p.status==='error')return '원천 자료 수집이 중단됐습니다. 받은 자료는 보존되며 재시도 시 이어서 확인합니다.';
    return '첫 수집은 여러 페이지를 받아 시간이 걸릴 수 있습니다. '+(automatic?'자동으로 진행 상태를 확인합니다.':'자동 갱신이 꺼져 있어 수동 새로고침으로 확인할 수 있습니다.');
  }
  function begin(symbol,tf){
    stop();
    if ((S.intraProvider || 'yfinance') === 'yfinance') return;
    active={symbol:symbol,tf:tf};var mine=epoch;
    async function poll(){
      if(mine!==epoch||!active||S.symbol!==symbol||S.tf!==tf||!serverMode)return;
      var overlay=document.getElementById('chartOverlay');
      if(intraFrame(symbol,tf)||!overlay||overlay.hidden){stop();return;}
      // 실제 조회 오류 문구를 진행 중으로 덮어쓰지 않는다.
      if(S.lastErr&&!['queue-busy','rate-limited'].includes(S.lastErr.kind)&&!S.refreshing){stop();return;}
      var timeout=null;
      try{
        ctl=new AbortController();var requestCtl=ctl;timeout=setTimeout(function(){requestCtl.abort();},3500);
        var response=await fetch(API+'api/intraday-status?code='+encodeURIComponent(symbol)+'&tf='+encodeURIComponent(tf),{signal:ctl.signal,cache:'no-store'});
        clearTimeout(timeout);
        if(!response.ok)throw new Error('status-unavailable');
        var data=await response.json();
        if(mine!==epoch||S.symbol!==symbol||S.tf!==tf||data.symbol!==symbol||data.timeframe!==tf)return;
        if(!['collecting','ready','error','unknown'].includes(data.status))return;
        var node=document.getElementById('intraProgress');
        if(!node){node=document.createElement('p');node.id='intraProgress';node.setAttribute('role','status');overlay.append(node);}
        node.textContent=describe(data,S.autoRef);overlay.dataset.collection=data.status;
      }catch(e){/* 진행 API가 없는 구버전 서버도 차트 조회·기존 오류를 방해하지 않는다. */}
      finally{if(timeout)clearTimeout(timeout);if(mine===epoch)timer=setTimeout(poll,4000);}
    }
    poll();
  }
  var api={begin:begin,stop:stop,describe:describe};
  if(typeof module!=='undefined'&&module.exports)module.exports=api;else root.IntradayLoading=api;
})(typeof window!=='undefined'?window:globalThis);
