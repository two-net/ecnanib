//! The measuring rule (ENX-002 to ENX-005): how the price moved after an
//! entry, what a proposal that opened no position would have come to, for
//! stop-loss experience (SLX-002) what the price reached first after an exit
//! and what the first levels of a position would have come to, left
//! unchanged, and for take-profit experience (TPX-002) how far the price
//! went in favor of a position since its take-profit was moved last.
//!
//! # Rule 3
//!
//! The price is read from candles shorter than those of the agent:
//! `experience.measure_interval` names their length for each timeframe. On
//! Futures they are the candles of the contract's last price, which is the
//! price that triggers the agent's protective orders. The **follow-up
//! window** is `experience.follow_up_candles` candles of the agent's
//! timeframe.
//!
//! ## A position
//!
//! A position is measured once, after it has closed and its follow-up
//! window has passed. Every distance is from the average fill price of its
//! entry, in the unit of the price.
//!
//! - **R** is the distance from the entry to the stop-loss that the position
//!   was opened with. A position without one on the losing side of its entry
//!   has no R, and nothing of it is stated in R.
//! - **While it was open** are the candles that open at the entry or after
//!   it and close by the exit. The candle that the entry falls in and the
//!   one that the exit falls in are left out: part of each lies outside the
//!   position. The exit price counts as a price that was reached.
//! - The **adverse excursion** is the furthest that the price went against
//!   the position while it was open, and the **favorable excursion** the
//!   furthest that it went in its favor. Each is 0 if the price never did.
//! - **First to 1R.** The candles from the entry to the end of the follow-up
//!   window are walked in their order, with the exit price in its place.
//!   The first that reaches the entry price plus R in favor of the position,
//!   or minus R against it, decides. If none does, neither was reached.
//! - The **follow-up** low and high are those of the candles that open at
//!   the exit or after it, within the window.
//!
//! ## After the exit of a position
//!
//! The candles of the follow-up window are walked in their order: those
//! that open at the exit or after it. What the first of them reaches
//! decides, and if none reaches anything, neither was reached. Which prices
//! are looked for depends on what closed the position ([`after_exit`]):
//!
//! - **Its stop-loss** (SLX-004): the take-profit that was in force when it
//!   closed, or a further 1R against the position, which is 1R beyond the
//!   stop-loss that closed it. The first says that the stop-loss was too
//!   tight, the second that it protected. It is judged where the position
//!   has an R and the take-profit lies on the winning side of that
//!   stop-loss.
//! - **A decision of the agent** (SLX-007): the stop-loss or the take-profit
//!   that was in force when it closed. It is judged where the exit lies
//!   between the two, so that neither had been reached.
//!
//! Of a position that anything else closed, nothing is judged after its
//! exit.
//!
//! ## The first levels, left unchanged
//!
//! Of a position whose stop-loss or take-profit was moved, [`unmoved`] says
//! what the levels that it was opened with would have come to (SLX-006). It
//! is judged as a proposal that opened no position is, from its entry to
//! the end of its follow-up window, with two differences: it is entered at
//! the average fill price of its entry, which occurred, and that price is
//! not made worse by the slippage. The rest did not occur: it is
//! hypothetical wherever it is shown (ENX-004).
//!
//! ## Since the take-profit was moved
//!
//! Of a position whose take-profit was moved, [`favorable_since`] says how
//! far the price went in its favor while the take-profit stood that was in
//! force at its close (TPX-005): the furthest in the candles that open at
//! the last move of the take-profit or after it and close by the exit. The
//! candle that the move falls in is left out, as the one of the entry is:
//! part of it lies before the move. The exit price counts as a price that
//! was reached. Of a position whose take-profit was never moved, the
//! favorable excursion says the same.
//!
//! ## A proposal that opened no position
//!
//! It is judged as if it had been entered as proposed when its cycle
//! decided: a market entry at the price at the decision, a limit entry at
//! its price. What comes of that did not occur: it is hypothetical wherever
//! it is shown (ENX-004).
//!
//! - The candles of the follow-up window after the decision are walked in
//!   their order. The first that reaches the proposed stop-loss or the
//!   proposed take-profit closes the position.
//! - The **move in favor** is the furthest that the price went in the
//!   proposed direction from the proposed entry in the window.
//! - The **result** is for one unit of the base asset, with what Paper mode
//!   assumes (EXC-011): a market entry is worse by `paper.slippage_percent`
//!   and pays the taker fee, and a limit entry pays the maker fee. A
//!   stop-loss is filled at its price, or at the open of the candle if the
//!   price jumped past it, and a take-profit at its price: both worse by the
//!   slippage, for the taker fee. A position that neither closed is valued
//!   at the last price of the window, and pays no fee for an exit. The
//!   funding of a Futures position is taken off by the sweep, which reads
//!   it.
//! - A proposal whose stop-loss and take-profit do not stand on their sides
//!   of its entry is not judged.
//!
//! ## Two prices in one candle
//!
//! A candle does not tell which of two prices it reached first. Where one
//! candle reaches both, the one less favorable to the position counts as
//! first: 1R against it, its stop-loss, or after a stop-out the further 1R
//! against it. The measurement is then flagged as ambiguous (ENX-003).
//!
//! # Versions
//!
//! Everything here is pure and exact, and nothing asks a provider (DEC-003).
//! A rule that measures otherwise, or more, is a new version: a measurement
//! names the version that made it, and keeps none of the candles (DB-005).
//!
//! - **1** measured a position without what follows its exit and without its
//!   first levels left unchanged. A measurement of it holds neither.
//! - **2** measures both as well. What version 1 measured, it measures as
//!   version 1 did.
//! - **3** measures as well how far the price went in favor of a position
//!   since its take-profit was moved last. What version 2 measured, it
//!   measures as version 2 did.

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::prelude::Decimal;

use crate::{
    config::FeeRates,
    db::entity::{
        entry_proposal::Reached,
        trade::{Direction, ExitReason},
        trade_measurement::{AfterExit, FirstR},
    },
    exchange::{Candle, Interval},
    orders::paper,
};

/// The version of the rule that this build measures by. A measurement names
/// it.
pub const RULE_VERSION: i32 = 3;

