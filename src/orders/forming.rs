//! Forming an order to the exchange's trading rules (EXC-003).
//!
//! A price is a multiple of the pair's price step and a quantity of its
//! quantity step, or the exchange takes neither. Where a number is put on
//! its step, it moves to the side that risks no more than was decided:
//!
//! - A **quantity** goes down: a smaller position.
//! - A **stop-loss** and a **take-profit** go toward the entry: a loss no
//!   larger and a profit no further away than the levels that were sized.
//! - A **limit entry** goes to the better price: a long buys no higher and
//!   a short sells no lower.
//!
//! The Risk Guard checks the result against the same rules (RSK-002), so a
//! number that is off its step is refused there and never sent.

use sea_orm::prelude::Decimal;
use uuid::Uuid;

use crate::db::entity::trade::Direction;

/// The largest multiple of `step` that is no more than `value`. A step that
/// is none leaves the value as it is.
pub fn down(value: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return value;
    }
    (value - value % step).normalize()
}

/// The smallest multiple of `step` that is no less than `value`.
pub fn up(value: Decimal, step: Decimal) -> Decimal {
    let below = down(value, step);
    if step <= Decimal::ZERO || below == value {
        return below;
    }
    (below + step).normalize()
}

/// The stop-loss of a position of `direction`, on the price step.
pub fn stop_loss(direction: Direction, price: Decimal, step: Decimal) -> Decimal {
    match direction {
        Direction::Long => up(price, step),
        Direction::Short => down(price, step),
    }
}

/// The take-profit of a position of `direction`, on the price step.
pub fn take_profit(direction: Direction, price: Decimal, step: Decimal) -> Decimal {
    match direction {
        Direction::Long => down(price, step),
        Direction::Short => up(price, step),
    }
}

/// The price of a limit order that opens a position of `direction`, on the
/// price step.
pub fn limit_entry(direction: Direction, price: Decimal, step: Decimal) -> Decimal {
    match direction {
        Direction::Long => down(price, step),
        Direction::Short => up(price, step),
    }
}

/// A client identifier for a new order (EXC-005): the service's own, never
/// given twice, and of the 36 characters that Binance takes on both
/// markets.
pub fn client_order_id() -> String {
    format!("ecn-{}", Uuid::new_v4().simple())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// EXC-003: a number is put on its step exactly, and one that is on it
    /// stays.
    #[test]
    fn a_number_is_put_on_its_step() {
        for (value, step, below, above) in [
            ("88123.456", "0.1", "88123.4", "88123.5"),
            ("88123.4", "0.1", "88123.4", "88123.4"),
            ("0.0123456789", "0.001", "0.012", "0.013"),
            ("0.3", "0.1", "0.3", "0.3"),
            ("17", "5", "15", "20"),
            ("0.00000001", "0.00000001", "0.00000001", "0.00000001"),
            ("0.0004", "0.001", "0", "0.001"),
            ("88123.456", "0.25", "88123.25", "88123.5"),
        ] {
            let (value, step) = (decimal(value), decimal(step));
            assert_eq!(down(value, step).to_string(), below, "{value} down");
            assert_eq!(up(value, step).to_string(), above, "{value} up");
            assert!((down(value, step) % step).is_zero());
            assert!((up(value, step) % step).is_zero());
        }
        // No step: nothing to be on.
        assert_eq!(down(decimal("1.5"), Decimal::ZERO), decimal("1.5"));
        assert_eq!(up(decimal("1.5"), Decimal::ZERO), decimal("1.5"));
    }

    /// A level moves to the side that risks no more than was decided.
    #[test]
    fn a_level_moves_toward_the_entry() {
        let step = decimal("0.5");
        let (long, short) = (Direction::Long, Direction::Short);
        // A long loses below its entry and wins above it.
        assert_eq!(
            stop_loss(long, decimal("49000.2"), step),
            decimal("49000.5")
        );
        assert_eq!(
            take_profit(long, decimal("52000.2"), step),
            decimal("52000")
        );
        assert_eq!(
            limit_entry(long, decimal("50000.2"), step),
            decimal("50000")
        );
        // A short the other way round.
        assert_eq!(stop_loss(short, decimal("51000.2"), step), decimal("51000"));
        assert_eq!(
            take_profit(short, decimal("48000.2"), step),
            decimal("48000.5")
        );
        assert_eq!(
            limit_entry(short, decimal("50000.2"), step),
            decimal("50000.5")
        );
    }

    /// EXC-005: every order has an identifier of its own, which Binance
    /// takes: `^[\.A-Z\:/a-z0-9_-]{1,36}$`.
    #[test]
    fn a_client_identifier_is_unique_and_binance_takes_it() {
        let takes = regex::Regex::new(r"^[\.A-Z:/a-z0-9_-]{1,36}$").unwrap();
        let ids: std::collections::HashSet<String> = (0..500).map(|_| client_order_id()).collect();
        assert_eq!(ids.len(), 500);
        for id in &ids {
            assert!(takes.is_match(id), "{id}");
            assert!(id.starts_with("ecn-") && id.len() == 36, "{id}");
        }
    }
}
