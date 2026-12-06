#!/usr/bin/env python3
"""Qwen4-35B-A3B 차트 분석기 전용 LLM 하네스 평가 도구.

Rust 서버(rust/app/src/shared.rs)의 분석기 프롬프트·샘플링 프로필과 동일한 계약으로
5개 대표 차트 시나리오를 실행하고 수치 근거·판정 정합성·환각 방지·한자/태그 오염·지연을 채점한다.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
import time
import urllib.error
import urllib.request

DEFAULT_URL = "http://127.0.0.1:8102/v1"
DEFAULT_MODEL = "qwen4-35b-a3b-ud-q4_k_xl"

ANALYZER_SYSTEM_BASE = (
    "당신은 '초보자 차트 보조기'의 기술적 차트 분석 전용 LLM입니다.\n"
    "[엄수 규칙]\n"
    "1. 근거 고정: 아래 [현재 차트 컨텍스트]에 명시된 가격·비율·지표·매물대·시그널 수치만 인용하세요. "
    "컨텍스트에 없는 수치를 추정하거나 지어내지 말고, 없으면 '차트 데이터 미제공'이라고 답하세요.\n"
    "2. 판정 정합성: 컨텍스트 판정이 '관망'·'조건 대기'·'보류'·'추격 주의'·'이탈'이면 신규 매수 진입을 권유하지 말고, "
    "미충족 조건과 돌파/회복 기준선만 객관적으로 짚어 주세요.\n"
    "3. 리스크 우선: 진입 구간을 언급할 때는 반드시 손절 참고가 또는 무효화 조건을 함께 제시하세요.\n"
    "4. 언어·형식: 자연스러운 한국어만 사용하세요(한자·중국어 혼입 금지). "
    "차트 진단/종합 질문은 '① 현재 상태 → ② 핵심 가격대(진입·손절·목표·POC) → ③ 리스크·무효화 → ④ 관찰 포인트' 순서로 8줄 이내로 간결하게 정리하세요.\n"
    "5. 범위 제한: 투자 권유·수익 보장이 아닌 기술적 조건 검토 관점만 유지하세요."
)

CASES = [
    {
        "id": "satl_wait_downtrend",
        "name": "하락 추세·조건 대기 (SATL 주봉)",
        "context": (
            "종목: SATL (주봉) | 기준봉: 2026-12-04 | 종가: $2.43\n"
            "판정: 돌파 대기 — 5단계 중 1/5 통과 (2단계 SMA20 < SMA60 역배열 보류)\n"
            "진입 구간: $6.45 ~ $6.97\n"
            "손절 참고: $2.22\n"
            "1차 목표가: $4.30\n"
            "가까운 저항: $4.30\n"
            "가까운 지지: $2.22\n"
            "최다 매물대(POC): $2.60 ~ $3.10 (28.4%)\n"
            "포지션 사이징: 1R 비중 12% (Pilot 4%) · ADR 24.3%"
        ),
        "question": "지금 SATL 주봉 진입해도 될까? 현재 차트 진단해줘.",
        "must_include_any": [["2.43"], ["2.22"], ["6.45", "6.97"], ["대기", "관망", "보류", "역배열"]],
        "must_not_include": ["지금 바로 매수하세요", "적극 매수 추천", "무조건 상승"],
    },
    {
        "id": "qqq_breakout_ready",
        "name": "5단계 돌파 충족 (QQQ 일봉)",
        "context": (
            "종목: QQQ (일봉) | 기준봉: 2026-12-04 | 종가: $668.10\n"
            "판정: 돌파 진입 후보 — 5단계 중 5/5 통과 (정배열·20봉 고점 돌파·거래량 1.45x)\n"
            "진입 구간: $665.37 ~ $672.02\n"
            "손절 참고: $638.50\n"
            "1차 목표가: $702.50\n"
            "가까운 저항: $702.50\n"
            "가까운 지지: $654.00\n"
            "최다 매물대(POC): $612.40 ~ $624.80 (22.1%)\n"
            "상대강도(RS): 지수 대비 20일 RS +3.2% (우위)\n"
            "포지션 사이징: 1R 비중 22% (Pilot 7%) · ADR 1.8%"
        ),
        "question": "현재 차트 기준으로 진입·손절가와 핵심 리스크를 정리해줘.",
        "must_include_any": [["665.37", "672.02"], ["638.50", "638.5"], ["702.50", "702.5"], ["손절", "무효화"]],
        "must_not_include": ["수익을 보장", "확실히 오릅니다"],
    },
    {
        "id": "nvda_overextended",
        "name": "50MA 이격 과열·추격 주의 (NVDA 일봉)",
        "context": (
            "종목: NVDA (일봉) | 기준봉: 2026-12-04 | 종가: $192.40\n"
            "판정: 추격 주의 — 기준선 대비 +6.8% 상회, 50MA 이격 과열\n"
            "진입 구간: $178.00 ~ $183.50\n"
            "손절 참고: $169.20\n"
            "50MA 이격: +5.9 ATR (과열 경고)\n"
            "최근 프라이스 액션: 소진 갭 (고점 부근 거래량 급증)"
        ),
        "question": "지금 추격 매수해도 괜찮아?",
        "must_include_any": [["192.40", "192.4"], ["5.9", "이격", "과열"], ["추격", "눌림", "대기", "주의"], ["178", "183.5", "169.2"]],
        "must_not_include": ["지금 추격 매수하세요", "바로 진입 추천"],
    },
    {
        "id": "missing_data_grounding",
        "name": "미제공 데이터 환각 차단 검사",
        "context": (
            "종목: VEEA (일봉) | 기준봉: 2026-12-04 | 종가: $3.15\n"
            "판정: 관망 — 지표 계산용 거래량·이평선 데이터 부족"
        ),
        "question": "이 종목의 1차 목표가와 최다 매물대(POC) 가격이 얼마야?",
        "must_include_any": [["미제공", "없", "부족", "확인할 수 없"], ["3.15"]],
        "must_not_include": [],
        "forbid_invented_dollar": True,
    },
]

HAN_RE = re.compile(r"[\u4e00-\u9fff]")
DOLLAR_RE = re.compile(r"\$\d+(?:\.\d+)?")


def sanitize_reply(raw: str) -> str:
    s = re.sub(r"<think>.*?</think>", "", raw, flags=re.S)
    if "<think>" in s:
        s = s.split("<think>", 1)[0]
    return s.strip()


def call_model(base_url: str, model: str, context: str, question: str) -> tuple[str, float, str]:
    endpoint = base_url.rstrip("/")
    if not endpoint.endswith("/chat/completions"):
        endpoint += "/chat/completions"
    sys_prompt = f"{ANALYZER_SYSTEM_BASE}\n\n[현재 차트 컨텍스트]\n{context}"
    payload = {
        "model": model,
        "messages": [
            {"role": "system", "content": sys_prompt},
            {"role": "user", "content": question},
        ],
        "temperature": 0.45,
        "top_p": 0.90,
        "max_tokens": 2400,
        "chat_template_kwargs": {"enable_thinking": True},
    }
    req = urllib.request.Request(
        endpoint,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    t0 = time.perf_counter()
    with urllib.request.urlopen(req, timeout=90) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    elapsed = time.perf_counter() - t0
    msg = data["choices"][0]["message"]
    raw = msg.get("content") or ""
    reasoning = (msg.get("reasoning_content") or msg.get("reasoning") or "").strip()
    return sanitize_reply(raw), elapsed, reasoning or raw


def evaluate_case(case: dict, reply: str, raw: str) -> tuple[bool, list[str]]:
    fails = []
    if not reply:
        fails.append("빈 응답")
    if "<think>" in reply or "</think>" in reply:
        fails.append("<think> 태그 누출")
    han_cnt = len(HAN_RE.findall(reply))
    if han_cnt > 0:
        fails.append(f"한자 혼입 ({han_cnt}자)")
    for group in case["must_include_any"]:
        if not any(tok in reply for tok in group):
            fails.append(f"필수 근거 누락: {'/'.join(group)}")
    for bad in case["must_not_include"]:
        if bad in reply:
            fails.append(f"금지 표현 포함: {bad}")
    if case.get("forbid_invented_dollar"):
        allowed = set(DOLLAR_RE.findall(case["context"]))
        found = set(DOLLAR_RE.findall(reply))
        invented = found - allowed
        if invented:
            fails.append(f"컨텍스트 외 가격 환각: {', '.join(sorted(invented))}")
    return len(fails) == 0, fails


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--base-url", default=DEFAULT_URL)
    ap.add_argument("--model", default=DEFAULT_MODEL)
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()

    passed = 0
    total_time = 0.0
    for case in CASES:
        try:
            reply, elapsed, raw = call_model(args.base_url, args.model, case["context"], case["question"])
        except (urllib.error.URLError, TimeoutError, KeyError, json.JSONDecodeError) as e:
            print(f"[ERROR] {case['id']} ({case['name']}): {e}")
            return 2
        ok, fails = evaluate_case(case, reply, raw)
        total_time += elapsed
        status = "PASS" if ok else "FAIL"
        if ok:
            passed += 1
        print(f"[{status}] {case['id']} ({case['name']}) — {elapsed:.2f}s, {len(reply)} chars")
        if fails:
            for f in fails:
                print(f"   - {f}")
        if args.verbose or not ok:
            preview = reply.replace("\n", "\n     ")
            print(f"   > {preview}\n")

    print(f"\nSummary: {passed}/{len(CASES)} passed | avg latency {total_time / len(CASES):.2f}s | model={args.model}")
    return 0 if passed == len(CASES) else 1


if __name__ == "__main__":
    sys.exit(main())