/// A closed position, as it is measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub direction: Direction,
    /// The average fill price of its entry.
    pub entry: Decimal,
    /// The stop-loss that it was opened with.
    pub stop_loss: Option<Decimal>,
    pub opened_at: DateTime<Utc>,
    /// The average price of its exit.
    pub exit: Decimal,
    pub closed_at: DateTime<Utc>,
}

/// What is measured of a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measured {
    /// R. None where the position has none.
    pub risk: Option<Decimal>,
    pub adverse_excursion: Decimal,
    pub favorable_excursion: Decimal,
    /// None where there is no R.
    pub first_r: Option<FirstR>,
    pub ambiguous: bool,
    /// The low and the high of the follow-up window. None where no candle
    /// of it is held.
    pub follow_up: Option<(Decimal, Decimal)>,
}

/// A proposal to open a position that opened none, as it is judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub direction: Direction,
    pub at_limit: bool,
    /// The entry as proposed: the limit price, or for a market entry the
    /// price at the decision.
    pub entry: Decimal,
    pub stop_loss: Decimal,
    pub take_profit: Decimal,
    /// The candle close that its cycle decided at.
    pub decided_at: DateTime<Utc>,
}

/// What a result that did not occur assumes (EXC-011).
#[derive(Debug, Clone, Copy)]
pub struct Assumed {
    pub slippage_percent: Decimal,
    /// As percentages of the value of a fill: 0.1 is 0.1%.
    pub fees: FeeRates,
}

/// What a proposal that opened no position would have come to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hypothetical {
    pub first_reached: Reached,
    pub ambiguous: bool,
    pub moved_in_favor: Decimal,
    /// For one unit of the base asset, after fees and slippage and before
    /// funding.
    pub result: Decimal,
    /// Until when the position would have been held: the close of the
    /// candle that closed it, or the end of the window.
    pub held_until: DateTime<Utc>,
}

/// How far `price` lies from `entry` in favor of a position in `direction`.
/// Below zero where it lies against it.
pub(crate) fn in_favor(direction: Direction, entry: Decimal, price: Decimal) -> Decimal {
    match direction {
        Direction::Long => price - entry,
        Direction::Short => entry - price,
    }
}

/// The furthest that `candle` went from `entry` in favor of a position in
/// `direction`, and the furthest against it. Either is below zero where the
/// candle stayed on the other side of the entry.
fn reach(direction: Direction, entry: Decimal, candle: &Candle) -> (Decimal, Decimal) {
    let (best, worst) = match direction {
        Direction::Long => (candle.high, candle.low),
        Direction::Short => (candle.low, candle.high),
    };
    (
        in_favor(direction, entry, best),
        -in_favor(direction, entry, worst),
    )
}

/// R of a position in `direction` that was entered at `entry` with
/// `stop_loss`: the distance between the two. None where the stop-loss is
/// not on the losing side of the entry.
pub fn risk(direction: Direction, entry: Decimal, stop_loss: Decimal) -> Option<Decimal> {
    Some(-in_favor(direction, entry, stop_loss)).filter(|risk| *risk > Decimal::ZERO)
}

/// What `candles` tell of `position`: those of `interval`, the oldest first,
/// that the exchange holds from its entry to the end of its follow-up
/// window, which is `window` long. Candles outside of that are passed over.
pub fn of_position(
    position: &Position,
    candles: &[Candle],
    interval: Interval,
    window: TimeDelta,
) -> Measured {
    let (direction, entry) = (position.direction, position.entry);
    let (opened, closed) = (position.opened_at, position.closed_at);
    let counted =
        |candle: &&Candle| candle.open_time >= opened && candle.open_time < closed + window;
    let while_open = |candle: &&Candle| candle.open_time + interval.length() <= closed;
    let at_exit = in_favor(direction, entry, position.exit);

    // The exit is a price that was reached.
    let mut favorable = at_exit.max(Decimal::ZERO);
    let mut adverse = (-at_exit).max(Decimal::ZERO);
    for candle in candles.iter().filter(counted).filter(while_open) {
        let (best, worst) = reach(direction, entry, candle);
        favorable = favorable.max(best);
        adverse = adverse.max(worst);
    }

    let risk = position
        .stop_loss
        .and_then(|stop_loss| risk(direction, entry, stop_loss));
    let first = risk.map(|risk| {
        let before = candles.iter().filter(counted).filter(while_open);
        let after = candles
            .iter()
            .filter(counted)
            .filter(|candle| !while_open(candle));
        let steps = before
            .map(|candle| reach(direction, entry, candle))
            .chain([(at_exit, -at_exit)])
            .chain(after.map(|candle| reach(direction, entry, candle)));
        for (best, worst) in steps {
            match (best >= risk, worst >= risk) {
                // ENX-003: the candle does not tell which came first.
                (true, true) => return (FirstR::Against, true),
                (true, false) => return (FirstR::Favor, false),
                (false, true) => return (FirstR::Against, false),
                (false, false) => {}
            }
        }
        (FirstR::Neither, false)
    });

    let follow_up = candles
        .iter()
        .filter(counted)
        .filter(|candle| candle.open_time >= closed)
        .fold(None, |held: Option<(Decimal, Decimal)>, candle| {
            Some(match held {
                Some((low, high)) => (low.min(candle.low), high.max(candle.high)),
                None => (candle.low, candle.high),
            })
        });

    Measured {
        risk,
        adverse_excursion: adverse,
        favorable_excursion: favorable,
        first_r: first.map(|(first, _)| first),
        ambiguous: first.is_some_and(|(_, ambiguous)| ambiguous),
        follow_up,
    }
}

