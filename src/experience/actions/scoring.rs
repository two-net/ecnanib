//! The action rule (ACX-003 to ACX-005, ACX-012): what the price did after a
//! decision, and what the action that the Strategist proposed is worth by
//! it.
//!
//! # Rule 4
//!
//! An action is judged by its direction and its timing alone. The prices of
//! a proposal are judged by the rule of
//! [`entries::measuring`](crate::experience::entries::measuring).
//!
//! ## What the price did
//!
//! A cycle decides at the close of a candle, at the price that its snapshot
//! holds. What the price did next is classified once the evaluation horizon
//! has passed: `experience.horizon_candles` candles of the agent's
//! timeframe (DXP-002).
//!
//! - A **decisive move** is `experience.decisive_move_atr` times the
//!   volatility measure in the snapshot of the cycle, from the price at the
//!   decision: the average true range of the fourteen candles of the agent's
//!   timeframe before it.
//! - The price is read from the candles that an entry is measured from:
//!   `experience.measure_interval` names their length for each timeframe
//!   (ENX-002). Those that open at the decision or after it, within the
//!   horizon, are walked in their order. The first that reaches the price
//!   at the decision plus a decisive move went **up first**, the first that
//!   reaches it minus one went **down first**. If none does, **neither**
//!   came.
//! - The **furthest** that the price went above the price at the decision in
//!   the horizon, and the furthest below it, are kept beside it. Each is 0
//!   if the price never did.
//! - A decision whose snapshot holds no volatility measure above 0, or no
//!   price above 0, is not judged.
//!
//! ## What an action is worth
//!
//! An action is scored by where it leaves the agent ([`Leaves`]), on what
//! the agent held when it was decided:
//!
//! | The action leaves the agent | Up first | Down first | Neither |
//! |---|---|---|---|
//! | Long: it opens a long position, or holds or adjusts one | correct | incorrect | neutral |
//! | Short: it opens a short position, or holds or adjusts one | incorrect | correct | neutral |
//! | Out of a long position: it closes one | incorrect | correct | neutral |
//! | Out of a short position: it closes one | correct | incorrect | neutral |
//! | With no position, on Spot: it holds without one | incorrect | correct | correct |
//! | With no position, on Futures: it holds without one | incorrect | incorrect | correct |
//!
//! So a close is right where the price then went against the position that
//! it closed, and to hold no position is wrong where the price then went a
//! way that the agent could have opened a position in: up on Spot, up or
//! down on Futures (ACX-004, ACX-005).
//!
//! An action that does not fit what the agent held, such as to close with
//! no position, is no valid proposal and is not scored (ACX-002).
//!
//! ## Two moves in one candle
//!
//! A candle does not tell which of two prices it reached first. Where one
//! candle reaches a decisive move both ways, the move that scores the
//! proposed action lower counts as first, and the move down where both
//! score it the same. The classification is then flagged as ambiguous
//! (ENX-003).
//!
//! ## References
//!
//! Three references are scored on the same decisions by the same table
//! (ACX-012): never to hold a position, which leaves the agent with none at
//! every decision, always to be long, and on Futures always to be short.
//! Each takes its own lower score where a classification is ambiguous
//! ([`reference`]).
//!
//! # Versions
//!
//! Everything here is pure and exact, and nothing asks a provider (DEC-003).
//! A rule that judges otherwise is a new version: an action record names
//! the version that classified and scored it, and keeps none of the candles
//! (ENX-005, DB-005).

use chrono::{DateTime, Utc};
use sea_orm::prelude::Decimal;

use crate::{
    agents::settings::written,
    config::ExperienceSettings,
    db::entity::{
        action_record::{FirstMove, Situation},
        decision::Action,
        experience_score::Outcome,
    },
    exchange::{Candle, MarketType},
};

/// The version of the rule that this build classifies and scores by. An
/// action record names it.
pub const RULE_VERSION: i32 = 1;

/// Which decisive move the candles of a horizon tell of first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum First {
    Up,
    Down,
    /// The horizon passed before either.
    Neither,
    /// One candle reached both, before any reached one.
    Both,
}

/// What the candles of an evaluation horizon tell of the price after a
/// decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub first: First,
    /// The furthest that the price went above the price at the decision,
    /// and below it. 0 if it never did.
    pub furthest_up: Decimal,
    pub furthest_down: Decimal,
}

/// How far the price must go from the price at a decision for the move to
/// be decisive, where `volatility` is the volatility measure of the
/// decision. None where there is none above 0: then nothing is judged.
pub fn decisive(volatility: Option<Decimal>, settings: &ExperienceSettings) -> Option<Decimal> {
    let volatility = volatility.filter(|volatility| *volatility > Decimal::ZERO)?;
    Some((volatility * settings.decisive_move_atr).normalize())
}

