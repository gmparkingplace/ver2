"""탐색 기능 되돌리기 전용. 외부 자료 수집 동의와 다른 스위치다."""
import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def enabled():
    override = os.environ.get('CHART_SECTOR_EXPLORER_V2')
    if override is not None:
        return override == '1'
    try:
        return json.loads((ROOT / '.local.json').read_text()).get('sectorExplorerV2', True) is not False
    except FileNotFoundError:
        return True
    except (OSError, ValueError, AttributeError):
        return False