/// The furthest that the price went in favor of `position` while it was
/// open, from `since` on: the time at which the take-profit that was in
/// force at its close was set (TPX-005). `candles` are those of `interval`,
/// the oldest first. One counts where it opens at `since` or after it and
/// has closed by the exit: the candle that `since` falls in is left out, as
/// part of it lies before the move. The exit price counts as a price that
/// was reached. 0 if the price never went in favor of the position.
pub fn favorable_since(
    position: &Position,
    since: DateTime<Utc>,
    candles: &[Candle],
    interval: Interval,
) -> Decimal {
    let (direction, entry) = (position.direction, position.entry);
    let from = since.max(position.opened_at);
    let counted = |candle: &&Candle| {
        candle.open_time >= from && candle.open_time + interval.length() <= position.closed_at
    };
    let at_exit = in_favor(direction, entry, position.exit);
    candles
        .iter()
        .filter(counted)
        .map(|candle| reach(direction, entry, candle).0)
        .fold(at_exit.max(Decimal::ZERO), Decimal::max)
}

/// What the price reached first in the follow-up window after `position`
/// closed, and whether one candle reached both prices that were looked for
/// (ENX-003). `closed_by` is what closed it, and `in_force` are the
/// stop-loss and the take-profit that were in force then. `candles` are
/// the oldest first, and the window is `window` long.
///
/// None where nothing is judged: the position was closed by neither its
/// stop-loss nor a decision of the agent, the levels that it is judged by
/// are missing or do not stand where the rule needs them, or no candle of
/// the window is held.
pub fn after_exit(
    position: &Position,
    closed_by: ExitReason,
    in_force: (Option<Decimal>, Option<Decimal>),
    candles: &[Candle],
    window: TimeDelta,
) -> Option<(AfterExit, bool)> {
    let direction = position.direction;
    let (stop_loss, take_profit) = (in_force.0?, in_force.1?);
    // The price in favor of the position that is looked for, the one
    // against it, what reaching that one says, and whether the levels stand
    // where the rule needs them.
    let (favorable, adverse, against, judged) = match closed_by {
        ExitReason::StopLoss => {
            let risk = risk(direction, position.entry, position.stop_loss?)?;
            let further = match direction {
                Direction::Long => stop_loss - risk,
                Direction::Short => stop_loss + risk,
            };
            // From the stop-loss that closed it.
            let ahead = in_favor(direction, stop_loss, take_profit) > Decimal::ZERO;
            (take_profit, further, AfterExit::FurtherRisk, ahead)
        }
        ExitReason::Decision => {
            // Neither had been reached: the exit lies between the two.
            let between = in_favor(direction, position.exit, take_profit) > Decimal::ZERO
                && in_favor(direction, position.exit, stop_loss) < Decimal::ZERO;
            (take_profit, stop_loss, AfterExit::StopLoss, between)
        }
        ExitReason::TakeProfit
        | ExitReason::User
        | ExitReason::Safeguard
        | ExitReason::External => return None,
    };
    if !judged {
        return None;
    }
    let closed = position.closed_at;
    let follows =
        |candle: &&Candle| candle.open_time >= closed && candle.open_time < closed + window;
    let mut any = false;
    for candle in candles.iter().filter(follows) {
        any = true;
        let (in_favor_reached, against_reached) = match direction {
            Direction::Long => (candle.high >= favorable, candle.low <= adverse),
            Direction::Short => (candle.low <= favorable, candle.high >= adverse),
        };
        match (in_favor_reached, against_reached) {
            // ENX-003: the candle does not tell which came first.
            (true, true) => return Some((against, true)),
            (true, false) => return Some((AfterExit::TakeProfit, false)),
            (false, true) => return Some((against, false)),
            (false, false) => {}
        }
    }
    any.then_some((AfterExit::Neither, false))
}

impl Proposal {
    /// R of the proposal: the distance from its entry to its stop-loss.
    /// None where the stop-loss is not on the losing side of the entry.
    pub fn risk(&self) -> Option<Decimal> {
        risk(self.direction, self.entry, self.stop_loss)
    }

    /// Whether the proposal can be judged: its prices are above 0, its
    /// stop-loss is on the losing side of its entry and its take-profit on
    /// the winning side.
    pub fn is_sound(&self) -> bool {
        let priced = self.entry > Decimal::ZERO
            && self.stop_loss > Decimal::ZERO
            && self.take_profit > Decimal::ZERO;
        let wins = in_favor(self.direction, self.entry, self.take_profit) > Decimal::ZERO;
        priced && wins && self.risk().is_some()
    }
}

/// What `proposal` would have come to, by `candles`: those of `interval`,
/// the oldest first, that the exchange holds of its follow-up window, which
/// is `window` long. Candles outside of it are passed over.
///
/// None where there is nothing to judge: the proposal is not sound, or no
/// candle of the window is held.
pub fn of_proposal(
    proposal: &Proposal,
    candles: &[Candle],
    interval: Interval,
    window: TimeDelta,
    assumed: &Assumed,
) -> Option<Hypothetical> {
    let enters = proposal.direction.entry_side();
    let entered = if proposal.at_limit {
        proposal.entry
    } else {
        paper::slipped(proposal.entry, enters, assumed.slippage_percent)
    };
    let end = proposal.decided_at + window;
    held(proposal, entered, candles, interval, end, assumed)
}

/// What the levels that `position` was opened with would have come to, had
/// neither been moved (SLX-006): its stop-loss and `take_profit`, by
/// `candles` from its entry to the end of its follow-up window, which is
/// `window` long. `at_limit` says whether it was entered at a limit, which
/// decides the fee of its entry.
///
/// None where there is nothing to judge: the position was opened without one
/// of the two, they do not stand on their sides of its entry, or no candle
/// of the time is held.
pub fn unmoved(
    position: &Position,
    take_profit: Option<Decimal>,
    at_limit: bool,
    (candles, interval, window): (&[Candle], Interval, TimeDelta),
    assumed: &Assumed,
) -> Option<Hypothetical> {
    let opened_as = Proposal {
        direction: position.direction,
        at_limit,
        entry: position.entry,
        stop_loss: position.stop_loss?,
        take_profit: take_profit?,
        decided_at: position.opened_at,
    };
    // The entry occurred, at the average fill price.
    let end = position.closed_at + window;
    held(&opened_as, position.entry, candles, interval, end, assumed)
}