/// What `candles` tell of the price after a decision at `price`: those that
/// open at `decided_at` or after it and before `end`, the oldest first. A
/// move of `decisive` or more from the price is decisive.
///
/// None where no candle of that time is among them.
pub fn seen(
    candles: &[Candle],
    (decided_at, end): (DateTime<Utc>, DateTime<Utc>),
    price: Decimal,
    decisive: Decimal,
) -> Option<Seen> {
    let counted = |candle: &&Candle| candle.open_time >= decided_at && candle.open_time < end;
    let mut seen: Option<Seen> = None;
    for candle in candles.iter().filter(counted) {
        let seen = seen.get_or_insert(Seen {
            first: First::Neither,
            furthest_up: Decimal::ZERO,
            furthest_down: Decimal::ZERO,
        });
        seen.furthest_up = seen.furthest_up.max(candle.high - price);
        seen.furthest_down = seen.furthest_down.max(price - candle.low);
        if seen.first != First::Neither {
            continue;
        }
        let up = candle.high >= price + decisive;
        let down = candle.low <= price - decisive;
        seen.first = match (up, down) {
            (true, true) => First::Both,
            (true, false) => First::Up,
            (false, true) => First::Down,
            (false, false) => First::Neither,
        };
    }
    seen
}

/// Where an action leaves an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaves {
    /// In a long position: it opens one, or holds or adjusts one.
    Long,
    /// In a short position, likewise.
    Short,
    /// Out of the long position that it closes.
    OutOfLong,
    /// Out of the short position that it closes.
    OutOfShort,
    /// With no position, as before: it holds without one.
    Flat,
}

impl Leaves {
    /// Where `action` leaves an agent in `situation`. None where the action
    /// does not fit the situation: it is no valid proposal (ACX-002).
    pub fn of(action: Action, situation: Situation) -> Option<Self> {
        match (action, situation) {
            (Action::OpenLong, Situation::NoPosition) => Some(Self::Long),
            (Action::OpenShort, Situation::NoPosition) => Some(Self::Short),
            (Action::Hold | Action::Adjust, Situation::Long) => Some(Self::Long),
            (Action::Hold | Action::Adjust, Situation::Short) => Some(Self::Short),
            (Action::Close, Situation::Long) => Some(Self::OutOfLong),
            (Action::Close, Situation::Short) => Some(Self::OutOfShort),
            (Action::Hold, Situation::NoPosition) => Some(Self::Flat),
            (Action::OpenLong | Action::OpenShort, Situation::Long | Situation::Short)
            | (Action::Close | Action::Adjust, Situation::NoPosition) => None,
        }
    }
}

/// What an action that leaves an agent on `market` as `leaves` says is
/// scored as, where the decisive move `first` came first (ACX-004, ACX-005).
pub fn outcome(leaves: Leaves, market: MarketType, first: FirstMove) -> Outcome {
    match (leaves, first) {
        (Leaves::Long | Leaves::OutOfShort, FirstMove::Up)
        | (Leaves::Short | Leaves::OutOfLong, FirstMove::Down) => Outcome::Correct,
        (Leaves::Long | Leaves::OutOfShort, FirstMove::Down)
        | (Leaves::Short | Leaves::OutOfLong, FirstMove::Up) => Outcome::Incorrect,
        (
            Leaves::Long | Leaves::Short | Leaves::OutOfLong | Leaves::OutOfShort,
            FirstMove::Neither,
        ) => Outcome::Neutral,
        // The agent could have opened a long position.
        (Leaves::Flat, FirstMove::Up) => Outcome::Incorrect,
        // And a short one on Futures alone.
        (Leaves::Flat, FirstMove::Down) => match market {
            MarketType::Spot => Outcome::Correct,
            MarketType::Futures => Outcome::Incorrect,
        },
        (Leaves::Flat, FirstMove::Neither) => Outcome::Correct,
    }
}

/// The order of the scores: the lowest first.
fn rank(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Incorrect => 0,
        Outcome::Neutral => 1,
        Outcome::Correct => 2,
    }
}

/// What an action is classified and scored as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judged {
    pub first_move: FirstMove,
    /// Whether one candle reached both decisive moves, so that the one that
    /// scores the action lower was counted as first (ENX-003).
    pub ambiguous: bool,
    pub outcome: Outcome,
}

