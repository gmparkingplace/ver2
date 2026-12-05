"""Unit tests must not read/write the user's active market cache."""
import pytest


@pytest.fixture(autouse=True)
def isolated_market_feature(monkeypatch):
    monkeypatch.setenv('CHART_SHARED_CACHE','0')
    monkeypatch.setenv('CHART_HORIZONTAL_PATTERNS','0')
    monkeypatch.setenv('CHART_FLAG_PATTERNS','0')
    monkeypatch.setenv('CHART_SERVER_MONITOR','0')
    monkeypatch.setenv('CHART_TRIANGLE_PATTERNS','0')
    monkeypatch.setenv('CHART_STRUCTURE_PATTERNS','0')
    monkeypatch.setenv('CHART_STRUCTURE_EVIDENCE_V2','0')
    # 사용자 로컬 설정과 분리하되 실제 배포 기본 정책을 따른다.
    # Toss 호환 경로를 검사하는 시험만 auto/toss를 명시한다.
    monkeypatch.setenv('CHART_MARKET_PROVIDER','yfinance')
    monkeypatch.setenv('CHART_H4_PROVIDER','yfinance')