/// What a position with the levels of `proposal` comes to, entered at the
/// price `entered` when its cycle decided and held until one of its levels
/// closes it or until `end`. The candles of `interval` are walked from that
/// decision on, the oldest first.
///
/// None where there is nothing to judge: the proposal is not sound, or no
/// candle of the time is held.
fn held(
    proposal: &Proposal,
    entered: Decimal,
    candles: &[Candle],
    interval: Interval,
    end: DateTime<Utc>,
    assumed: &Assumed,
) -> Option<Hypothetical> {
    if !proposal.is_sound() {
        return None;
    }
    let direction = proposal.direction;
    let (stop_loss, take_profit) = (proposal.stop_loss, proposal.take_profit);
    let counted =
        |candle: &&Candle| candle.open_time >= proposal.decided_at && candle.open_time < end;
    let enters = direction.entry_side();
    let slipped = |price, side| paper::slipped(price, side, assumed.slippage_percent);
    let fee = |price: Decimal, rate: Decimal| price * rate / Decimal::ONE_HUNDRED;

    let mut moved = Decimal::ZERO;
    let mut last = None;
    // How the position closed: by which of the two, whether the candle
    // reached the other as well, at what price and when.
    let mut closing = None;
    for candle in candles.iter().filter(counted) {
        let (best, _) = reach(direction, proposal.entry, candle);
        moved = moved.max(best);
        last = Some(candle);
        if closing.is_some() {
            continue;
        }
        // Against the levels themselves: the entry may be worse by the
        // slippage, and the levels stay where they were proposed.
        let (stopped, taken) = match direction {
            Direction::Long => (candle.low <= stop_loss, candle.high >= take_profit),
            Direction::Short => (candle.high >= stop_loss, candle.low <= take_profit),
        };
        let until = candle.open_time + interval.length();
        if stopped {
            // The price may have jumped past the stop-loss.
            let trigger = match direction {
                Direction::Long => stop_loss.min(candle.open),
                Direction::Short => stop_loss.max(candle.open),
            };
            // ENX-003: with both in one candle, the stop-loss was first.
            closing = Some((Reached::StopLoss, taken, trigger, until));
        } else if taken {
            closing = Some((Reached::TakeProfit, false, take_profit, until));
        }
    }
    let last = last?;

    let entry_rate = if proposal.at_limit {
        assumed.fees.maker
    } else {
        assumed.fees.taker
    };
    let entry_fee = fee(entered, entry_rate);
    Some(match closing {
        Some((first_reached, ambiguous, trigger, held_until)) => {
            let exit = slipped(trigger, enters.opposite());
            let exit_fee = fee(exit, assumed.fees.taker);
            Hypothetical {
                first_reached,
                ambiguous,
                moved_in_favor: moved,
                result: in_favor(direction, entered, exit) - entry_fee - exit_fee,
                held_until,
            }
        }
        // Still open at the end of the window: valued at the price of that
        // moment.
        None => Hypothetical {
            first_reached: Reached::Neither,
            ambiguous: false,
            moved_in_favor: moved,
            result: in_favor(direction, entered, last.close) - entry_fee,
            held_until: end,
        },
    })
}

#[cfg(test)]
pub mod tests {
    use chrono::TimeZone;

    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// 12:00 on a day, and so many minutes after it.
    pub fn at(minutes: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap() + TimeDelta::minutes(minutes)
    }

    /// The 1-minute candle that opens `minute` minutes after 12:00, with its
    /// open, high, low and close.
    pub fn candle(minute: i64, [open, high, low, close]: [&str; 4]) -> Candle {
        Candle {
            open_time: at(minute),
            open: decimal(open),
            high: decimal(high),
            low: decimal(low),
            close: decimal(close),
            volume: Decimal::ONE,
        }
    }

    /// A candle that stays between `low` and `high`.
    fn within(minute: i64, low: &str, high: &str) -> Candle {
        candle(minute, [low, high, low, high])
    }

    /// A long position entered at 100 with its stop-loss at 98, so that R is
    /// 2. Opened at 12:00 and closed at 12:05 at `exit`.
    fn long(exit: &str) -> Position {
        Position {
            direction: Direction::Long,
            entry: decimal("100"),
            stop_loss: Some(decimal("98")),
            opened_at: at(0),
            exit: decimal(exit),
            closed_at: at(5),
        }
    }

    fn measured(position: &Position, candles: &[Candle]) -> Measured {
        of_position(position, candles, Interval::M1, TimeDelta::minutes(10))
    }

    /// Without fees and slippage.
    const FREE: Assumed = Assumed {
        slippage_percent: Decimal::ZERO,
        fees: FeeRates {
            maker: Decimal::ZERO,
            taker: Decimal::ZERO,
        },
    };

    /// A proposal to go long at the market at 100, with its stop-loss at 98
    /// and its take-profit at 104, decided at 12:00.
    fn proposal() -> Proposal {
        Proposal {
            direction: Direction::Long,
            at_limit: false,
            entry: decimal("100"),
            stop_loss: decimal("98"),
            take_profit: decimal("104"),
            decided_at: at(0),
        }
    }

    fn judged(proposal: &Proposal, candles: &[Candle], assumed: &Assumed) -> Hypothetical {
        let window = TimeDelta::minutes(10);
        of_proposal(proposal, candles, Interval::M1, window, assumed).expect("it is judged")
    }

    /// ENX-002: the excursions are the furthest that the price went against
    /// the position and in its favor while it was open, from its entry.
    #[test]
    fn excursions_are_measured_from_the_entry_while_the_position_is_open() {
        let candles = [
            within(0, "99.5", "100.5"),
            within(1, "99.2", "101"),
            within(2, "100.4", "102.5"),
            within(3, "101", "102"),
            within(4, "101", "101.8"),
            // After the exit: lower and higher than anything before.
            within(5, "97", "110"),
        ];
        let measured = measured(&long("101.5"), &candles);
        assert_eq!(measured.risk, Some(decimal("2")));
        assert_eq!(measured.adverse_excursion, decimal("0.8"));
        assert_eq!(measured.favorable_excursion, decimal("2.5"));

        // A short position sees the same prices the other way.
        let short = Position {
            direction: Direction::Short,
            stop_loss: Some(decimal("103")),
            ..long("101.5")
        };
        let measured = of_position(&short, &candles, Interval::M1, TimeDelta::minutes(10));
        assert_eq!(measured.risk, Some(decimal("3")));
        assert_eq!(measured.adverse_excursion, decimal("2.5"));
        assert_eq!(measured.favorable_excursion, decimal("0.8"));
    }

