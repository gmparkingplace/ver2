"""로컬 설정은 합성 폴더에서만 확인한다. 각 기능은 별도의 명시 동의가 필요하다."""
import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import market_cache
import monitor_service
import pattern_service


SWITCHES = (
    (market_cache.enabled, 'CHART_SHARED_CACHE', 'sharedMarketCache'),
    (monitor_service.enabled, 'CHART_SERVER_MONITOR', 'serverMonitor'),
    (pattern_service.enabled, 'CHART_HORIZONTAL_PATTERNS', 'horizontalPatterns'),
    (pattern_service.flags_enabled, 'CHART_FLAG_PATTERNS', 'flagPatterns'),
    (pattern_service.triangles_enabled, 'CHART_TRIANGLE_PATTERNS', 'trianglePatterns'),
    (pattern_service.structures_enabled, 'CHART_STRUCTURE_PATTERNS', 'structurePatterns'),
    (pattern_service.structure_evidence_v2_enabled, 'CHART_STRUCTURE_EVIDENCE_V2', 'structureEvidenceV2'),
)


@pytest.mark.parametrize('check,env,key', SWITCHES, ids=[key for _, _, key in SWITCHES])
def test_switch_precedence_and_independence(check, env, key, tmp_path, monkeypatch):
    for _, other_env, _ in SWITCHES:
        monkeypatch.delenv(other_env, raising=False)
    monkeypatch.setattr(market_cache, 'ROOT', tmp_path)
    monkeypatch.setattr(monitor_service, 'ROOT', tmp_path)
    path = tmp_path / '.local.json'
    assert check() is False
    path.write_text('not-json')
    assert check() is False
    for value in (True, False, 1, 'true', None):
        path.write_text(json.dumps({key: value}))
        assert check() is (value is True)
        assert all(not other() for other, _, other_key in SWITCHES if other_key != key)
    path.write_text(json.dumps({key: True}))
    for value in ('', '0', 'true', '1'):
        monkeypatch.setenv(env, value)
        assert check() is (value == '1')
    # 우선하는 환경값이 있으면 파일이 설정 객체가 아니어도 읽지 않는다.
    path.write_text('[]')
    assert check() is True
