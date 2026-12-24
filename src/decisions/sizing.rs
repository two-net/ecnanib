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
//! A position never ties up more than the allocated capital (AGT-010). Where
//! the quantity by the risk amount would need more margin than that, the
//! quantity is the largest that the capital carries, and the position risks
//! less than the risk amount. The Risk Guard checks it again (RSK-002).
//!
//! The quantity is rounded down to the quantity step of the pair, so that
//! the exchange takes it (EXC-003): a smaller position, never a larger one.

use sea_orm::prelude::Decimal;
use serde_json::{Value, json};

use crate::{db::entity::trade::Direction, orders::forming};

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
        if !self.stop_loses() {
            return Err(WrongLevels::StopLoss);
        }
        if !self.target_wins() {
            return Err(WrongLevels::TakeProfit);
        }
        Ok(())
    }

    /// Whether the stop-loss is on the losing side of the entry.
    pub fn stop_loses(&self) -> bool {
        match self.direction {
            Direction::Long => self.stop_loss < self.entry,
            Direction::Short => self.stop_loss > self.entry,
        }
    }

    /// Whether the take-profit is on the winning side of the entry.
    pub fn target_wins(&self) -> bool {
        match self.direction {
            Direction::Long => self.take_profit > self.entry,
            Direction::Short => self.take_profit < self.entry,
        }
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
    /// Whether the allocated capital carries less than the risk per trade
    /// asked for (AGT-010): the quantity is then the largest that it
    /// carries, and the position loses less at its stop-loss.
    pub capped_by_capital: bool,
    /// The quantity step of the pair, which the quantity is a multiple of
    /// (EXC-003).
    pub quantity_step: Decimal,
}

