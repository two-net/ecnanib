//! Position sizing (DEC-003, MNT-001).
//!
//! A Strategist proposes levels: an entry, a stop-loss and a take-profit.
//! The system computes everything else from them and from the agent's
//! settings, and a provider reads the results:
//!
//! - **Risk amount**: the allocated capital times the risk per trade. It is
//!   what the position loses if the stop-loss is hit, before fees.
//! - **Quantity**: the risk amount divided by the distance from the entry to
//!   the stop-loss. A wider stop makes a smaller position.
//! - **Notional**: the quantity times the entry price.
//! - **Margin**: the notional divided by the leverage. On Spot the leverage
//!   is 1, and the margin is the notional.
//! - **Reward to risk**: the distance to the take-profit over the distance
//!   to the stop-loss.
//!
//! The quantity is rounded down to eight decimal places. The exchange's own
//! steps are applied where an order is formed (issue #14), and the Risk
//! Guard holds a position to the allocated capital (issue #13).

use sea_orm::prelude::Decimal;
use serde_json::{Value, json};

use crate::db::entity::trade::Direction;

/// The decimal places of a quantity.
const QUANTITY_PLACES: u32 = 8;

/// The decimal places of an amount in the quote asset, and of a ratio.
const AMOUNT_PLACES: u32 = 8;

/// The levels of a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Levels {
    pub direction: Direction,
    pub entry: Decimal,
    pub stop_loss: Decimal,
    pub take_profit: Decimal,
}

/// Why levels are not those of a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WrongLevels {
    #[error("a price is not above 0")]
    NotAPrice,
    #[error("the stop-loss is not on the losing side of the entry")]
    StopLoss,
    #[error("the take-profit is not on the winning side of the entry")]
    TakeProfit,
}

impl Levels {
    /// A long position loses below its entry and wins above it. A short
    /// position is the other way round.
    pub fn check(&self) -> Result<(), WrongLevels> {
        let prices = [self.entry, self.stop_loss, self.take_profit];
        if prices.iter().any(|price| *price <= Decimal::ZERO) {
            return Err(WrongLevels::NotAPrice);
        }
        let (stop_loses, target_wins) = match self.direction {
            Direction::Long => (self.stop_loss < self.entry, self.take_profit > self.entry),
            Direction::Short => (self.stop_loss > self.entry, self.take_profit < self.entry),
        };
        if !stop_loses {
            return Err(WrongLevels::StopLoss);
        }
        if !target_wins {
            return Err(WrongLevels::TakeProfit);
        }
        Ok(())
    }

    /// The distance to the take-profit over the distance to the stop-loss.
    pub fn reward_to_risk(&self) -> Result<Decimal, WrongLevels> {
        self.check()?;
        let reward = (self.take_profit - self.entry).abs();
        let risk = (self.entry - self.stop_loss).abs();
        Ok((reward / risk).round_dp(AMOUNT_PLACES).normalize())
    }
}

/// The size of a position, as the system computes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Size {
    /// In the pair's base asset.
    pub quantity: Decimal,
    /// The value of the position at its entry, in the quote asset.
    pub notional: Decimal,
    /// What the position ties up of the agent's capital.
    pub margin: Decimal,
    /// What the position loses if its stop-loss is hit, before fees.
    pub risk_amount: Decimal,
    /// The risk per trade that the size was computed with, as a percentage.
    pub risk_percent: Decimal,
    pub leverage: u32,
    pub reward_to_risk: Decimal,
}

/// The size of a position with `levels`, for an agent with `allocated`
/// capital that risks `risk_percent` of it on one trade, at `leverage`.
///
/// `risk_percent` is a percentage: 2 is 2%. `leverage` is 1 on Spot.
pub fn size(
    allocated: Decimal,
    risk_percent: Decimal,
    leverage: u32,
    levels: &Levels,
) -> Result<Size, WrongLevels> {
    let reward_to_risk = levels.reward_to_risk()?;
    let amount = |value: Decimal| value.round_dp(AMOUNT_PLACES).normalize();
    let risk_amount = allocated * risk_percent / Decimal::ONE_HUNDRED;
    let distance = (levels.entry - levels.stop_loss).abs();
    // Down, never up: a rounded quantity risks no more than was asked.
    let quantity = (risk_amount / distance).trunc_with_scale(QUANTITY_PLACES);
    let notional = quantity * levels.entry;
    let leverage = leverage.max(1);
    Ok(Size {
        quantity: quantity.normalize(),
        notional: amount(notional),
        margin: amount(notional / Decimal::from(leverage)),
        risk_amount: amount(risk_amount),
        risk_percent: risk_percent.normalize(),
        leverage,
        reward_to_risk,
    })
}