    /// The candles that the entry and the exit fall in lie partly outside
    /// the position and are left out. The exit price itself was reached.
    #[test]
    fn the_candles_of_the_entry_and_the_exit_are_left_out() {
        let position = Position {
            opened_at: at(0) + TimeDelta::seconds(20),
            closed_at: at(3) + TimeDelta::seconds(40),
            ..long("99")
        };
        let candles = [
            // The entry falls in it.
            within(0, "90", "120"),
            within(1, "99.6", "100.2"),
            within(2, "99.4", "100.3"),
            // The exit falls in it.
            within(3, "80", "130"),
        ];
        let measured = of_position(&position, &candles, Interval::M1, TimeDelta::minutes(10));
        // 1 against the position at its exit, and 0.3 in its favor before.
        assert_eq!(measured.adverse_excursion, decimal("1"));
        assert_eq!(measured.favorable_excursion, decimal("0.3"));

        // With no whole candle the exit is all that is known.
        let measured = of_position(&position, &[], Interval::M1, TimeDelta::minutes(10));
        assert_eq!(measured.adverse_excursion, decimal("1"));
        assert_eq!(measured.favorable_excursion, Decimal::ZERO);
        assert_eq!(measured.follow_up, None);
        let won = Position {
            exit: decimal("103"),
            ..position
        };
        let measured = of_position(&won, &[], Interval::M1, TimeDelta::minutes(10));
        assert_eq!(measured.adverse_excursion, Decimal::ZERO);
        assert_eq!(measured.favorable_excursion, decimal("3"));
    }

    /// ENX-007: which of 1R in favor and 1R against the price reached first,
    /// while the position was open or in the follow-up window.
    #[test]
    fn the_first_move_of_one_r_is_found_in_the_order_of_the_candles() {
        let first = |exit: &str, candles: &[Candle]| {
            let measured = measured(&long(exit), candles);
            (measured.first_r.unwrap(), measured.ambiguous)
        };

        // In favor while open, and against later.
        let candles = [
            within(0, "99.5", "101"),
            within(1, "100", "102"),
            within(2, "97", "100"),
        ];
        assert_eq!(first("100", &candles), (FirstR::Favor, false));
        // Against first.
        let candles = [
            within(0, "99.5", "101"),
            within(1, "98", "100"),
            within(2, "100", "103"),
        ];
        assert_eq!(first("100", &candles), (FirstR::Against, false));
        // Neither while open: the exit decides, at the stop-loss or beyond.
        let quiet = [within(0, "99.5", "100.5"), within(1, "99", "100")];
        assert_eq!(first("97.9", &quiet), (FirstR::Against, false));
        assert_eq!(first("102", &quiet), (FirstR::Favor, false));
        // Neither by the exit: the follow-up window decides.
        let candles = [
            within(0, "99.5", "100.5"),
            within(5, "100", "101"),
            within(6, "101", "102.4"),
            within(7, "90", "101"),
        ];
        assert_eq!(first("100.5", &candles), (FirstR::Favor, false));
        // The window ends ten minutes after the exit: what comes later is
        // not counted.
        let candles = [
            within(0, "99.5", "100.5"),
            within(14, "99", "101.9"),
            within(15, "90", "120"),
        ];
        assert_eq!(first("100.5", &candles), (FirstR::Neither, false));
        let measured = measured(&long("100.5"), &candles);
        assert_eq!(measured.follow_up, Some((decimal("99"), decimal("101.9"))));
    }

    /// ENX-003: a candle that reaches 1R both ways does not tell which came
    /// first. The move against the position counts, and it is flagged.
    #[test]
    fn a_candle_that_reaches_both_counts_against_the_position() {
        let candles = [within(0, "99.5", "100.5"), within(1, "97.5", "102.5")];
        let measured = measured(&long("100"), &candles);
        assert_eq!(measured.first_r, Some(FirstR::Against));
        assert!(measured.ambiguous);

        // Decided before it: not ambiguous.
        let candles = [within(0, "99.5", "102"), within(1, "97.5", "102.5")];
        let measured = self::measured(&long("100"), &candles);
        assert_eq!(measured.first_r, Some(FirstR::Favor));
        assert!(!measured.ambiguous);
    }

    /// A position without a stop-loss on the losing side of its entry has
    /// no R: its excursions are measured, and nothing is said in R.
    #[test]
    fn a_position_without_a_stop_loss_has_no_r() {
        let candles = [within(0, "97", "103")];
        for stop_loss in [None, Some("100"), Some("101")] {
            let position = Position {
                stop_loss: stop_loss.map(decimal),
                ..long("100")
            };
            let measured = measured(&position, &candles);
            assert_eq!(measured.risk, None, "{stop_loss:?}");
            assert_eq!(measured.first_r, None);
            assert!(!measured.ambiguous);
            assert_eq!(measured.adverse_excursion, decimal("3"));
            assert_eq!(measured.favorable_excursion, decimal("3"));
        }
    }

