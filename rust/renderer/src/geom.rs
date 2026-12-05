//! 화면 좌표 계산: 봉 인덱스 ↔ x, 가격 ↔ y, 보이는 범위, 캔들 몸통·꼬리 픽셀.
//!
//! **원본 대조 불가 표시**: lightweight-charts 내부의 `barSpacing → x`,
//! `price → y` 변환은 공개 API로 기록할 수 없다. 이 모듈의 식은 원본을 복제한
//! 것이 아니라 렌더러의 자체 결정이며, 검증은 결정성(같은 입력 두 번 → 같은 값)과
//! 기하 관계(순서·간격·단조성·0 허용오차 항등식)로 한다. 픽셀 단위 원본 일치는
//! 주장하지 않는다(README·VERIFICATION 참고).

use crate::frame::Candle;

/// 플롯 영역 여백(CSS px). y축 눈금은 오른쪽, x축 시간은 아래에 둔다.
pub const LEFT_MARGIN: f64 = 8.0;
pub const RIGHT_MARGIN: f64 = 64.0;
pub const TOP_MARGIN: f64 = 8.0;
pub const BOTTOM_MARGIN: f64 = 28.0;

/// 캔들 몸통 최대 폭(px).
pub const MAX_BODY_WIDTH: f64 = 24.0;

/// JavaScript `Math.round`와 같은 반올림. 0.5는 위로, -0.5는 -0으로 간다.
pub fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plot {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Plot {
    pub fn width(self) -> f64 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(self) -> f64 {
        (self.bottom - self.top).max(0.0)
    }
}

/// 캔버스 크기(CSS px)에서 플롯 사각형을 만든다. 너무 작은 캔버스에서는
/// 여백이 줄어들어 플롯이 0폭·0높이가 될 수 있다.
pub fn plot_rect(width: f64, height: f64) -> Plot {
    let left = LEFT_MARGIN;
    let top = TOP_MARGIN;
    let right = (width - RIGHT_MARGIN).max(left);
    let bottom = (height - BOTTOM_MARGIN).max(top);
    Plot {
        left,
        top,
        right,
        bottom,
    }
}

/// 봉 인덱스·확대 배율·오른쪽 여백을 담은 창.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub plot: Plot,
    pub candle_count: usize,
    pub bar_spacing: f64,
    /// 마지막 봉 오른쪽의 빈 칸 수(봉 폭 단위). 양수면 마지막 봉이 오른쪽에서
    /// 그만큼 안쪽에 있다. 음수는 마지막 봉이 오른쪽 밖으로 나간 상태(과거 구간).
    pub scroll_bars: f64,
}

impl Viewport {
    pub fn new(plot: Plot, candle_count: usize, bar_spacing: f64, scroll_bars: f64) -> Self {
        Viewport {
            plot,
            candle_count,
            bar_spacing,
            scroll_bars,
        }
    }

    /// 봉 인덱스(소수 허용)의 x 중심.
    ///
    /// `x(i) = plot.right - (n-1-i)*spacing - scroll*spacing`
    pub fn x_for_index(&self, index: f64) -> f64 {
        let last = self.candle_count as f64 - 1.0;
        self.plot.right - (last - index) * self.bar_spacing - self.scroll_bars * self.bar_spacing
    }

    /// x 좌표가 가리키는 봉 인덱스(소수). `x_for_index`의 역함수.
    pub fn index_for_x(&self, x: f64) -> f64 {
        if self.bar_spacing <= 0.0 {
            return 0.0;
        }
        let last = self.candle_count as f64 - 1.0;
        last - (self.plot.right - x) / self.bar_spacing + self.scroll_bars
    }

    /// 화면 안에 중심이 들어오는 정수 봉 인덱스 범위(포함). 봉이 없으면 `None`.
    pub fn visible_indices(&self) -> Option<(usize, usize)> {
        if self.candle_count == 0 || self.bar_spacing <= 0.0 {
            return None;
        }
        let first_float = self.index_for_x(self.plot.left).ceil();
        let last_float = self.index_for_x(self.plot.right).floor();
        let max_index = self.candle_count as f64 - 1.0;
        // 화면과 봉 구간이 아예 만나지 않으면 보이는 봉이 없다.
        if first_float > last_float || last_float < 0.0 || first_float > max_index {
            return None;
        }
        let first = first_float.max(0.0).min(max_index);
        let last = last_float.max(0.0).min(max_index);
        if first > last {
            return None;
        }
        Some((first as usize, last as usize))
    }

