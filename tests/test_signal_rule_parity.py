"""공통 신호 규칙과 봉 집계의 동작 고정.

계산은 합성 OHLCV만 사용한다. 실험 스냅샷·결과·설정 파일은 읽지 않는다.
A/B/C 신호는 pandas 헬퍼를 쓰지 않는 순수 파이썬 참조 계산과 대조한다.
"""
import sys
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import numpy as np
import pandas as pd
import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import indicators
import signals


def plain_sma(values, i, window):
    if i + 1 < window:
        return None
    part = values[i - window + 1:i + 1]
    return sum(part) / window


def plain_rsi(values, i, period=14):
    """Wilder 원식. verify_p2.py의 독립 참조와 같은 시드·재귀 순서."""
    if i < period:
        return None
    gains, losses = [], []
    for k in range(1, i + 1):
        delta = values[k] - values[k - 1]
        gains.append(max(delta, 0.0))
        losses.append(max(-delta, 0.0))
    avg_gain = sum(gains[:period]) / period
    avg_loss = sum(losses[:period]) / period
    for k in range(period, i):
        avg_gain = (avg_gain * (period - 1) + gains[k]) / period
        avg_loss = (avg_loss * (period - 1) + losses[k]) / period
    if avg_loss == 0:
        return 100.0
    return 100 - 100 / (1 + avg_gain / avg_loss)


def reference_abc(d):
    """A/B/C 판정을 행별 순수 파이썬으로 다시 계산한다."""
    closes = [float(v) for v in d["close"]]
    highs = [float(v) for v in d["high"]]
    lows = [float(v) for v in d["low"]]
    sma20 = [plain_sma(closes, i, 20) for i in range(len(d))]
    sma60 = [plain_sma(closes, i, 60) for i in range(len(d))]
    rsi = [plain_rsi(closes, i, 14) for i in range(len(d))]
    don_hi = [max(highs[i - 20:i]) if i >= 20 else None for i in range(len(d))]
    don_lo = [min(lows[i - 10:i]) if i >= 10 else None for i in range(len(d))]
    sig = pd.DataFrame({"A": "none", "B": "none", "C": "none"}, index=d.index)
    for i in range(len(d)):
        ready = all(v is not None and v == v
                    for v in (sma60[i], rsi[i], don_hi[i], don_lo[i]))
        if not ready:
            continue
        if i and sma20[i - 1] is not None and sma60[i - 1] is not None:
            if sma20[i - 1] <= sma60[i - 1] and sma20[i] > sma60[i]:
                sig.iloc[i, sig.columns.get_loc("A")] = "entry"
            if sma20[i - 1] >= sma60[i - 1] and sma20[i] < sma60[i]:
                sig.iloc[i, sig.columns.get_loc("A")] = "exit"
        if i and rsi[i - 1] is not None:
            if rsi[i - 1] <= 30 and rsi[i] > 30:
                sig.iloc[i, sig.columns.get_loc("B")] = "entry"
            if rsi[i - 1] >= 70 and rsi[i] < 70:
                sig.iloc[i, sig.columns.get_loc("B")] = "exit"
        if closes[i] > don_hi[i]:
            sig.iloc[i, sig.columns.get_loc("C")] = "entry"
        if closes[i] < don_lo[i]:
            sig.iloc[i, sig.columns.get_loc("C")] = "exit"
    return sig


@pytest.fixture
def daily():
    n = 240
    i = np.arange(n)
    base = 100.0 + 7.0 * np.sin(i / 9.0) + 3.0 * np.sin(i / 3.7)
    late = np.where(i < 90, 0.0,
                    np.where(i < 170, 0.5 * (i - 90), 40.0 - 0.6 * (i - 170)))
    close = base + late
    open_ = close + 0.4 * np.sin(i / 2.1)
    high = np.maximum(open_, close) + 0.9 + 0.3 * np.cos(i / 5.0)
    low = np.minimum(open_, close) - 0.8 - 0.2 * np.sin(i / 4.0)
    volume = 1000.0 + 200.0 * np.sin(i / 6.0)
    idx = pd.bdate_range("2023-01-02", periods=n)
    frame = pd.DataFrame({"t": idx.strftime("%Y-%m-%d"),
                          "open": np.round(open_, 4), "high": np.round(high, 4),
                          "low": np.round(low, 4), "close": np.round(close, 4),
                          "volume": volume})
    don_hi = frame["high"].shift(1).rolling(20, min_periods=20).max().to_numpy()
    frame.loc[frame["close"].to_numpy() > don_hi, "volume"] = 5000.0
    return frame


