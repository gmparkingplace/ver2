"""기본값이 꺼진 기능의 명시적 동의만 읽는다. 설정 파일은 만들지 않는다."""
import json
import os


def opted_in(root, env, key):
    override = os.environ.get(env)
    if override is not None:
        return override == '1'
    try:
        return json.loads((root / '.local.json').read_text()).get(key) is True
    except (OSError, ValueError):
        return False