    /// ENX-008: which of its take-profit and its stop-loss a proposal that
    /// opened no position would have reached first in its window.
    #[test]
    fn a_proposal_is_judged_by_what_the_price_reached_first() {
        // The take-profit, after a dip that stayed above the stop-loss.
        let candles = [
            within(0, "98.5", "101"),
            within(1, "100", "104"),
            within(2, "90", "100"),
        ];
        let judged = self::judged(&proposal(), &candles, &FREE);
        assert_eq!(judged.first_reached, Reached::TakeProfit);
        assert!(!judged.ambiguous);
        assert_eq!(judged.result, decimal("4"));
        assert_eq!(judged.held_until, at(2));
        // The furthest in its direction over the window.
        assert_eq!(judged.moved_in_favor, decimal("4"));

        // The stop-loss.
        let candles = [within(0, "99", "103"), within(1, "98", "101")];
        let judged = self::judged(&proposal(), &candles, &FREE);
        assert_eq!(judged.first_reached, Reached::StopLoss);
        assert_eq!(judged.result, decimal("-2"));
        assert_eq!(judged.moved_in_favor, decimal("3"));

        // Neither in the window: valued at its last price. What follows the
        // window is not counted.
        let candles = [
            within(0, "99", "101"),
            candle(9, ["100", "103", "99", "101.5"]),
            within(10, "90", "120"),
        ];
        let judged = self::judged(&proposal(), &candles, &FREE);
        assert_eq!(judged.first_reached, Reached::Neither);
        assert_eq!(judged.result, decimal("1.5"));
        assert_eq!(judged.held_until, at(10));
        assert_eq!(judged.moved_in_favor, decimal("3"));

        // A short proposal, the other way.
        let short = Proposal {
            direction: Direction::Short,
            stop_loss: decimal("102"),
            take_profit: decimal("96"),
            ..proposal()
        };
        let candles = [within(0, "99", "101"), within(1, "96", "100")];
        let judged = self::judged(&short, &candles, &FREE);
        assert_eq!(judged.first_reached, Reached::TakeProfit);
        assert_eq!(judged.result, decimal("4"));
        assert_eq!(judged.moved_in_favor, decimal("4"));
    }

    /// ENX-003: one candle that reaches both the stop-loss and the
    /// take-profit counts as the stop-loss, and is flagged.
    #[test]
    fn a_candle_that_reaches_both_levels_counts_as_the_stop_loss() {
        let candles = [candle(0, ["100", "105", "97", "101"])];
        let judged = self::judged(&proposal(), &candles, &FREE);
        assert_eq!(judged.first_reached, Reached::StopLoss);
        assert!(judged.ambiguous);
        assert_eq!(judged.result, decimal("-2"));
        // A candle that opens beyond the stop-loss leaves at its open: the
        // price jumped past the stop-loss.
        let candles = [candle(0, ["97", "105", "97", "101"])];
        let judged = self::judged(&proposal(), &candles, &FREE);
        assert_eq!(judged.first_reached, Reached::StopLoss);
        assert!(judged.ambiguous);
        assert_eq!(judged.result, decimal("-3"));
    }

    /// ENX-004: a result that did not occur takes the fees and the slippage
    /// that Paper mode assumes.
    #[test]
    fn a_hypothetical_result_takes_the_paper_fees_and_slippage() {
        let assumed = Assumed {
            slippage_percent: decimal("0.1"),
            fees: FeeRates {
                maker: decimal("0.02"),
                taker: decimal("0.05"),
            },
        };
        // A market entry is bought at 100.1, and the take-profit sold at
        // 103.896. The fees are 0.05% of each.
        let taken = [within(0, "99", "104")];
        let judged = self::judged(&proposal(), &taken, &assumed);
        assert_eq!(judged.result, decimal("3.694002"));

        // A limit entry is bought at its price, for the maker fee.
        let at_limit = Proposal {
            at_limit: true,
            ..proposal()
        };
        let judged = self::judged(&at_limit, &taken, &assumed);
        assert_eq!(judged.result, decimal("3.824052"));

        // The price jumped past the stop-loss: sold at the open of the
        // candle, worse by the slippage.
        let jumped = [
            within(0, "99", "101"),
            candle(1, ["97", "97.5", "96", "97"]),
        ];
        let judged = self::judged(&at_limit, &jumped, &assumed);
        assert_eq!(judged.first_reached, Reached::StopLoss);
        // 96.903 less 100, less 0.02 and 0.0484515 of fees.
        assert_eq!(judged.result, decimal("-3.1654515"));

        // Still open at the end: no exit, and no fee for one.
        let open = [candle(0, ["100", "101", "99", "100.6"])];
        let judged = self::judged(&proposal(), &open, &assumed);
        assert_eq!(judged.first_reached, Reached::Neither);
        // 100.6 less 100.1, less 0.05005 of fee.
        assert_eq!(judged.result, decimal("0.44995"));
    }

    const WINDOW: TimeDelta = TimeDelta::minutes(10);

    /// SLX-004: after its stop-loss closed a position, the price reached
    /// the take-profit that was in force first, went a further 1R against
    /// the position first, or did neither in the follow-up window.
    #[test]
    fn after_a_stop_out_the_price_shows_whether_the_stop_loss_was_too_tight() {
        // Closed at 12:05 by its stop-loss at 98, with its take-profit at
        // 104. R is 2, so a further 1R is at 96.
        let stopped = long("98");
        let levels = (Some(decimal("98")), Some(decimal("104")));
        let after = |candles: &[Candle]| {
            after_exit(&stopped, ExitReason::StopLoss, levels, candles, WINDOW)
        };
        // What came before the exit is not looked at.
        let before = || within(2, "90", "110");
        let too_tight = [before(), within(5, "97", "99"), within(6, "98", "104")];
        assert_eq!(after(&too_tight), Some((AfterExit::TakeProfit, false)));
        let protected = [before(), within(5, "97", "99"), within(6, "96", "98")];
        assert_eq!(after(&protected), Some((AfterExit::FurtherRisk, false)));
        let neither = [before(), within(5, "96.5", "103.5"), within(14, "97", "99")];
        assert_eq!(after(&neither), Some((AfterExit::Neither, false)));
        // The window ends ten minutes after the exit.
        let later = [within(5, "97", "99"), within(15, "90", "110")];
        assert_eq!(after(&later), Some((AfterExit::Neither, false)));
        // ENX-003: one candle that reaches both counts as the further move
        // against the position, and is flagged.
        let both = [within(5, "97", "99"), within(6, "95", "105")];
        assert_eq!(after(&both), Some((AfterExit::FurtherRisk, true)));
        // Decided before it: not ambiguous.
        let decided = [within(5, "97", "104"), within(6, "95", "105")];
        assert_eq!(after(&decided), Some((AfterExit::TakeProfit, false)));
        // No candle of the window is held: nothing is judged.
        assert_eq!(after(&[before()]), None);
        assert_eq!(after(&[]), None);

        // A stop-loss that had been moved to 101: a further 1R is 1R beyond
        // where it stood, at 99, whatever R the move left.
        let trailed = long("101");
        let levels = (Some(decimal("101")), Some(decimal("104")));
        let after = |candles: &[Candle]| {
            after_exit(&trailed, ExitReason::StopLoss, levels, candles, WINDOW)
        };
        assert_eq!(
            after(&[within(5, "99", "101")]),
            Some((AfterExit::FurtherRisk, false))
        );
        assert_eq!(
            after(&[within(5, "99.5", "104")]),
            Some((AfterExit::TakeProfit, false))
        );

        // A short position, the other way: stopped at 102, with its
        // take-profit at 96 and a further 1R at 104.
        let short = Position {
            direction: Direction::Short,
            stop_loss: Some(decimal("102")),
            ..long("102")
        };
        let levels = (Some(decimal("102")), Some(decimal("96")));
        let after =
            |candles: &[Candle]| after_exit(&short, ExitReason::StopLoss, levels, candles, WINDOW);
        assert_eq!(
            after(&[within(5, "96", "103")]),
            Some((AfterExit::TakeProfit, false))
        );
        assert_eq!(
            after(&[within(5, "97", "104")]),
            Some((AfterExit::FurtherRisk, false))
        );
    }