    pub fn x_range(&self) -> (f64, f64) {
        (self.plot.left, self.plot.right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisibleRange {
    pub first: usize,
    pub last: usize,
    pub count: usize,
    pub start_index: f64,
    pub end_index: f64,
}

impl VisibleRange {
    pub fn empty() -> Self {
        VisibleRange {
            first: 0,
            last: 0,
            count: 0,
            start_index: 0.0,
            end_index: 0.0,
        }
    }
}

pub fn visible_range(viewport: &Viewport) -> VisibleRange {
    match viewport.visible_indices() {
        Some((first, last)) => VisibleRange {
            first,
            last,
            count: last - first + 1,
            start_index: viewport.index_for_x(viewport.plot.left),
            end_index: viewport.index_for_x(viewport.plot.right),
        },
        None => VisibleRange::empty(),
    }
}

/// 자동 가격 범위. 보이는 봉의 저가 최솟값·고가 최댓값에 6% 여백을 둔다.
/// 유효 봉이 없거나 값이 비정상이면 (0, 1)로 고정한다(결정적 대체).
pub fn auto_price_bounds(candles: &[Candle], first: usize, last: usize) -> (f64, f64) {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    if !candles.is_empty() {
        let end = last.min(candles.len().saturating_sub(1));
        for candle in candles.iter().take(end + 1).skip(first) {
            let Some(ohlc) = &candle.ohlc else {
                continue;
            };
            if !ohlc.drawable() {
                continue;
            }
            min = min.min(ohlc.low);
            max = max.max(ohlc.high);
        }
    }
    normalize_price_bounds(min, max)
}

/// 0폭·비유한 범위를 결정적으로 넓힌다. 0 허용오차 시험은 이 함수의 출력이
/// `min < max`이고 유한임을 확인한다.
pub fn normalize_price_bounds(min: f64, max: f64) -> (f64, f64) {
    let (mut low, mut high) = if min.is_finite() && max.is_finite() {
        (min, max)
    } else if min.is_finite() {
        (min, min)
    } else if max.is_finite() {
        (max, max)
    } else {
        (0.0, 1.0)
    };
    if high < low {
        std::mem::swap(&mut low, &mut high);
    }
    let span = high - low;
    let pad = if span > 0.0 && span.is_finite() {
        span * 0.06
    } else {
        let relative = low.abs() * 0.02;
        if relative.is_finite() && relative > 0.0 {
            relative
        } else {
            1.0
        }
    };
    let mut padded_low = low - pad;
    let mut padded_high = high + pad;
    if !padded_low.is_finite() {
        padded_low = low;
    }
    if !padded_high.is_finite() {
        padded_high = high;
    }
    if padded_low.is_nan() || padded_high.is_nan() || padded_low >= padded_high {
        // 부동소수 언더플로·오버플로의 마지막 방어선. 조용한 NaN 대신 고정 폭.
        padded_low = low - 1.0;
        padded_high = high + 1.0;
    }
    (padded_low, padded_high)
}

/// 가격 → y. `min`은 플롯 아래, `max`는 플롯 위에 대응한다.
pub fn price_to_y(plot: Plot, min: f64, max: f64, price: f64) -> f64 {
    let span = max - min;
    if span <= 0.0 || !span.is_finite() {
        return plot.top + plot.height() * 0.5;
    }
    plot.top + (max - price) / span * plot.height()
}

/// y → 가격. `price_to_y`의 역함수.
pub fn y_to_price(plot: Plot, min: f64, max: f64, y: f64) -> f64 {
    let height = plot.height();
    if height <= 0.0 {
        return min;
    }
    let ratio = (y - plot.top) / height;
    max - ratio * (max - min)
}

/// 정수 픽셀 사각형. `x1`·`y1`은 배타 경계로 쓴다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn width(self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(self) -> f64 {
        self.y1 - self.y0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CandleShape {
    pub index: usize,
    pub x_center: f64,
    pub body: Rect,
    pub wick: Rect,
    pub up: bool,
}

/// 봉 폭에서 몸통 폭을 정한다. 확대 배율이 낮아도 최소 1px을 남긴다.
pub fn body_width(bar_spacing: f64) -> f64 {
    let raw = js_round(bar_spacing * 0.7);
    raw.clamp(1.0, MAX_BODY_WIDTH)
}

/// 캔들 하나의 몸통·꼬리 픽셀 사각형. 그릴 수 없는 봉은 `None`.
pub fn candle_shape(
    viewport: &Viewport,
    min: f64,
    max: f64,
    index: usize,
    candle: &Candle,
) -> Option<CandleShape> {
    let ohlc = candle.ohlc.as_ref().filter(|ohlc| ohlc.drawable())?;
    let plot = viewport.plot;
    if plot.width() <= 0.0 || plot.height() <= 0.0 {
        return None;
    }
    let x_center = viewport.x_for_index(index as f64);
    let width = body_width(viewport.bar_spacing);
    let body_x0 = js_round(x_center - width / 2.0);
    let mut body_x1 = js_round(x_center + width / 2.0);
    if body_x1 <= body_x0 {
        body_x1 = body_x0 + 1.0;
    }
    let y_open = price_to_y(plot, min, max, ohlc.open);
    let y_close = price_to_y(plot, min, max, ohlc.close);
    let top = y_open.min(y_close);
    let bottom = y_open.max(y_close);
    let body_y0 = js_round(top);
    let mut body_y1 = js_round(bottom);
    if body_y1 <= body_y0 {
        body_y1 = body_y0 + 1.0;
    }
    let wick_x = js_round(x_center);
    let y_high = price_to_y(plot, min, max, ohlc.high);
    let y_low = price_to_y(plot, min, max, ohlc.low);
    let wick_y0 = js_round(y_high.min(y_low));
    let mut wick_y1 = js_round(y_high.max(y_low));
    if wick_y1 <= wick_y0 {
        wick_y1 = wick_y0 + 1.0;
    }
    if !x_center.is_finite()
        || !body_x0.is_finite()
        || !body_y0.is_finite()
        || !body_y1.is_finite()
        || !wick_y0.is_finite()
        || !wick_y1.is_finite()
    {
        return None;
    }
    Some(CandleShape {
        index,
        x_center,
        body: Rect {
            x0: body_x0,
            y0: body_y0,
            x1: body_x1,
            y1: body_y1,
        },
        wick: Rect {
            x0: wick_x,
            y0: wick_y0,
            x1: wick_x + 1.0,
            y1: wick_y1,
        },
        up: ohlc.close >= ohlc.open,
    })
}

/// 주어진 배율에서 화면에 다 들어오도록 하는 기본 봉 간격.
pub fn fit_spacing(plot: Plot, candle_count: usize) -> f64 {
    if candle_count == 0 || plot.width() <= 0.0 {
        return 8.0;
    }
    let slots = candle_count as f64 + 4.0;
    (plot.width() / slots).clamp(0.5, 40.0)
}
