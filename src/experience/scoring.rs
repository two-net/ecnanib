//! The scoring rule (DXP-002): what a stance is worth, by the price move
//! that followed it.
//!
//! # Rule 1
//!
//! A cycle decides at the close of a candle. Its stances are scored once
//! the evaluation horizon has passed: `experience.horizon_candles` candles
//! of the agent's timeframe.
//!
//! - The **reference price** is the close of the candle that the cycle
//!   decided at, and the **horizon price** the close of the candle that ends
//!   the horizon.
//! - The **least move** is `experience.min_move_atr` times the average true
//!   range of the fourteen candles that end with the one the cycle decided
//!   at: the plain average of their true ranges, in the unit of the price.
//! - The price went **up** if the horizon price is above the reference price
//!   by the least move or more, **down** if it is below it by as much, and
//!   is **flat** otherwise.
//!
//! | Stance | Up | Down | Flat |
//! |---|---|---|---|
//! | Bullish | correct | incorrect | neutral |
//! | Bearish | incorrect | correct | neutral |
//! | Neutral | incorrect | incorrect | correct |
//!
//! So a neutral stance says that the price does not move, and is wrong
//! where it does.
//!
//! A proposal to open a position that the Risk Reviewer rejected is judged
//! by the same move (DXP-004): a long position would have won where the
//! price went up and lost where it went down, a short one the other way,
//! and neither where the price is flat. A proposal to close or to adjust is
//! not judged.
//!
//! Everything here is pure and exact. A rule that judges otherwise is a new
//! version: a score names the version that gave it.

use chrono::{DateTime, Utc};
use sea_orm::prelude::Decimal;

use crate::{
    agents::settings::written,
    config::ExperienceSettings,
    db::entity::{
        decision::Action,
        experience_score::{Outcome, Stance, WouldHave},
    },
    decisions::indicators,
    exchange::{Candle, Interval},
};

/// The version of the rule that this build scores by. A score names it.
pub const RULE_VERSION: i32 = 1;

/// How many candles the average true range is taken over: those that end
/// with the candle a cycle decided at.
pub const ATR_CANDLES: u32 = 14;

/// How many candles a score is made of, the last of them the one that ends
/// the horizon: those of the average true range, the one before them, whose
/// close the first true range counts from, and those of the horizon.
pub fn candles_needed(horizon: u32) -> u32 {
    ATR_CANDLES + 1 + horizon
}

/// What the price did over an evaluation horizon, and what counts as a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    /// The close of the candle that the cycle decided at.
    pub reference: Decimal,
    /// The close of the candle that ended the horizon.
    pub horizon: Decimal,
    /// The least difference of the two that counts as a move.
    pub min_move: Decimal,
}

/// Where the price went over an evaluation horizon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    /// It moved less than counts as a move.
    Flat,
}

impl Move {
    pub fn direction(&self) -> Direction {
        let change = self.horizon - self.reference;
        if change > Decimal::ZERO && change >= self.min_move {
            Direction::Up
        } else if change < Decimal::ZERO && -change >= self.min_move {
            Direction::Down
        } else {
            Direction::Flat
        }
    }
}

/// What the price did over the `horizon` candles after the candle that
/// closed at `close`, as `candles` tell it: those of `interval` that had
/// closed by the end of the horizon, oldest first.
///
/// None where they do not tell: the horizon has not passed, the pair has not
/// traded for long enough, or a candle is missing among the
/// [`candles_needed`].
pub fn measure(
    candles: &[Candle],
    interval: Interval,
    close: DateTime<Utc>,
    horizon: u32,
    min_move_atr: Decimal,
) -> Option<Move> {
    let length = interval.length();
    let needed = usize::try_from(candles_needed(horizon)).ok()?;
    let candles = candles.get(candles.len().checked_sub(needed)?..)?;
    let last = candles.last()?;
    let end = close + length * i32::try_from(horizon).ok()?;
    let in_a_row = candles
        .windows(2)
        .all(|pair| pair[0].open_time + length == pair[1].open_time);
    if last.open_time + length != end || !in_a_row {
        return None;
    }
    // The candles up to the one that the cycle decided at.
    let before = usize::try_from(ATR_CANDLES).ok()?;
    let until_decision = &candles[..=before];
    let decided_at = until_decision.last()?;
    let range = indicators::atr(until_decision, before)?;
    if decided_at.close <= Decimal::ZERO {
        return None;
    }
    Some(Move {
        reference: decided_at.close,
        horizon: last.close,
        min_move: (range * min_move_atr).normalize(),
    })
}

/// What `stance` is scored as, where the price went `direction`.
pub fn outcome(stance: Stance, direction: Direction) -> Outcome {
    match (stance, direction) {
        (Stance::Bullish, Direction::Up) | (Stance::Bearish, Direction::Down) => Outcome::Correct,
        (Stance::Bullish, Direction::Down) | (Stance::Bearish, Direction::Up) => Outcome::Incorrect,
        (Stance::Bullish | Stance::Bearish, Direction::Flat) => Outcome::Neutral,
        (Stance::Neutral, Direction::Flat) => Outcome::Correct,
        (Stance::Neutral, Direction::Up | Direction::Down) => Outcome::Incorrect,
    }
}

