//! The indicators of a snapshot (DEC-002).
//!
//! The system computes them, exactly, and a provider reads the results
//! (DEC-003): no provider is relied on for arithmetic. Every function is
//! pure, over candles oldest first, and says `None` where the candles are
//! too few for an honest value.
//!
//! | Indicator | Says |
//! |---|---|
//! | EMA 20, EMA 50 | The trend, and where the price is against it |
//! | RSI 14 | How one-sided the last moves were |
//! | ATR 14 | How far the price moves in one candle, and that as a share of the price |
//! | MACD 12/26/9 | Momentum, and whether it grows or fades |
//! | Highest high, lowest low of 20 | The range the price is in |
//! | Volume against its average of 20 | Whether the last candle was traded more than usual |

use sea_orm::prelude::Decimal;
use serde_json::{Value, json};

use crate::exchange::Candle;

const EMA_FAST: usize = 20;
const EMA_SLOW: usize = 50;
const RSI: usize = 14;
const ATR: usize = 14;
const MACD: (usize, usize, usize) = (12, 26, 9);
const RANGE: usize = 20;

/// The decimal places of a value that is in the unit of the price. More
/// than a price of the exchange has.
const PRICE_PLACES: u32 = 10;

/// The decimal places of a value from 0 to 100, and of a ratio.
const SHARE_PLACES: u32 = 2;

fn mean(values: &[Decimal]) -> Option<Decimal> {
    let count = Decimal::from(values.len());
    (!values.is_empty()).then(|| values.iter().sum::<Decimal>() / count)
}

/// The exponential moving average of every value from the `period`th on.
/// The first is the plain average of the first `period` values.
fn ema_series(values: &[Decimal], period: usize) -> Vec<Decimal> {
    if period == 0 || values.len() < period {
        return Vec::new();
    }
    let steps = Decimal::from(period + 1);
    let mut average = mean(&values[..period]).expect("a period has values");
    let mut series = vec![average];
    for value in &values[period..] {
        // The weight of a value is 2 / (period + 1). Multiplied before it
        // is divided, so that nothing is rounded that need not be.
        average += (value - average) * Decimal::TWO / steps;
        series.push(average);
    }
    series
}

/// The exponential moving average of `values` over `period`.
pub fn ema(values: &[Decimal], period: usize) -> Option<Decimal> {
    ema_series(values, period).last().copied()
}

/// An average as Wilder smooths it: the plain average of the first `period`
/// values, then each new value with a weight of one in `period`.
fn smoothed(values: &[Decimal], period: usize) -> Option<Decimal> {
    if period == 0 || values.len() < period {
        return None;
    }
    let length = Decimal::from(period);
    let mut average = mean(&values[..period])?;
    for value in &values[period..] {
        average = (average * (length - Decimal::ONE) + value) / length;
    }
    Some(average)
}

/// The relative strength index of `closes` over `period`, from 0 to 100.
/// 50 where the price did not move at all.
pub fn rsi(closes: &[Decimal], period: usize) -> Option<Decimal> {
    let changes: Vec<Decimal> = closes.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let gains: Vec<Decimal> = changes
        .iter()
        .map(|change| (*change).max(Decimal::ZERO))
        .collect();
    let losses: Vec<Decimal> = changes
        .iter()
        .map(|change| (-*change).max(Decimal::ZERO))
        .collect();
    let (gain, loss) = (smoothed(&gains, period)?, smoothed(&losses, period)?);
    if gain.is_zero() && loss.is_zero() {
        return Some(Decimal::new(50, 0));
    }
    Some(Decimal::ONE_HUNDRED * gain / (gain + loss))
}

/// The average true range of `candles` over `period`, in the unit of the
/// price. The true range of a candle counts the gap from the close before
/// it.
pub fn atr(candles: &[Candle], period: usize) -> Option<Decimal> {
    let ranges: Vec<Decimal> = candles
        .windows(2)
        .map(|pair| {
            let (before, candle) = (&pair[0], &pair[1]);
            (candle.high - candle.low)
                .max((candle.high - before.close).abs())
                .max((candle.low - before.close).abs())
        })
        .collect();
    smoothed(&ranges, period)
}