/// Classifies what `first` tells and scores an action that leaves an agent
/// on `market` as `leaves` says (ACX-003 to ACX-005).
pub fn judge(leaves: Leaves, market: MarketType, first: First) -> Judged {
    let scored = |first_move, ambiguous| Judged {
        first_move,
        ambiguous,
        outcome: outcome(leaves, market, first_move),
    };
    match first {
        First::Up => scored(FirstMove::Up, false),
        First::Down => scored(FirstMove::Down, false),
        First::Neither => scored(FirstMove::Neither, false),
        First::Both => {
            let (up, down) = (scored(FirstMove::Up, true), scored(FirstMove::Down, true));
            if rank(up.outcome) < rank(down.outcome) {
                up
            } else {
                down
            }
        }
    }
}

/// What a reference that leaves an agent on `market` as `leaves` says at
/// every decision is scored as at one that was classified as `first_move`
/// (ACX-012). Where the classification is `ambiguous`, one candle reached
/// both decisive moves, and the reference takes the lower of its two
/// scores, as the proposed action did.
pub fn reference(
    leaves: Leaves,
    market: MarketType,
    first_move: FirstMove,
    ambiguous: bool,
) -> Outcome {
    if !ambiguous {
        return outcome(leaves, market, first_move);
    }
    judge(leaves, market, First::Both).outcome
}