/// What a rejected proposal of `action` would have come to, where the price
/// went `direction` (DXP-004). None for an action that opens no position:
/// it is not judged.
pub fn would_have(action: Action, direction: Direction) -> Option<WouldHave> {
    let with_it = match action {
        Action::OpenLong => Direction::Up,
        Action::OpenShort => Direction::Down,
        Action::Close | Action::Adjust | Action::Hold => return None,
    };
    Some(match direction {
        Direction::Flat => WouldHave::Neither,
        direction if direction == with_it => WouldHave::Won,
        _ => WouldHave::Lost,
    })
}

/// The rule as the settings make it, in words: for a person who reads a
/// report, and for a model that reads its record.
pub fn in_words(settings: &ExperienceSettings) -> String {
    let passed = match settings.horizon_candles.get() {
        1 => "the next candle has closed".to_owned(),
        candles => format!("the next {candles} candles have closed"),
    };
    let judged = if settings.min_move_atr > Decimal::ZERO {
        format!(
            "A bullish or a bearish stance is correct if the price moved that way by at least \
             {} times the average true range of the {ATR_CANDLES} candles before the decision, \
             incorrect if it moved the other way by as much, and neither if it moved less. A \
             neutral stance is correct if the price moved less than that, and incorrect \
             otherwise.",
            written(settings.min_move_atr)
        )
    } else {
        "A bullish or a bearish stance is correct if the price moved that way, incorrect if it \
         moved the other way, and neither if it did not move. A neutral stance is correct if the \
         price did not move, and incorrect otherwise."
            .to_owned()
    };
    format!(
        "A stance is scored against the close of the candle that it was decided at, once \
         {passed}. {judged}"
    )
}

#[cfg(test)]
pub mod tests {
    use chrono::{TimeDelta, TimeZone};

    use super::*;
    use crate::testutil;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// The close of the candle that the cycles of these tests decide at.
    pub fn close() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// The candles of `interval` that a score of the cycle at `close` is
    /// made of, with a horizon of `after.len()` candles: fifteen that close
    /// at `reference` with a true range of `range` each, and one for each of
    /// `after`, which closes there.
    pub fn candles(
        interval: Interval,
        close: DateTime<Utc>,
        reference: &str,
        range: &str,
        after: &[&str],
    ) -> Vec<Candle> {
        let (reference, half) = (decimal(reference), decimal(range) / Decimal::TWO);
        let length = interval.length();
        let candle = |open_time, close: Decimal, high: Decimal, low: Decimal| Candle {
            open_time,
            open: reference,
            high,
            low,
            close,
            volume: Decimal::ONE,
        };
        let before = i32::try_from(ATR_CANDLES).unwrap() + 1;
        let mut candles: Vec<Candle> = (0..before)
            .map(|index| {
                let open_time = close - length * (before - index);
                candle(open_time, reference, reference + half, reference - half)
            })
            .collect();
        for (index, price) in after.iter().enumerate() {
            let price = decimal(price);
            let open_time = close + length * i32::try_from(index).unwrap();
            let (high, low) = (price.max(reference), price.min(reference));
            candles.push(candle(open_time, price, high, low));
        }
        candles
    }

    fn moved(horizon: &str) -> Move {
        // A true range of 100, of which half counts as a move.
        let candles = candles(
            Interval::H1,
            close(),
            "50000",
            "100",
            &["50010", "49990", "50020", horizon],
        );
        measure(&candles, Interval::H1, close(), 4, decimal("0.5")).unwrap()
    }

    /// DXP-002: the two closes, and the least move from the candles before
    /// the decision.
    #[test]
    fn a_move_is_measured_from_the_decision_candle_to_the_end_of_the_horizon() {
        let measured = moved("50600");
        assert_eq!(
            measured,
            Move {
                reference: decimal("50000"),
                horizon: decimal("50600"),
                min_move: decimal("50"),
            }
        );
        assert_eq!(measured.direction(), Direction::Up);
        assert_eq!(moved("49400").direction(), Direction::Down);
        assert_eq!(moved("50000").direction(), Direction::Flat);
        // The least move is a move, and less is none.
        assert_eq!(moved("50050").direction(), Direction::Up);
        assert_eq!(moved("50049.9").direction(), Direction::Flat);
        assert_eq!(moved("49950").direction(), Direction::Down);
        assert_eq!(moved("49950.1").direction(), Direction::Flat);
        assert_eq!(candles_needed(4), 19);
    }