/// The MACD of `closes`: the line, its signal and the difference of the
/// two. The line is the fast average less the slow one, and the signal is
/// the average of the line.
pub fn macd(
    closes: &[Decimal],
    (fast, slow, signal): (usize, usize, usize),
) -> Option<(Decimal, Decimal, Decimal)> {
    if fast == 0 || fast >= slow {
        return None;
    }
    let (fast_series, slow_series) = (ema_series(closes, fast), ema_series(closes, slow));
    // The slow series starts later. From there on the two are side by side.
    let lines: Vec<Decimal> = fast_series
        .iter()
        .skip(slow - fast)
        .zip(&slow_series)
        .map(|(fast, slow)| fast - slow)
        .collect();
    let line = *lines.last()?;
    let signal = ema(&lines, signal)?;
    Some((line, signal, line - signal))
}

/// The highest high and the lowest low of the last `count` candles.
pub fn range(candles: &[Candle], count: usize) -> Option<(Decimal, Decimal)> {
    let last = candles
        .len()
        .checked_sub(count)
        .map(|from| &candles[from..])?;
    let highest = last.iter().map(|candle| candle.high).max()?;
    let lowest = last.iter().map(|candle| candle.low).min()?;
    Some((highest, lowest))
}

/// The volume of the last candle as a multiple of the average volume of the
/// last `count` candles, that one included.
pub fn volume_ratio(candles: &[Candle], count: usize) -> Option<Decimal> {
    let last = candles
        .len()
        .checked_sub(count)
        .map(|from| &candles[from..])?;
    let volumes: Vec<Decimal> = last.iter().map(|candle| candle.volume).collect();
    let average = mean(&volumes)?;
    (!average.is_zero()).then(|| volumes[volumes.len() - 1] / average)
}

/// A value in the unit of the price, as a snapshot writes it.
fn price(value: Option<Decimal>) -> Value {
    written(value, PRICE_PLACES)
}

/// A value from 0 to 100, or a ratio, as a snapshot writes it.
fn share(value: Option<Decimal>) -> Value {
    written(value, SHARE_PLACES)
}

/// Text, so that the number stays exact wherever it is read (DB-006).
/// `null` where the candles are too few.
fn written(value: Option<Decimal>, places: u32) -> Value {
    match value {
        Some(value) => Value::String(value.round_dp(places).normalize().to_string()),
        None => Value::Null,
    }
}

/// Every indicator of `candles`, as a snapshot holds them.
pub fn of(candles: &[Candle]) -> Value {
    let closes: Vec<Decimal> = candles.iter().map(|candle| candle.close).collect();
    let last = closes.last().copied().filter(|close| !close.is_zero());
    let atr = atr(candles, ATR);
    let atr_percent = atr
        .zip(last)
        .map(|(atr, close)| Decimal::ONE_HUNDRED * atr / close);
    let macd = macd(&closes, MACD);
    let range = range(candles, RANGE);
    json!({
        "ema_20": price(ema(&closes, EMA_FAST)),
        "ema_50": price(ema(&closes, EMA_SLOW)),
        "rsi_14": share(rsi(&closes, RSI)),
        "atr_14": price(atr),
        "atr_14_percent_of_price": share(atr_percent),
        "macd_12_26_9": {
            "line": price(macd.map(|(line, _, _)| line)),
            "signal": price(macd.map(|(_, signal, _)| signal)),
            "histogram": price(macd.map(|(_, _, histogram)| histogram)),
        },
        "highest_high_20": price(range.map(|(highest, _)| highest)),
        "lowest_low_20": price(range.map(|(_, lowest)| lowest)),
        "volume_vs_average_20": share(volume_ratio(candles, RANGE)),
    })
}