def test_frame_marks_and_state_match_independent_rules(daily):
    payload = signals.frame(daily, live=False)
    expected = reference_abc(daily)
    for key in ("A", "B", "C"):
        times = [(d, side) for d, side in zip(daily["t"], expected[key])
                 if side in ("entry", "exit")]
        assert times and [(row["time"], row["side"]) for row in payload["marks"][key]] == times
        assert [row[f"sig{key}"] for row in payload["state"]] == expected[key].tolist()
    assert {row["side"] for row in payload["marks"]["F"]} == {"entry", "exit"}


def test_published_indicator_names_and_nonfinite_rsi():
    import kr_p5
    for name in ("cross_up", "cross_down", "wilder_rsi"):
        assert getattr(indicators, name) is getattr(kr_p5, name) is getattr(signals, name)
    assert signals.atr_wilder is kr_p5.atr_wilder
    prices = pd.Series([3., 2., 5., 7., 0., np.nan, np.inf, 11., 6., 3., 5., 8., 12., 4., 5., 9., 13.])
    rsi = indicators.wilder_rsi(prices, 2)
    assert list(rsi.iloc[2:5]) == pytest.approx([75., 87.5, 19.444444444444443])
    assert rsi.iloc[5:].isna().all()


def test_daily_abc_export_does_not_require_volume(daily, tmp_path, monkeypatch):
    snap = tmp_path / 'data/snapshots/exp002'
    snap.mkdir(parents=True)
    out = tmp_path / 'indicators.csv'
    daily[['t', 'close', 'high', 'low']].rename(columns={'t': 'date'}).assign(symbol='SATL').to_csv(
        snap / 'ohlcv.csv', index=False)
    monkeypatch.setattr(indicators, 'ROOT', tmp_path)
    monkeypatch.setattr(indicators, 'OUT', out)
    indicators.main()
    exported = pd.read_csv(out)
    expected = reference_abc(daily)
    assert 'vol_ratio' not in exported and 'sigF' not in exported
    for key in ('A', 'B', 'C'):
        assert exported['sig' + key].tolist() == expected[key].tolist()


def test_weekly_aggregation_keeps_partial_week_label_and_order():
    rows = [
        ("2023-12-28", 10, 14, 9, 13, 100),
        ("2023-12-29", 13, 15, 12, 14, 200),
        ("2024-01-01", 20, 22, 19, 21, 300),
        ("2024-01-02", 21, 25, 20, 24, 400),
        ("2024-01-03", 24, 24, 18, 19, 500),
        ("2024-01-04", 19, 23, 18, 22, 600),
        ("2024-01-08", 30, 31, 29, 30, 700),
    ]
    d = pd.DataFrame(rows, columns=["t", "open", "high", "low", "close", "volume"])
    out = signals.to_weekly(d)
    assert list(out.columns) == ["dt", "open", "high", "low", "close", "volume", "t"]
    assert out["t"].tolist() == ["2023-12-29", "2024-01-05", "2024-01-12"]
    assert out[["open", "high", "low", "close", "volume"]].values.tolist() == [
        [10, 15, 9, 14, 300],
        [20, 25, 18, 22, 1800],
        [30, 31, 29, 30, 700],
    ]


def minute_frame(stamps, volume=10.0):
    i = np.arange(len(stamps))
    close = 100.0 + 0.3 * np.sin(i / 5.0) + 0.02 * i
    open_ = close + 0.05 * np.cos(i / 3.0)
    return pd.DataFrame({"Open": open_, "High": np.maximum(open_, close) + 0.1,
                         "Low": np.minimum(open_, close) - 0.1, "Close": close,
                         "Adj Close": close, "Volume": volume},
                        index=pd.DatetimeIndex(stamps))


def test_intraday_uses_session_origin_and_leaves_gaps_unfilled():
    stamps = []
    for day, start, skip in ((6, "09:00", ()), (7, "09:03", ()),
                             (8, "09:00", (4, 5, 6, 7, 8, 9))):
        begin = pd.Timestamp(f"2024-05-{day:02d} {start}", tz="Asia/Seoul")
        stamps.extend(begin + pd.Timedelta(minutes=k) for k in range(15)
                      if k not in skip)
    out = signals.to_intraday(minute_frame(stamps), "Asia/Seoul", 5)
    assert list(out.columns) == ["dt", "open", "high", "low", "close", "volume", "t"]
    labels = [datetime.fromtimestamp(t, ZoneInfo("Asia/Seoul")).strftime("%m-%d %H:%M")
              for t in out["t"]]
    assert labels == ["05-06 09:00", "05-06 09:05", "05-06 09:10",
                      "05-07 09:03", "05-07 09:08", "05-07 09:13",
                      "05-08 09:00", "05-08 09:10"]
    assert out["volume"].tolist() == [50.0, 50.0, 50.0, 50.0, 50.0, 50.0, 40.0, 50.0]
    assert out["t"].is_monotonic_increasing


