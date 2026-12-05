#!/bin/sh
# 검증용 가짜 서버: 첫 실행은 16초 뒤에야 주소를 출력하고, 두 번째 실행은 즉시 출력한다.
# 기본 15초 서버 주소 타임아웃을 실제로 측정하기 위한 지연 주입기다.
# 제품 구성 요소가 아니다.
set -eu
counter=${FAKE_SERVER_COUNTER:-/tmp/chart-desktop-slow-counter}
n=0
if [ -f "$counter" ]; then
    n=$(cat "$counter")
fi
n=$((n + 1))
printf '%s\n' "$n" >"$counter"
if [ "$n" -lt 2 ]; then
    sleep 16
fi
printf 'http://127.0.0.1:%s\n' "$((9200 + n))"
sleep 120