#[cfg(test)]
pub mod tests {
    use chrono::{DateTime, TimeDelta, Utc};

    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn decimals(values: &[&str]) -> Vec<Decimal> {
        values.iter().map(|value| decimal(value)).collect()
    }

    /// A candle of 15 minutes, the `index`th from `start`.
    pub fn candle(
        start: DateTime<Utc>,
        index: i64,
        [open, high, low, close, volume]: [&str; 5],
    ) -> Candle {
        Candle {
            open_time: start + TimeDelta::minutes(15 * index),
            open: decimal(open),
            high: decimal(high),
            low: decimal(low),
            close: decimal(close),
            volume: decimal(volume),
        }
    }

    fn candles(rows: &[[&str; 5]]) -> Vec<Candle> {
        let start = DateTime::from_timestamp(1_797_897_600, 0).unwrap();
        let numbered = rows.iter().enumerate();
        numbered
            .map(|(index, row)| candle(start, index as i64, *row))
            .collect()
    }

    /// The first average is the plain one, and each value after it moves
    /// the average by 2 / (period + 1) of the way to it.
    #[test]
    fn the_ema_weights_the_latest_values_most() {
        // Average of 1, 2, 3 is 2. Then half of the way to 4, and to 5.
        assert_eq!(
            ema(&decimals(&["1", "2", "3", "4", "5"]), 3),
            Some(decimal("4"))
        );
        // Average of 10, 20 is 15. Then two thirds of the way to 30: 25.
        assert_eq!(ema(&decimals(&["10", "20", "30"]), 2), Some(decimal("25")));
        assert_eq!(ema(&decimals(&["7", "7", "7", "7"]), 3), Some(decimal("7")));
        assert_eq!(ema(&decimals(&["1", "2", "3"]), 3), Some(decimal("2")));
        // Too few values for the period.
        assert_eq!(ema(&decimals(&["1", "2"]), 3), None);
        assert_eq!(ema(&[], 3), None);
        assert_eq!(ema(&decimals(&["1"]), 0), None);
    }

    #[test]
    fn the_rsi_weighs_gains_against_losses() {
        // Only gains, only losses, and no move at all.
        assert_eq!(
            rsi(&decimals(&["1", "2", "3", "4"]), 3),
            Some(decimal("100"))
        );
        assert_eq!(rsi(&decimals(&["4", "3", "2", "1"]), 3), Some(decimal("0")));
        assert_eq!(
            rsi(&decimals(&["5", "5", "5", "5"]), 3),
            Some(decimal("50"))
        );
        // Changes +2, -1: the average gain is 1 and the average loss 0.5,
        // so 100 × 1 / 1.5.
        let value = rsi(&decimals(&["10", "12", "11"]), 2).unwrap();
        assert_eq!(value.round_dp(4), decimal("66.6667"));
        // One more change of +3, smoothed: the gain (1 + 3) / 2 = 2 and the
        // loss (0.5 + 0) / 2 = 0.25, so 100 × 2 / 2.25.
        let value = rsi(&decimals(&["10", "12", "11", "14"]), 2).unwrap();
        assert_eq!(value.round_dp(4), decimal("88.8889"));
        // A period needs one close more than it has changes.
        assert_eq!(rsi(&decimals(&["1", "2", "3"]), 3), None);
    }

    #[test]
    fn the_atr_counts_the_gap_from_the_close_before() {
        let candles = candles(&[
            ["10", "11", "9", "10", "1"],
            // Within itself 2. From the close before, 10: 2 up and 0 down.
            ["10", "12", "10", "11", "1"],
            // A gap up: within itself 1, but 4 above the close before.
            ["14", "15", "14", "15", "1"],
            // A gap down: within itself 2, but 5 below the close before.
            ["12", "12", "10", "11", "1"],
        ]);
        // True ranges 2, 4, 5. Over 2: (2 + 4) / 2 = 3, then (3 + 5) / 2.
        assert_eq!(atr(&candles, 2), Some(decimal("4")));
        assert_eq!(atr(&candles, 3).unwrap().round_dp(4), decimal("3.6667"));
        assert_eq!(atr(&candles, 4), None);
        assert_eq!(atr(&candles[..1], 1), None);
    }