def test_intraday_utc_day_boundary_and_empty_contract():
    begin = pd.Timestamp("2024-05-06 23:50", tz="UTC")
    stamps = [begin + pd.Timedelta(minutes=k) for k in range(20)]
    out = signals.to_intraday(minute_frame(stamps), "UTC", 30)
    assert out["volume"].tolist() == [100, 100]
    labels = [datetime.fromtimestamp(t, ZoneInfo("UTC")).strftime("%m-%d %H:%M")
              for t in out["t"]]
    assert labels == ["05-06 23:30", "05-07 00:00"]
    empty = pd.DataFrame(columns=["Open", "High", "Low", "Close", "Adj Close", "Volume"],
                         index=pd.DatetimeIndex([], tz="Asia/Seoul"))
    out = signals.to_intraday(empty, "Asia/Seoul", 5)
    assert len(out) == 0
    assert list(out.columns) == ["open", "high", "low", "close", "volume", "dt", "t"]
    with pytest.raises(ValueError, match="invalid-intraday-minutes"):
        signals.to_intraday(empty, "Asia/Seoul", 0)


@pytest.mark.parametrize("dates", [("2024-03-08", "2024-03-11"),
                                   ("2024-11-01", "2024-11-04")])
def test_intraday_respects_dst_local_session_times(dates):
    stamps, offsets = [], set()
    for day in dates:
        begin = pd.Timestamp(f"{day} 09:30", tz="America/New_York")
        offsets.add(begin.utcoffset())
        stamps.extend(begin + pd.Timedelta(minutes=k) for k in range(390))
    out = signals.to_intraday(minute_frame(stamps), "America/New_York", 60)
    assert len(out) == 14
    labels = [datetime.fromtimestamp(t, ZoneInfo("America/New_York")).strftime("%H:%M")
              for t in out["t"]]
    assert labels == ["09:30", "10:30", "11:30", "12:30", "13:30", "14:30", "15:30"] * 2
    assert len(offsets) == 2
    four_hour = signals.to_4h(minute_frame(stamps), "America/New_York")
    assert four_hour.equals(signals.to_intraday(minute_frame(stamps),
                                                "America/New_York", 240))


def test_kr_p5_csv_columns_and_signals_match_signals_frame(daily, tmp_path, monkeypatch):
    import kr_p5

    snap_dir = tmp_path / "snap"
    res_dir = tmp_path / "res"
    snap_dir.mkdir()
    res_dir.mkdir()
    snap = daily.assign(symbol="TEST")
    snap["date"] = pd.to_datetime(snap["t"])
    snap[["date", "symbol", "open", "high", "low", "close", "volume"]].to_csv(
        snap_dir / "ohlcv.csv", index=False)
    monkeypatch.setattr(kr_p5, "SNAP_DIR", snap_dir)
    monkeypatch.setattr(kr_p5, "RES", res_dir)
    monkeypatch.setattr(kr_p5, "TARGET", "TEST")
    monkeypatch.setattr(kr_p5, "STEM", "test")
    monkeypatch.setattr(kr_p5, "EVAL_START", "2023-06-01")
    monkeypatch.setitem(kr_p5.PROFILES, "test-gate", {"gate": True})
    monkeypatch.setitem(kr_p5.PROFILES, "test-no-gate", {})

    expected = reference_abc(daily)
    payload = signals.frame(daily, live=False)
    for exp, gate in (("test-gate", True), ("test-no-gate", False)):
        monkeypatch.setattr(kr_p5, "EXP", exp)
        out = kr_p5.indicators()
        columns = ["date", "close", "sma20", "sma60", "rsi14", "don_hi20",
                   "don_lo10", "atr14", "vol_ratio", "sigA", "sigB", "sigC"]
        columns = columns + (["sigF"] if gate else []) + ["in_eval"]
        assert list(out.columns) == columns
        assert out["date"].tolist() == daily["t"].tolist()
        for key in ("A", "B", "C"):
            assert out[f"sig{key}"].tolist() == expected[key].tolist()
        if gate:
            for side in ("entry", "exit"):
                assert (out.loc[out["sigF"] == side, "date"].tolist()
                        == [row["time"] for row in payload["marks"]["F"]
                            if row["side"] == side])
        else:
            assert "sigF" not in out.columns