    /// SLX-007: after a decision closed a position before either level was
    /// reached, the price reached the stop-loss or the take-profit that was
    /// in force first, or neither.
    #[test]
    fn after_a_decision_closed_a_position_the_price_shows_what_it_would_have_reached() {
        // Closed at 12:05 at 99, between its stop-loss at 98 and its
        // take-profit at 104.
        let cut = long("99");
        let levels = (Some(decimal("98")), Some(decimal("104")));
        let after =
            |candles: &[Candle]| after_exit(&cut, ExitReason::Decision, levels, candles, WINDOW);
        assert_eq!(
            after(&[within(5, "98.5", "100"), within(6, "98", "100")]),
            Some((AfterExit::StopLoss, false))
        );
        assert_eq!(
            after(&[within(5, "98.5", "100"), within(6, "99", "104")]),
            Some((AfterExit::TakeProfit, false))
        );
        assert_eq!(
            after(&[within(5, "98.5", "103")]),
            Some((AfterExit::Neither, false))
        );
        // ENX-003: with both in one candle, the stop-loss was first.
        assert_eq!(
            after(&[within(5, "97", "105")]),
            Some((AfterExit::StopLoss, true))
        );
        // The levels that were in force count, wherever the position was
        // opened: a stop-loss that had been moved to 98.8 is reached first.
        let moved = (Some(decimal("98.8")), Some(decimal("104")));
        let candles = [within(5, "98.7", "100")];
        assert_eq!(
            after_exit(&cut, ExitReason::Decision, moved, &candles, WINDOW),
            Some((AfterExit::StopLoss, false))
        );
    }

    /// Nothing is judged after an exit that tells nothing of the levels: one
    /// by the take-profit, the user, the safeguard or outside the service,
    /// one without both levels, and one whose levels do not stand where the
    /// rule needs them.
    #[test]
    fn nothing_is_judged_after_an_exit_that_tells_nothing_of_the_levels() {
        let candles = [within(5, "90", "110")];
        let levels = (Some(decimal("98")), Some(decimal("104")));
        for reason in [
            ExitReason::TakeProfit,
            ExitReason::User,
            ExitReason::Safeguard,
            ExitReason::External,
        ] {
            let judged = after_exit(&long("98"), reason, levels, &candles, WINDOW);
            assert_eq!(judged, None, "{reason:?}");
        }
        for reason in [ExitReason::StopLoss, ExitReason::Decision] {
            let after = |position: &Position, levels| {
                after_exit(position, reason, levels, &candles, WINDOW)
            };
            assert!(after(&long("99"), levels).is_some(), "{reason:?}");
            assert_eq!(after(&long("99"), (None, levels.1)), None);
            assert_eq!(after(&long("99"), (levels.0, None)), None);
        }
        // A stop-out of a position without an R has no further 1R.
        let without = Position {
            stop_loss: None,
            ..long("98")
        };
        let stopped = |position: &Position, levels| {
            after_exit(position, ExitReason::StopLoss, levels, &candles, WINDOW)
        };
        assert_eq!(stopped(&without, levels), None);
        // A take-profit that does not lie beyond the stop-loss is none.
        let behind = (Some(decimal("98")), Some(decimal("97")));
        assert_eq!(stopped(&long("98"), behind), None);
        // A decision that closed beyond a level did not close before it.
        let decided =
            |exit: &str| after_exit(&long(exit), ExitReason::Decision, levels, &candles, WINDOW);
        assert_eq!(decided("97.5"), None);
        assert_eq!(decided("98"), None);
        assert_eq!(decided("104"), None);
        assert!(decided("98.1").is_some());
    }