    #[test]
    fn the_macd_is_the_fast_average_less_the_slow_one() {
        // No move: both averages are the price, so all three are nothing.
        let flat = decimals(&["5"; 8]);
        let zero = Decimal::ZERO;
        assert_eq!(macd(&flat, (2, 4, 3)), Some((zero, zero, zero)));
        // 1 to 6 with averages of 1 and 2 values and a signal of 2.
        // Fast is the value itself: 2, 3, 4, 5, 6 from the second value.
        // Slow: 1.5, then two thirds of the way each time: 2.5, 3.5, 4.5,
        // 5.5. The line is 0.5 throughout, and so is its average.
        let rising = decimals(&["1", "2", "3", "4", "5", "6"]);
        let (line, signal, histogram) = macd(&rising, (1, 2, 2)).unwrap();
        assert_eq!(line, decimal("0.5"));
        assert_eq!(signal, decimal("0.5"));
        assert_eq!(histogram, zero);
        // The slow average needs its period, and the signal its own on top.
        assert_eq!(macd(&decimals(&["1", "2"]), (1, 2, 2)), None);
        assert!(macd(&decimals(&["1", "2", "3"]), (1, 2, 2)).is_some());
        assert_eq!(macd(&rising, (2, 2, 2)), None);
    }

    #[test]
    fn the_range_and_the_volume_are_of_the_last_candles() {
        let candles = candles(&[
            ["1", "99", "1", "50", "1000"],
            ["50", "60", "40", "55", "10"],
            ["55", "70", "50", "65", "10"],
            ["65", "68", "45", "50", "40"],
        ]);
        assert_eq!(range(&candles, 3), Some((decimal("70"), decimal("40"))));
        assert_eq!(range(&candles, 4), Some((decimal("99"), decimal("1"))));
        assert_eq!(range(&candles, 5), None);
        // 40 against an average of (10 + 10 + 40) / 3 = 20.
        assert_eq!(volume_ratio(&candles, 3), Some(decimal("2")));
        assert_eq!(volume_ratio(&candles, 5), None);
        let untraded = self::candles(&[["1", "1", "1", "1", "0"], ["1", "1", "1", "1", "0"]]);
        assert_eq!(volume_ratio(&untraded, 2), None);
    }

    /// DEC-002, DEC-003: a snapshot holds every indicator as exact text, and
    /// `null` where the candles are too few.
    #[test]
    fn a_snapshot_holds_every_indicator_or_null() {
        let few = candles(&[["10", "11", "9", "10", "5"]; 3]);
        let indicators = of(&few);
        for name in [
            "ema_20",
            "ema_50",
            "rsi_14",
            "atr_14",
            "atr_14_percent_of_price",
            "highest_high_20",
            "lowest_low_20",
            "volume_vs_average_20",
        ] {
            assert_eq!(indicators[name], Value::Null, "{name}");
        }
        assert_eq!(indicators["macd_12_26_9"]["line"], Value::Null);

        // Sixty candles that do not move: every value is plain to see.
        let flat = candles(&[["100", "101", "99", "100", "5"]; 60]);
        assert_eq!(
            of(&flat),
            json!({
                "ema_20": "100",
                "ema_50": "100",
                "rsi_14": "50",
                "atr_14": "2",
                "atr_14_percent_of_price": "2",
                "macd_12_26_9": { "line": "0", "signal": "0", "histogram": "0" },
                "highest_high_20": "101",
                "lowest_low_20": "99",
                "volume_vs_average_20": "1",
            })
        );
        // Enough for the fast average and not for the slow one.
        let some = of(&flat[..30]);
        assert_eq!(some["ema_20"], "100");
        assert_eq!(some["ema_50"], Value::Null);
        assert_eq!(some["macd_12_26_9"]["line"], Value::Null);
        assert_eq!(of(&[])["rsi_14"], Value::Null);
    }
}