    /// With no least move, every move counts. A price that ends where it
    /// was has not moved.
    #[test]
    fn any_move_counts_where_the_least_move_is_none() {
        let after = |horizon| candles(Interval::M15, close(), "50000", "100", &[horizon]);
        let direction = |horizon| {
            let measured = measure(&after(horizon), Interval::M15, close(), 1, Decimal::ZERO);
            measured.unwrap().direction()
        };
        assert_eq!(direction("50000.1"), Direction::Up);
        assert_eq!(direction("49999.9"), Direction::Down);
        assert_eq!(direction("50000"), Direction::Flat);
    }

    /// The true range counts the gap from the close before: candles that do
    /// not overlap have a range all the same.
    #[test]
    fn the_least_move_is_of_the_true_range() {
        let mut candles = candles(Interval::H1, close(), "100", "0", &["103"]);
        // Each candle is a point, 2 above the one before it.
        for (index, candle) in candles.iter_mut().enumerate().take(15) {
            let price = Decimal::from(2 * index);
            (candle.high, candle.low, candle.close) = (price, price, price);
        }
        let measured = measure(&candles, Interval::H1, close(), 1, Decimal::ONE).unwrap();
        assert_eq!(measured.min_move, decimal("2"));
        assert_eq!(measured.reference, decimal("28"));
    }

    /// A score needs every candle: nothing is made up for one that is
    /// missing.
    #[test]
    fn nothing_is_measured_from_candles_that_do_not_tell() {
        let all = candles(Interval::H1, close(), "50000", "100", &["1", "2", "3", "4"]);
        let half = decimal("0.5");
        let measured = |candles: &[Candle], horizon| {
            measure(candles, Interval::H1, close(), horizon, half).is_some()
        };
        assert!(measured(&all, 4));
        // The horizon has not passed.
        assert!(!measured(&all[..18], 4));
        assert!(measured(&all[..18], 3));
        // The pair has not traded for long enough.
        assert!(!measured(&all[1..], 4));
        assert!(!measured(&[], 4));
        // A candle is missing among them.
        let mut gap = all.clone();
        gap.remove(7);
        gap.insert(0, all[0].clone());
        assert!(!measured(&gap, 4));
        // They are the candles of another close.
        let later = close() + TimeDelta::hours(1);
        assert!(measure(&all, Interval::H1, later, 4, half).is_none());
        // More than are needed: the last of them are taken.
        let mut more = vec![all[0].clone(), all[0].clone()];
        more.extend(all.iter().cloned());
        assert!(measured(&more, 4));
    }

    /// DXP-002: the table of rule 1.
    #[test]
    fn a_stance_is_scored_by_where_the_price_went() {
        use Direction::{Down, Flat, Up};
        use Outcome::{Correct, Incorrect, Neutral};
        let scored = |stance| [Up, Down, Flat].map(|direction| outcome(stance, direction));
        assert_eq!(scored(Stance::Bullish), [Correct, Incorrect, Neutral]);
        assert_eq!(scored(Stance::Bearish), [Incorrect, Correct, Neutral]);
        assert_eq!(scored(Stance::Neutral), [Incorrect, Incorrect, Correct]);
        assert_eq!(RULE_VERSION, 1);
    }

    /// DXP-004: a rejected proposal to open a position would have won where
    /// the price went its way.
    #[test]
    fn a_rejected_proposal_is_judged_by_the_same_move() {
        use Direction::{Down, Flat, Up};
        use WouldHave::{Lost, Neither, Won};
        let judged = |action| [Up, Down, Flat].map(|direction| would_have(action, direction));
        assert_eq!(judged(Action::OpenLong), [Won, Lost, Neither].map(Some));
        assert_eq!(judged(Action::OpenShort), [Lost, Won, Neither].map(Some));
        for action in [Action::Close, Action::Adjust, Action::Hold] {
            assert_eq!(judged(action), [None; 3], "{action:?}");
        }
    }

    /// The rule is told as the settings make it.
    #[test]
    fn the_rule_is_told_with_its_settings() {
        let settings = testutil::settings().experience;
        assert_eq!(
            in_words(&settings),
            "A stance is scored against the close of the candle that it was decided at, once the \
             next 4 candles have closed. A bullish or a bearish stance is correct if the price \
             moved that way by at least 0.5 times the average true range of the 14 candles \
             before the decision, incorrect if it moved the other way by as much, and neither if \
             it moved less. A neutral stance is correct if the price moved less than that, and \
             incorrect otherwise."
        );
        let text = testutil::config_text()
            .replace("horizon_candles = 4", "horizon_candles = 1")
            .replace("min_move_atr = 0.5", "min_move_atr = 0");
        let settings = crate::config::Settings::parse(&text).unwrap().experience;
        assert_eq!(
            in_words(&settings),
            "A stance is scored against the close of the candle that it was decided at, once the \
             next candle has closed. A bullish or a bearish stance is correct if the price moved \
             that way, incorrect if it moved the other way, and neither if it did not move. A \
             neutral stance is correct if the price did not move, and incorrect otherwise."
        );
    }
}