/// The rule as the settings make it, in words: for a person who reads a
/// report, and for a model that reads its record.
pub fn in_words(settings: &ExperienceSettings) -> String {
    let horizon = match settings.horizon_candles.get() {
        1 => "the next candle".to_owned(),
        candles => format!("the next {candles} candles"),
    };
    format!(
        "An action is scored by which way the price went first by {} times the volatility \
         measure of its decision, from the price at the decision, within {horizon} of the \
         agent's timeframe. An action that leaves the agent long is correct if that was up, \
         incorrect if it was down, and neither if the price went neither way that far. One \
         that leaves it short is scored the other way round. To close a position is correct if \
         the price then went against that position, and incorrect if it went in its favor. To \
         hold with no position is incorrect if the price went a way that the agent could have \
         opened a position in, up on Spot and up or down on Futures, and correct otherwise.",
        written(settings.decisive_move_atr)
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

    /// The close that the cycles of these tests decide at.
    pub fn close() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// One-minute candles from `from` on, each with the high and the low
    /// that `ranges` gives it.
    pub fn candles(from: DateTime<Utc>, ranges: &[(&str, &str)]) -> Vec<Candle> {
        let minute = TimeDelta::minutes(1);
        ranges
            .iter()
            .zip(0..)
            .map(|((high, low), index)| {
                let (high, low) = (decimal(high), decimal(low));
                let middle = (high + low) / Decimal::TWO;
                Candle {
                    open_time: from + minute * index,
                    open: middle,
                    high,
                    low,
                    close: middle,
                    volume: Decimal::ONE,
                }
            })
            .collect()
    }

    fn horizon() -> (DateTime<Utc>, DateTime<Utc>) {
        (close(), close() + TimeDelta::minutes(4))
    }

    /// ACX-003: a decisive move is a multiple of the volatility measure of
    /// the decision. Without a measure above 0 there is none.
    #[test]
    fn a_decisive_move_is_a_multiple_of_the_volatility() {
        let settings = testutil::settings().experience;
        assert_eq!(settings.decisive_move_atr, Decimal::ONE);
        assert_eq!(
            decisive(Some(decimal("412.50")), &settings),
            Some(decimal("412.5"))
        );
        for none in [None, Some(Decimal::ZERO), Some(decimal("-1"))] {
            assert_eq!(decisive(none, &settings), None);
        }
        let text =
            testutil::config_text().replace("decisive_move_atr = 1", "decisive_move_atr = 1.5");
        let settings = crate::config::Settings::parse(&text).unwrap().experience;
        assert_eq!(
            decisive(Some(decimal("400")), &settings),
            Some(decimal("600"))
        );
    }

    /// ACX-003: the first candle that reaches a decisive move from the price
    /// at the decision decides, and the furthest that the price went either
    /// way in the horizon is kept.
    #[test]
    fn the_first_decisive_move_of_the_horizon_is_told() {
        let (price, decisive) = (decimal("50000"), decimal("500"));
        let told = |ranges: &[(&str, &str)]| {
            seen(&candles(close(), ranges), horizon(), price, decisive).unwrap()
        };

        // Up in the second candle, and down only after it.
        let up = told(&[
            ("50200", "49900"),
            ("50500", "50100"),
            ("50300", "49400"),
            ("49800", "49600"),
        ]);
        assert_eq!(
            up,
            Seen {
                first: First::Up,
                furthest_up: decimal("500"),
                furthest_down: decimal("600"),
            }
        );
        // Down first. A move is decisive once it is reached, and not before.
        let down = told(&[("50499.9", "49500"), ("50900", "50000")]);
        assert_eq!(down.first, First::Down);
        assert_eq!(down.furthest_up, decimal("900"));
        assert_eq!(down.furthest_down, decimal("500"));
        // Neither: the price stayed within a decisive move of where it was.
        let neither = told(&[("50499.9", "49500.1"), ("50100", "49900")]);
        assert_eq!(neither.first, First::Neither);
        assert_eq!(neither.furthest_up, decimal("499.9"));
        assert_eq!(neither.furthest_down, decimal("499.9"));
        // The price never went above where it was: 0, and not below it.
        let below = told(&[("49990", "49800")]);
        assert_eq!(below.furthest_up, Decimal::ZERO);
        assert_eq!(below.furthest_down, decimal("200"));
        // One candle reaches both, before any reaches one.
        let both = told(&[("50100", "49900"), ("50600", "49400"), ("51000", "50000")]);
        assert_eq!(both.first, First::Both);
        // After one was reached, a candle that reaches both changes nothing.
        let up_then_both = told(&[("50600", "49900"), ("50600", "49400")]);
        assert_eq!(up_then_both.first, First::Up);
    }

    /// ACX-003: only the candles of the horizon count, and without one of
    /// them nothing is told.
    #[test]
    fn only_the_candles_of_the_horizon_count() {
        let (price, decisive) = (decimal("50000"), decimal("500"));
        // The candle before the decision and the one after the horizon both
        // went far. Those between did not.
        let before = close() - TimeDelta::minutes(1);
        let held = candles(
            before,
            &[
                ("52000", "48000"),
                ("50100", "49900"),
                ("50100", "49900"),
                ("50100", "49900"),
                ("50200", "49900"),
                ("52000", "48000"),
            ],
        );
        let told = seen(&held, horizon(), price, decisive).unwrap();
        assert_eq!(
            told,
            Seen {
                first: First::Neither,
                furthest_up: decimal("200"),
                furthest_down: decimal("100"),
            }
        );
        // No candle of the horizon is held.
        assert_eq!(seen(&held[..1], horizon(), price, decisive), None);
        assert_eq!(seen(&[], horizon(), price, decisive), None);
    }

    /// ACX-002: an action that does not fit what the agent held leaves it
    /// nowhere, and is not scored.
    #[test]
    fn an_action_leaves_the_agent_somewhere_where_it_fits() {
        use Action::{Adjust, Close, Hold, OpenLong, OpenShort};
        use Situation::{Long, NoPosition, Short};

        for (action, situation, leaves) in [
            (OpenLong, NoPosition, Some(Leaves::Long)),
            (OpenShort, NoPosition, Some(Leaves::Short)),
            (Hold, NoPosition, Some(Leaves::Flat)),
            (Close, NoPosition, None),
            (Adjust, NoPosition, None),
            (Hold, Long, Some(Leaves::Long)),
            (Adjust, Long, Some(Leaves::Long)),
            (Close, Long, Some(Leaves::OutOfLong)),
            (OpenLong, Long, None),
            (OpenShort, Long, None),
            (Hold, Short, Some(Leaves::Short)),
            (Adjust, Short, Some(Leaves::Short)),
            (Close, Short, Some(Leaves::OutOfShort)),
            (OpenLong, Short, None),
            (OpenShort, Short, None),
        ] {
            assert_eq!(
                Leaves::of(action, situation),
                leaves,
                "{action:?} {situation:?}"
            );
            // The rule and the record agree on what fits.
            assert_eq!(
                leaves.is_some(),
                situation.fits(action),
                "{action:?} {situation:?}"
            );
        }
    }

    /// ACX-004, ACX-005: the table of the rule, on both markets.
    #[test]
    fn an_action_is_scored_by_the_first_decisive_move() {
        use FirstMove::{Down, Neither, Up};
        use Outcome::{Correct, Incorrect, Neutral};

        for market in MarketType::ALL {
            for (leaves, up, down) in [
                (Leaves::Long, Correct, Incorrect),
                (Leaves::Short, Incorrect, Correct),
                (Leaves::OutOfLong, Incorrect, Correct),
                (Leaves::OutOfShort, Correct, Incorrect),
            ] {
                assert_eq!(outcome(leaves, market, Up), up, "{leaves:?}");
                assert_eq!(outcome(leaves, market, Down), down, "{leaves:?}");
                assert_eq!(outcome(leaves, market, Neither), Neutral, "{leaves:?}");
            }
            // To hold no position is never neither.
            assert_eq!(outcome(Leaves::Flat, market, Up), Incorrect);
            assert_eq!(outcome(Leaves::Flat, market, Neither), Correct);
        }
        // A move down is one that only a Futures agent could have taken.
        assert_eq!(outcome(Leaves::Flat, MarketType::Spot, Down), Correct);
        assert_eq!(outcome(Leaves::Flat, MarketType::Futures, Down), Incorrect);
    }

    /// ACX-003, ENX-003: where one candle reaches both decisive moves, the
    /// one that scores the proposed action lower counts as first, and the
    /// classification is flagged.
    #[test]
    fn an_ambiguous_candle_counts_against_the_action() {
        use FirstMove::{Down, Up};

        let spot = MarketType::Spot;
        for (leaves, market, first_move, outcome) in [
            (Leaves::Long, spot, Down, Outcome::Incorrect),
            (Leaves::Short, MarketType::Futures, Up, Outcome::Incorrect),
            (Leaves::OutOfLong, spot, Up, Outcome::Incorrect),
            (
                Leaves::OutOfShort,
                MarketType::Futures,
                Down,
                Outcome::Incorrect,
            ),
            (Leaves::Flat, spot, Up, Outcome::Incorrect),
            // Both score it the same: the move down.
            (Leaves::Flat, MarketType::Futures, Down, Outcome::Incorrect),
        ] {
            let judged = judge(leaves, market, First::Both);
            let expected = Judged {
                first_move,
                ambiguous: true,
                outcome,
            };
            assert_eq!(judged, expected, "{leaves:?} {market:?}");
        }
        // What one move alone tells is not ambiguous.
        assert_eq!(
            judge(Leaves::Long, spot, First::Up),
            Judged {
                first_move: Up,
                ambiguous: false,
                outcome: Outcome::Correct,
            }
        );
        assert_eq!(
            judge(Leaves::Flat, spot, First::Neither),
            Judged {
                first_move: FirstMove::Neither,
                ambiguous: false,
                outcome: Outcome::Correct,
            }
        );
    }

    /// ACX-012: a reference is scored on a decision by the same table, and
    /// takes its own lower score where the classification is ambiguous,
    /// whichever move was counted as first for the proposed action.
    #[test]
    fn a_reference_is_scored_by_the_same_rule() {
        use FirstMove::{Down, Neither, Up};
        use Outcome::{Correct, Incorrect, Neutral};

        let futures = MarketType::Futures;
        // Always long, always short, never holding a position.
        assert_eq!(reference(Leaves::Long, futures, Up, false), Correct);
        assert_eq!(reference(Leaves::Short, futures, Up, false), Incorrect);
        assert_eq!(reference(Leaves::Flat, futures, Up, false), Incorrect);
        assert_eq!(reference(Leaves::Long, futures, Neither, false), Neutral);
        assert_eq!(reference(Leaves::Flat, futures, Neither, false), Correct);
        assert_eq!(
            reference(Leaves::Flat, MarketType::Spot, Down, false),
            Correct
        );
        // The proposed action was to open a long position: down counted as
        // first. Always short takes the move up, which scores it lower.
        for counted in [Up, Down] {
            assert_eq!(reference(Leaves::Long, futures, counted, true), Incorrect);
            assert_eq!(reference(Leaves::Short, futures, counted, true), Incorrect);
            assert_eq!(reference(Leaves::Flat, futures, counted, true), Incorrect);
            assert_eq!(
                reference(Leaves::Flat, MarketType::Spot, counted, true),
                Incorrect
            );
        }
    }

    /// The rule is told in words with its settings.
    #[test]
    fn the_rule_is_told_in_words() {
        let settings = testutil::settings().experience;
        let told = in_words(&settings);
        assert!(
            told.starts_with(
                "An action is scored by which way the price went first by 1 times the \
                 volatility measure of its decision, from the price at the decision, within the \
                 next 4 candles of the agent's timeframe."
            ),
            "{told}"
        );
        let text = testutil::config_text()
            .replace("horizon_candles = 4", "horizon_candles = 1")
            .replace("decisive_move_atr = 1", "decisive_move_atr = 0.75");
        let settings = crate::config::Settings::parse(&text).unwrap().experience;
        let told = in_words(&settings);
        assert!(
            told.contains("by 0.75 times the volatility measure"),
            "{told}"
        );
        assert!(told.contains("within the next candle of"), "{told}");
    }
}