    /// SLX-006: what the levels that a position was opened with would have
    /// come to, left unchanged: from its entry, which occurred, to the end
    /// of its follow-up window.
    #[test]
    fn the_first_levels_of_a_position_are_judged_from_its_entry() {
        // Opened at 12:00 at 100 with its stop-loss at 98, and closed at
        // 12:05 at 101. Its take-profit was at 104.
        let position = long("101");
        let take_profit = Some(decimal("104"));
        let unmoved = |candles: &[Candle], assumed: &Assumed| {
            let held = (candles, Interval::M1, WINDOW);
            super::unmoved(&position, take_profit, false, held, assumed)
        };
        // The take-profit, after the position was closed.
        let candles = [
            within(0, "99", "101"),
            within(5, "100", "102"),
            within(8, "101", "104"),
            within(9, "90", "101"),
        ];
        let came_to = unmoved(&candles, &FREE).unwrap();
        assert_eq!(came_to.first_reached, Reached::TakeProfit);
        assert!(!came_to.ambiguous);
        assert_eq!(came_to.result, decimal("4"));
        assert_eq!(came_to.held_until, at(9));
        // The stop-loss, while it was open: the move saved the position.
        let candles = [within(0, "99", "101"), within(3, "98", "100")];
        let came_to = unmoved(&candles, &FREE).unwrap();
        assert_eq!(came_to.first_reached, Reached::StopLoss);
        assert_eq!(came_to.result, decimal("-2"));
        // Neither by the end of the window, ten minutes after the close:
        // valued at the price of that moment. What follows is not counted.
        let candles = [
            within(0, "99", "101"),
            candle(14, ["100", "103", "99", "102.5"]),
            within(15, "90", "120"),
        ];
        let came_to = unmoved(&candles, &FREE).unwrap();
        assert_eq!(came_to.first_reached, Reached::Neither);
        assert_eq!(came_to.result, decimal("2.5"));
        assert_eq!(came_to.held_until, at(15));
        // ENX-003: one candle that reaches both counts as the stop-loss.
        let came_to = unmoved(&[within(1, "97", "105")], &FREE).unwrap();
        assert_eq!(came_to.first_reached, Reached::StopLoss);
        assert!(came_to.ambiguous);

        // ENX-004: the entry occurred, so its price is not made worse. The
        // exit and the fees are those that Paper mode assumes.
        let assumed = Assumed {
            slippage_percent: decimal("0.1"),
            fees: FeeRates {
                maker: decimal("0.02"),
                taker: decimal("0.05"),
            },
        };
        let taken = [within(1, "99", "104")];
        // Sold at 103.896: 3.896, less 0.05 and 0.051948 of fees.
        assert_eq!(
            unmoved(&taken, &assumed).unwrap().result,
            decimal("3.794052")
        );
        // Entered at a limit: the maker fee of 0.02.
        let held = (taken.as_slice(), Interval::M1, WINDOW);
        let at_limit = super::unmoved(&position, take_profit, true, held, &assumed).unwrap();
        assert_eq!(at_limit.result, decimal("3.824052"));

        // Nothing to judge: opened without one of the two, with levels that
        // do not stand on their sides of the entry, or without a candle.
        let judged = |position: &Position, take_profit: Option<&str>| {
            let take_profit = take_profit.map(decimal);
            super::unmoved(position, take_profit, false, held, &FREE)
        };
        assert!(judged(&position, Some("104")).is_some());
        assert_eq!(judged(&position, None), None);
        assert_eq!(judged(&position, Some("99")), None);
        let without = Position {
            stop_loss: None,
            ..position.clone()
        };
        assert_eq!(judged(&without, Some("104")), None);
        let none = (&[] as &[Candle], Interval::M1, WINDOW);
        assert_eq!(
            super::unmoved(&position, take_profit, false, none, &FREE),
            None
        );
    }

    /// TPX-005: how far the price went in favor of a position since its
    /// take-profit was moved last is the furthest of the candles from that
    /// move to the exit, and of the exit itself. What the price did before
    /// the move, and in the candle that the move falls in, is left out.
    #[test]
    fn the_move_in_favor_since_a_take_profit_was_moved_leaves_out_what_came_before() {
        let candles = [
            // Before the move: higher than anything after it.
            within(0, "99.5", "100.5"),
            within(1, "100", "103.5"),
            // The move falls in it.
            within(2, "101", "109"),
            within(3, "100.2", "101.4"),
            within(4, "100.1", "101.2"),
            // After the exit.
            within(5, "97", "110"),
        ];
        let position = long("100.6");
        let since = |moved_at| favorable_since(&position, moved_at, &candles, Interval::M1);
        // The whole of it is the favorable excursion.
        let whole = measured(&position, &candles).favorable_excursion;
        assert_eq!(whole, decimal("9"));
        assert_eq!(since(at(0)), whole);
        // A move before the entry is of the whole position too.
        assert_eq!(since(at(-30)), whole);
        assert_eq!(since(at(2) + TimeDelta::seconds(30)), decimal("1.4"));
        // At the open of a candle, that candle is after the move.
        assert_eq!(since(at(3)), decimal("1.4"));
        assert_eq!(since(at(4)), decimal("1.2"));
        // No whole candle after the move: the exit is all that is known.
        assert_eq!(since(at(4) + TimeDelta::seconds(1)), decimal("0.6"));
        assert_eq!(since(at(5)), decimal("0.6"));

        // An exit against the position is no move in its favor.
        let lost = long("99");
        let moved_at = at(4) + TimeDelta::seconds(1);
        let furthest = favorable_since(&lost, moved_at, &candles, Interval::M1);
        assert_eq!(furthest, Decimal::ZERO);
        // A short position sees the same prices the other way.
        let short = Position {
            direction: Direction::Short,
            stop_loss: Some(decimal("103")),
            ..long("100.6")
        };
        let furthest = favorable_since(&short, at(3), &candles, Interval::M1);
        assert_eq!(furthest, Decimal::ZERO);
        let lower = [within(3, "98.5", "100.4"), within(4, "99", "100")];
        let furthest = favorable_since(&short, at(3), &lower, Interval::M1);
        assert_eq!(furthest, decimal("1.5"));
    }

    /// A proposal whose levels do not stand on their sides of its entry is
    /// not judged, and neither is one without a candle of its window.
    #[test]
    fn a_proposal_that_is_not_sound_is_not_judged() {
        let candles = [within(0, "99", "104")];
        let window = TimeDelta::minutes(10);
        let judged =
            |proposal: &Proposal| of_proposal(proposal, &candles, Interval::M1, window, &FREE);
        assert!(judged(&proposal()).is_some());
        for (stop_loss, take_profit) in [
            ("100", "104"),
            ("101", "104"),
            ("98", "100"),
            ("98", "99"),
            ("0", "104"),
            ("-1", "104"),
        ] {
            let unsound = Proposal {
                stop_loss: decimal(stop_loss),
                take_profit: decimal(take_profit),
                ..proposal()
            };
            assert!(!unsound.is_sound(), "{stop_loss} {take_profit}");
            assert_eq!(judged(&unsound), None);
        }
        // The levels of a long position do not suit a short one.
        let short = Proposal {
            direction: Direction::Short,
            ..proposal()
        };
        assert_eq!(judged(&short), None);

        // Nothing of the window is held.
        let before = [within(-1, "99", "104"), within(10, "99", "104")];
        let none = of_proposal(&proposal(), &before, Interval::M1, window, &FREE);
        assert_eq!(none, None);
    }
}