/// The size of a position with `levels`, for an agent with `allocated`
/// capital that risks `risk_percent` of it on one trade, at `leverage`.
///
/// `risk_percent` is a percentage: 2 is 2%. `leverage` is 1 on Spot.
/// `quantity_step` is the exchange's for the pair.
///
/// The margin of the position is never more than `allocated` (AGT-010): an
/// agent opens a position only while it holds none, so all of its capital
/// is free then.
pub fn size(
    allocated: Decimal,
    risk_percent: Decimal,
    leverage: u32,
    levels: &Levels,
    quantity_step: Decimal,
) -> Result<Size, WrongLevels> {
    let reward_to_risk = levels.reward_to_risk()?;
    let amount = |value: Decimal| value.round_dp(AMOUNT_PLACES).normalize();
    let risk_amount = allocated * risk_percent / Decimal::ONE_HUNDRED;
    let distance = (levels.entry - levels.stop_loss).abs();
    let leverage = leverage.max(1);
    // Down, never up: a rounded quantity risks no more than was asked, and
    // ties up no more than there is.
    let by_risk = forming::down(risk_amount / distance, quantity_step);
    let carried = allocated * Decimal::from(leverage) / levels.entry;
    let by_capital = forming::down(carried, quantity_step);
    let capped_by_capital = by_capital < by_risk;
    let quantity = by_risk.min(by_capital).max(Decimal::ZERO);
    let notional = quantity * levels.entry;
    // What the quantity loses, which the step may have made a little less
    // than was asked.
    let lost_at_stop = quantity * distance;
    Ok(Size {
        quantity: quantity.normalize(),
        notional: amount(notional),
        margin: amount(notional / Decimal::from(leverage)),
        risk_amount: amount(lost_at_stop),
        risk_percent: risk_percent.normalize(),
        leverage,
        reward_to_risk,
        capped_by_capital,
        quantity_step,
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
            "capped_by_capital": self.capped_by_capital,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// A quantity step so fine that it rounds nothing in these tests.
    fn fine() -> Decimal {
        decimal("0.00000001")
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
        let size = size(decimal("1000"), decimal("2"), 5, &long, fine()).unwrap();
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
                "capped_by_capital": false,
            })
        );
        assert!(!size.capped_by_capital);
    }

    /// EXC-003: the quantity is a multiple of the pair's quantity step, and
    /// goes down to it: the position loses no more than was to be risked.
    #[test]
    fn the_quantity_is_on_the_step_of_the_pair() {
        // 2% of 1000 is 20. The stop is 333 below the entry: 0.06006...
        let long = levels(Direction::Long, "50000", "49667", "51500");
        let fine = size(decimal("1000"), decimal("2"), 5, &long, fine()).unwrap();
        assert_eq!(fine.quantity, decimal("0.06006006"));
        let coarse = size(decimal("1000"), decimal("2"), 5, &long, decimal("0.001")).unwrap();
        assert_eq!(coarse.quantity, decimal("0.06"));
        assert_eq!(coarse.quantity_step, decimal("0.001"));
        assert_eq!(coarse.notional, decimal("3000"));
        assert_eq!(coarse.margin, decimal("600"));
        // What it loses at its stop-loss, which is a little less than 20.
        assert_eq!(coarse.risk_amount, decimal("19.98"));
        assert!(!coarse.capped_by_capital);

        // The capital carries 0.1 at 5x: on a step of 0.03 that is 0.09.
        let tight = levels(Direction::Long, "50000", "49900", "50400");
        let capped = size(decimal("1000"), decimal("2"), 5, &tight, decimal("0.03")).unwrap();
        assert_eq!(capped.quantity, decimal("0.09"));
        assert!(capped.capped_by_capital);
        // A step larger than the whole position leaves none.
        let none = size(decimal("1000"), decimal("2"), 5, &long, decimal("1")).unwrap();
        assert_eq!(none.quantity, Decimal::ZERO);
    }

    /// A short loses above its entry and wins below it.
    #[test]
    fn a_short_is_sized_the_other_way_round() {
        // 1.5% of 2000 is 30. The stop is 60 above the entry: 30 / 60.
        let short = levels(Direction::Short, "3000", "3060", "2910");
        let size = size(decimal("2000"), decimal("1.5"), 3, &short, fine()).unwrap();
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
        let whole = size(decimal("1000"), decimal("2"), 2, &long, fine()).unwrap();
        let reduced = size(decimal("1000"), decimal("0.5"), 1, &long, fine()).unwrap();
        assert_eq!(reduced.risk_amount, decimal("5"));
        assert_eq!(reduced.quantity, decimal("0.01"));
        assert_eq!(reduced.quantity * decimal("4"), whole.quantity);
        // On Spot nothing is borrowed: the margin is the whole value.
        assert_eq!(reduced.margin, reduced.notional);
        assert_eq!(reduced.notional, decimal("500"));
        // A leverage of nothing is none.
        let unleveraged = size(decimal("1000"), decimal("0.5"), 0, &long, fine()).unwrap();
        assert_eq!(unleveraged, reduced);
    }

    /// A quantity is rounded down, so that it never risks more than asked.
    #[test]
    fn a_quantity_is_rounded_down() {
        // 20 / 300 = 0.0666…
        let long = levels(Direction::Long, "50000", "49700", "50900");
        let size = size(decimal("1000"), decimal("2"), 5, &long, fine()).unwrap();
        assert_eq!(size.quantity, decimal("0.06666666"));
        assert!(size.quantity * decimal("300") <= size.risk_amount);
        assert_eq!(size.notional, decimal("3333.333"));
        assert_eq!(size.margin, decimal("666.6666"));
        assert_eq!(size.reward_to_risk, decimal("3"));
        // 7 / 3, to eight places.
        let odd = levels(Direction::Long, "100", "97", "107");
        assert_eq!(odd.reward_to_risk().unwrap(), decimal("2.33333333"));
    }

    /// AGT-010, MNT-001: a position ties up no more than the allocated
    /// capital. Where the risk per trade would take more, the position is
    /// the largest that the capital carries.
    #[test]
    fn a_position_is_capped_at_the_allocated_capital() {
        // 2% of 1000 is 20, and the stop is 100 below the entry: 0.2, worth
        // 10000. On Spot the capital buys 0.02.
        let tight = levels(Direction::Long, "50000", "49900", "50400");
        let spot = size(decimal("1000"), decimal("2"), 1, &tight, fine()).unwrap();
        assert!(spot.capped_by_capital);
        assert_eq!(spot.quantity, decimal("0.02"));
        assert_eq!(spot.notional, decimal("1000"));
        assert_eq!(spot.margin, decimal("1000"));
        // It loses 2 at its stop-loss, and not the 20 that were asked for.
        assert_eq!(spot.risk_amount, decimal("2"));
        assert_eq!(spot.risk_percent, decimal("2"));
        assert_eq!(spot.to_json()["capped_by_capital"], true);

        // At 5x the capital carries 0.1, worth 5000.
        let leveraged = size(decimal("1000"), decimal("2"), 5, &tight, fine()).unwrap();
        assert!(leveraged.capped_by_capital);
        assert_eq!(leveraged.quantity, decimal("0.1"));
        assert_eq!(leveraged.margin, decimal("1000"));
        assert_eq!(leveraged.risk_amount, decimal("10"));

        // At 10x it carries all that the risk asks for, exactly.
        let enough = size(decimal("1000"), decimal("2"), 10, &tight, fine()).unwrap();
        assert!(!enough.capped_by_capital);
        assert_eq!(enough.quantity, decimal("0.2"));
        assert_eq!(enough.margin, decimal("1000"));
        assert_eq!(enough.risk_amount, decimal("20"));

        // What the capital carries is rounded down too: 1000 / 30000.
        let odd = levels(Direction::Short, "30000", "30030", "29900");
        let short = size(decimal("1000"), decimal("5"), 1, &odd, fine()).unwrap();
        assert!(short.capped_by_capital);
        assert_eq!(short.quantity, decimal("0.03333333"));
        assert!(short.margin <= decimal("1000"), "{}", short.margin);
        assert_eq!(short.margin, decimal("999.9999"));

        // An agent without capital opens nothing.
        let none = size(Decimal::ZERO, decimal("2"), 5, &tight, fine()).unwrap();
        assert_eq!(none.quantity, Decimal::ZERO);
        assert_eq!(none.margin, Decimal::ZERO);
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
            let sized = size(decimal("1000"), decimal("2"), 5, &levels, fine());
            assert_eq!(sized, Err(wrong), "{levels:?}");
        }
        levels(Direction::Long, "100", "99.99", "100.01")
            .check()
            .unwrap();
        levels(Direction::Short, "100", "100.01", "99.99")
            .check()
            .unwrap();
    }

    /// MNT-001: a level at 0 or below is no price, whichever level it is
    /// and whatever the others are. Of two levels on the wrong side, the
    /// stop-loss is told.
    #[test]
    fn a_level_that_is_no_price_is_told_before_its_side() {
        for (direction, entry, stop_loss, take_profit) in [
            // Below the entry, as the stop-loss of a long is.
            (Direction::Long, "100", "0", "110"),
            (Direction::Long, "100", "-5", "110"),
            // Below the entry, as the take-profit of a short is.
            (Direction::Short, "100", "105", "-1"),
            (Direction::Short, "-100", "105", "90"),
            // And on the wrong side as well.
            (Direction::Long, "100", "95", "0"),
            (Direction::Short, "100", "0", "90"),
        ] {
            let levels = levels(direction, entry, stop_loss, take_profit);
            assert_eq!(levels.check(), Err(WrongLevels::NotAPrice), "{levels:?}");
            let sized = size(decimal("1000"), decimal("2"), 5, &levels, fine());
            assert_eq!(sized, Err(WrongLevels::NotAPrice), "{levels:?}");
        }
        let both = levels(Direction::Long, "100", "101", "99");
        assert_eq!(both.check(), Err(WrongLevels::StopLoss));
        let both = levels(Direction::Short, "100", "99", "101");
        assert_eq!(both.check(), Err(WrongLevels::StopLoss));
        // A take-profit at the entry wins nothing.
        let flat = levels(Direction::Short, "100", "105", "100");
        assert_eq!(flat.check(), Err(WrongLevels::TakeProfit));
        assert!(flat.stop_loses() && !flat.target_wins());
    }

    /// MNT-001: a quantity is never below nothing, whatever the capital and
    /// the risk are: a position that cannot be sized is none.
    #[test]
    fn a_quantity_is_never_below_nothing() {
        let long = levels(Direction::Long, "50000", "49500", "51500");
        let short = levels(Direction::Short, "50000", "50500", "48500");
        for (allocated, risk) in [
            ("1000", "0"),
            ("1000", "-2"),
            ("-1000", "2"),
            ("-1000", "-2"),
            ("0", "0"),
        ] {
            for levels in [&long, &short] {
                for step in [fine(), decimal("0.001"), Decimal::ZERO] {
                    let size = size(decimal(allocated), decimal(risk), 5, levels, step).unwrap();
                    let told = format!("{allocated} at {risk}%, in steps of {step}");
                    assert_eq!(size.quantity, Decimal::ZERO, "{told}");
                    assert_eq!(size.notional, Decimal::ZERO, "{told}");
                    assert_eq!(size.margin, Decimal::ZERO, "{told}");
                    assert_eq!(size.risk_amount, Decimal::ZERO, "{told}");
                }
            }
        }
        // The least that is risked makes the least position: one step.
        let least = size(decimal("1000"), decimal("0.05"), 5, &long, decimal("0.001")).unwrap();
        assert_eq!(least.quantity, decimal("0.001"));
        let less = size(
            decimal("1000"),
            decimal("0.049"),
            5,
            &long,
            decimal("0.001"),
        )
        .unwrap();
        assert_eq!(less.quantity, Decimal::ZERO);
    }

    /// MNT-001, DB-006: an amount and a ratio are told to eight decimal
    /// places, and without the zeros that end a fraction.
    #[test]
    fn an_amount_is_told_to_eight_places() {
        // 1% of 1000 is 10, and the stop is 1 below the entry: 10, worth
        // 1000. A third of it is the margin at 3x.
        let long = levels(Direction::Long, "100", "99", "103");
        let third = size(decimal("1000"), decimal("1"), 3, &long, fine()).unwrap();
        assert_eq!(third.notional, decimal("1000"));
        assert_eq!(third.margin, decimal("333.33333333"));
        // Two thirds, with the last place rounded.
        let thin = levels(Direction::Long, "100", "97", "102");
        assert_eq!(thin.reward_to_risk().unwrap(), decimal("0.66666667"));
        // 2.50% of 1000.0 over a distance of 2.50.
        let wordy = levels(Direction::Short, "100.00", "102.50", "95.000");
        let size = size(decimal("1000.0"), decimal("2.50"), 4, &wordy, fine()).unwrap();
        let written = size.to_json();
        for (name, value) in [
            ("quantity", "10"),
            ("notional", "1000"),
            ("margin", "250"),
            ("risk_amount", "25"),
            ("risk_per_trade_percent", "2.5"),
            ("reward_to_risk", "2"),
        ] {
            assert_eq!(written[name], value, "{name}");
        }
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
