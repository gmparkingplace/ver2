"""연구 명령의 공통 출력과 선택 인자. 명령별 수집·분석은 호출자가 수행한다."""
import json
from pathlib import Path


def collection_args(parser, argv, *, cache=False):
    parser.add_argument('--as-of')
    parser.add_argument('--store')
    if cache:
        parser.add_argument('--cache')
    parser.add_argument('--json', action='store_true')
    return parser.parse_args(argv)


def cache_path(root, override):
    return Path(override).expanduser() if override else root / 'work' / 'ai-research' / 'http-cache'


def print_json(value):
    print(json.dumps(value, ensure_ascii=False, indent=2))
