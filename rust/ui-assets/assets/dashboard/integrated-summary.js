/* 차트 판단과 저장 AI를 함께 읽는 요약. 기술적 신호·매매 코드는 변경하지 않는다. */
(function(root){
  'use strict';
  function build({ticker,technical,ai,historical=false,formatPrice=String}={}){
    const label=technical?.label||'자료 확인 중';
    if(historical)return {status:'historical',text:'과거 차트 비교 · 현재 AI 분석과 시점을 섞어 종합하지 않습니다.'};
    if(!ai||ai.ticker!==ticker)return {status:'missing',text:'차트 '+label+' · AI 저장 분석 없음 또는 확인 중'};
    if(ai.verification?.ok!==true)return {status:'unverified',text:'차트 '+label+' · AI 분석의 인용 검증을 확인해야 합니다. 종합 해석은 보류합니다.'};
    const lines=['차트 '+label,'사업: '+ai.headline];
    if(ai.asOf)lines.push('AI 기준 '+ai.asOf.slice(0,10));
    const scenarios=ai.scenarios;
    const cases=scenarios?.status==='ready'?scenarios.cases:[];
    if(cases?.length===3){
      const names={bear:'하락',base:'기준',bull:'상승'};
      lines.push('조건부 금액 '+cases.map(c=>(names[c.id]||c.id)+' '+formatPrice(c.computed?.price)).join(' / '));
      lines.push('평가시점 '+cases[0].horizon);
      const base=cases.find(c=>c.id==='base');
      if(Number.isFinite(base?.inputs?.multiple))lines.push('기준 미래 배수 '+base.inputs.multiple.toLocaleString('ko-KR',{maximumFractionDigits:2})+'배');
      if(technical?.code==='sell')lines.push('사업 시나리오와 별개로 차트 이탈 위험을 우선 확인');
      else if(technical?.code==='blocked')lines.push('AI 금액 가정은 차트 자료 보류를 해제하지 않음');
      else if(technical?.code==='wait')lines.push('사업 가정은 있어도 현재 차트 진입 조건은 별도 대기');
      else lines.push('차트 조건과 사업 가정의 충족 여부를 각각 확인');
    }else{
      lines.push(scenarios?.status==='insufficient'?'금액 시나리오 자료 부족':'이전 분석: 금액 시나리오 없음');
    }
    if(ai.warnings?.length)lines.push('AI 수치 검토 '+ai.warnings.length+'건');
    return {status:'combined',text:lines.join(' · ')};
  }
  const api={build};
  if(typeof module!=='undefined'&&module.exports)module.exports=api;
  else root.IntegratedSummary=api;
})(typeof window!=='undefined'?window:globalThis);
