#!/bin/sh
# 검증용 가짜 서버. 실제 서버 없이 "주소 출력 → 첫 실행은 곧 종료, 둘째 실행은 유지"를
# 흉내내 1회 재기동 경로를 시험한다. 제품 구성 요소가 아니다.
#
# FAKE_SERVER_COUNTER 파일에 실행 횟수를 남긴다.
set -eu
counter=${FAKE_SERVER_COUNTER:-/tmp/chart-desktop-fake-server-counter}
n=0
if [ -f "$counter" ]; then
    n=$(cat "$counter")
fi
n=$((n + 1))
printf '%s\n' "$n" >"$counter"
# 루프백 주소 계약(127.0.0.1:1..65535)을 만족하는 더미 주소.
printf 'http://127.0.0.1:%s\n' "$((9000 + n))"
if [ "$n" -lt 2 ]; then
    sleep 0.6
    exit 1
fi
sleep 60
