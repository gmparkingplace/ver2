"""섹터 GET에 한정한 바이트 크기 제한 캐시. 저장 변경/시각/달력은 호출자가 검증한다."""
from collections import OrderedDict
import json
from secrets import token_hex
from threading import Lock


class Replies:
    def __init__(self, budget=16 * 1024 * 1024, count=32):
        self.budget, self.count = budget, count
        self.items = OrderedDict()
        self.size = 0
        self.lock = Lock()

    def clear(self):
        with self.lock:
            self.items.clear()
            self.size = 0

    def get(self, key, now):
        with self.lock:
            hit = self.items.get(key)
            if hit is None or now < hit[0]:
                return None
            self.items.move_to_end(key)
            parts = hit[1]
        return now.isoformat().encode('ascii').join(parts)

    def put(self, key, now, parts):
        size = sum(map(len, parts))
        if size > self.budget:
            return
        with self.lock:
            old = self.items.pop(key, None)
            if old:
                self.size -= old[2]
            self.items[key] = (now, parts, size)
            self.size += size
            while self.size > self.budget or len(self.items) > self.count:
                self.size -= self.items.popitem(last=False)[1][2]


def _with_session(frame, checked, mark):
    session = frame.get('marketSession')
    if not isinstance(session, dict) or session.get('checkedAt') != checked:
        raise ValueError('session-clock-mismatch')
    return {**frame, 'marketSession': {**session, 'checkedAt': mark}}


def clock_parts(payload):
    """원천 시각·정정 기록은 고정하고 서버가 만든 열람 시각 자리만 분리한다."""
    checked = payload['checkedAt']
    mark = 'sector-clock-' + token_hex(16)
    value = {**payload, 'checkedAt': mark}
    count = 1
    if payload['mode'] == 'node':
        etf = payload['etf']
        if etf.get('reviewFrame') is not None:
            value['etf'] = {**etf, 'reviewFrame': _with_session(etf['reviewFrame'], checked, mark)}
            count += 1
        rows = []
        for row in payload['rows']:
            if row.get('frame') is not None:
                row = {**row, 'frame': _with_session(row['frame'], checked, mark)}
                count += 1
            rows.append(row)
        value['rows'] = rows
    raw = json.dumps(value, ensure_ascii=False, allow_nan=False).encode()
    parts = tuple(raw.split(mark.encode('ascii')))
    # 문자열 내용이 우연히 같더라도 원천 타임스탬프를 바꾸지 않는다.
    if len(parts) != count + 1:
        raise ValueError('ambiguous-clock-slot')
    return parts