/// About where a position at `leverage` is liquidated: where its loss has
/// used up its margin. An estimate before the exchange's maintenance margin
/// and fees, which bring the real price closer to the entry. None on Spot
/// and without leverage: there the position is not liquidated.
pub fn liquidation_estimate(
    direction: Direction,
    entry: Decimal,
    leverage: u32,
) -> Option<Decimal> {
    if leverage <= 1 {
        return None;
    }
    let share = Decimal::ONE / Decimal::from(leverage);
    let price = match direction {
        Direction::Long => entry * (Decimal::ONE - share),
        Direction::Short => entry * (Decimal::ONE + share),
    };
    Some(price.round_dp(AMOUNT_PLACES).normalize())
}

impl Size {
    /// The size as a decision record holds it, and as the Risk Reviewer
    /// reads it. Numbers are text, so that they stay exact (DB-006).
    pub fn to_json(&self) -> Value {
        json!({
            "quantity": self.quantity.to_string(),
            "notional": self.notional.to_string(),
            "margin": self.margin.to_string(),
            "risk_amount": self.risk_amount.to_string(),
            "risk_per_trade_percent": self.risk_percent.to_string(),
            "leverage": self.leverage,
            "reward_to_risk": self.reward_to_risk.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn levels(direction: Direction, entry: &str, stop_loss: &str, take_profit: &str) -> Levels {
        Levels {
            direction,
            entry: decimal(entry),
            stop_loss: decimal(stop_loss),
            take_profit: decimal(take_profit),
        }
    }

    /// MNT-001: the quantity is the risk amount over the distance to the
    /// stop-loss.
    #[test]
    fn a_long_is_sized_by_its_risk() {
        // 2% of 1000 is 20. The stop is 500 below the entry: 20 / 500.
        let long = levels(Direction::Long, "50000", "49500", "51500");
        let size = size(decimal("1000"), decimal("2"), 5, &long).unwrap();
        assert_eq!(size.risk_amount, decimal("20"));
        assert_eq!(size.quantity, decimal("0.04"));
        assert_eq!(size.notional, decimal("2000"));
        assert_eq!(size.margin, decimal("400"));
        assert_eq!(size.reward_to_risk, decimal("3"));
        assert_eq!(size.leverage, 5);
        assert_eq!(size.risk_percent, decimal("2"));
        // What it loses at the stop is what was to be risked.
        assert_eq!(size.quantity * decimal("500"), size.risk_amount);
        assert_eq!(
            size.to_json(),
            json!({
                "quantity": "0.04",
                "notional": "2000",
                "margin": "400",
                "risk_amount": "20",
                "risk_per_trade_percent": "2",
                "leverage": 5,
                "reward_to_risk": "3",
            })
        );
    }

    /// A short loses above its entry and wins below it.
    #[test]
    fn a_short_is_sized_the_other_way_round() {
        // 1.5% of 2000 is 30. The stop is 60 above the entry: 30 / 60.
        let short = levels(Direction::Short, "3000", "3060", "2910");
        let size = size(decimal("2000"), decimal("1.5"), 3, &short).unwrap();
        assert_eq!(size.risk_amount, decimal("30"));
        assert_eq!(size.quantity, decimal("0.5"));
        assert_eq!(size.notional, decimal("1500"));
        assert_eq!(size.margin, decimal("500"));
        assert_eq!(size.reward_to_risk, decimal("1.5"));
    }

    /// DEC-008: a reduced risk makes a smaller position, by the same rule.
    #[test]
    fn a_reduced_risk_makes_a_smaller_position() {
        let long = levels(Direction::Long, "50000", "49500", "51500");
        let whole = size(decimal("1000"), decimal("2"), 1, &long).unwrap();
        let reduced = size(decimal("1000"), decimal("0.5"), 1, &long).unwrap();
        assert_eq!(reduced.risk_amount, decimal("5"));
        assert_eq!(reduced.quantity, decimal("0.01"));
        assert_eq!(reduced.quantity * decimal("4"), whole.quantity);
        // On Spot nothing is borrowed: the margin is the whole value.
        assert_eq!(reduced.margin, reduced.notional);
        assert_eq!(reduced.notional, decimal("500"));
        // A leverage of nothing is none.
        let unleveraged = size(decimal("1000"), decimal("0.5"), 0, &long).unwrap();
        assert_eq!(unleveraged, reduced);
    }

    /// A quantity is rounded down, so that it never risks more than asked.
    #[test]
    fn a_quantity_is_rounded_down() {
        // 20 / 300 = 0.0666…
        let long = levels(Direction::Long, "50000", "49700", "50900");
        let size = size(decimal("1000"), decimal("2"), 2, &long).unwrap();
        assert_eq!(size.quantity, decimal("0.06666666"));
        assert!(size.quantity * decimal("300") <= size.risk_amount);
        assert_eq!(size.notional, decimal("3333.333"));
        assert_eq!(size.margin, decimal("1666.6665"));
        assert_eq!(size.reward_to_risk, decimal("3"));
        // 7 / 3, to eight places.
        let odd = levels(Direction::Long, "100", "97", "107");
        assert_eq!(odd.reward_to_risk().unwrap(), decimal("2.33333333"));
    }

    /// Levels on the wrong side of the entry are not those of a position,
    /// and nothing is sized from them.
    #[test]
    fn levels_on_the_wrong_side_are_refused() {
        for (direction, entry, stop_loss, take_profit, wrong) in [
            (Direction::Long, "100", "101", "110", WrongLevels::StopLoss),
            (Direction::Long, "100", "100", "110", WrongLevels::StopLoss),
            (Direction::Long, "100", "95", "99", WrongLevels::TakeProfit),
            (Direction::Long, "100", "95", "100", WrongLevels::TakeProfit),
            (Direction::Short, "100", "99", "90", WrongLevels::StopLoss),
            (Direction::Short, "100", "100", "90", WrongLevels::StopLoss),
            (
                Direction::Short,
                "100",
                "105",
                "101",
                WrongLevels::TakeProfit,
            ),
            (Direction::Long, "0", "-1", "10", WrongLevels::NotAPrice),
            (Direction::Short, "100", "105", "0", WrongLevels::NotAPrice),
        ] {
            let levels = levels(direction, entry, stop_loss, take_profit);
            assert_eq!(levels.check(), Err(wrong), "{levels:?}");
            assert_eq!(levels.reward_to_risk(), Err(wrong));
            let sized = size(decimal("1000"), decimal("2"), 5, &levels);
            assert_eq!(sized, Err(wrong), "{levels:?}");
        }
        levels(Direction::Long, "100", "99.99", "100.01")
            .check()
            .unwrap();
        levels(Direction::Short, "100", "100.01", "99.99")
            .check()
            .unwrap();
    }

    /// DEC-002: about where a leveraged position is liquidated.
    #[test]
    fn a_leveraged_position_has_an_estimated_liquidation_price() {
        let entry = decimal("50000");
        // A fifth of the price is the margin at 5x.
        let long = liquidation_estimate(Direction::Long, entry, 5);
        assert_eq!(long, Some(decimal("40000")));
        let short = liquidation_estimate(Direction::Short, entry, 5);
        assert_eq!(short, Some(decimal("60000")));
        let tight = liquidation_estimate(Direction::Long, entry, 10);
        assert_eq!(tight, Some(decimal("45000")));
        let third = liquidation_estimate(Direction::Long, decimal("90"), 3);
        // A third is not exact: the estimate is, to eight places.
        assert_eq!(third, Some(decimal("60")));
        assert_eq!(liquidation_estimate(Direction::Long, entry, 1), None);
        assert_eq!(liquidation_estimate(Direction::Short, entry, 0), None);
    }
}
