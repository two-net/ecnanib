//! How an amount is written for a person: with its thousands apart, to as
//! many decimal places as it is worth telling, and, where it was made or
//! lost, with its sign and the color that goes with it.
//!
//! Every amount is kept exact, in the database and in a record. It is
//! rounded only here, as it is written.

use std::fmt;

use sea_orm::prelude::Decimal;
use serde_json::{Value, json};

/// A number as a page tells it, exact and with its thousands apart. The
/// script writes a price that moves in the same way.
pub fn grouped(number: Decimal) -> String {
    grouped_to(number, 0)
}

/// [`grouped`], with `places` decimal places at least: prices that stand
/// under one another are told alike.
pub fn grouped_to(number: Decimal, places: u32) -> String {
    let exact = number.normalize();
    let mut padded = exact;
    if exact.scale() < places {
        padded.rescale(places);
    }
    let written = padded.to_string();
    let (sign, digits) = match written.strip_prefix('-') {
        Some(digits) => ("\u{2212}", digits),
        None => ("", written.as_str()),
    };
    let (whole, part) = digits.split_at(digits.find('.').unwrap_or(digits.len()));
    let mut told = String::from(sign);
    for (nth, digit) in whole.char_indices() {
        if nth > 0 && (whole.len() - nth) % 3 == 0 {
            told.push(',');
        }
        told.push(digit);
    }
    told.push_str(part);
    told
}

/// An amount of money that somebody typed, such as a capital: exact to the
/// eighth decimal place, and with two at least. One that is computed is told
/// [`to_places`], of what it is a part of.
pub fn money(amount: Decimal) -> String {
    grouped_to(amount.round_dp(8), 2)
}

/// How many decimal places an amount takes that is a part of `whole`, such
/// as what was made of a capital: as many as tell a hundredth of a percent
/// of it, and two at least. So 1,000 dollars take two, and half a bitcoin
/// takes five. The script of a page is told the number, and counts with it.
pub fn places_of(whole: Decimal) -> u32 {
    let least = whole.abs() / Decimal::from(10_000);
    let tells = |places: &u32| Decimal::new(1, *places) <= least;
    match whole.is_zero() {
        true => 2,
        false => (2..8).find(tells).unwrap_or(8),
    }
}

/// `amount` to `places` decimal places, no more and no fewer.
pub fn to_places(amount: Decimal, places: u32) -> String {
    grouped_to(amount.round_dp(places), places)
}

/// The same with its sign, whichever it is.
pub fn signed_to(amount: Decimal, places: u32) -> String {
    let sign = match amount.round_dp(places) > Decimal::ZERO {
        true => "+",
        false => "",
    };
    format!("{sign}{}", to_places(amount, places))
}

/// A net result against what the trade stood to lose at its first
/// stop-loss: "+1.25R" made one and a quarter times what was at risk, and
/// "−1.00R" lost all of it.
pub fn in_risk_units(times: Decimal) -> String {
    format!("{}R", signed_to(times, 2))
}

/// An amount of US dollars, such as a cost: in cents. One below 100 dollars
/// that is no whole number of cents is told to the hundredth of a cent, as
/// what a call to a model costs is.
pub fn usd(amount: Decimal) -> String {
    let fine = amount.round_dp(4);
    let in_cents = fine.abs() >= Decimal::ONE_HUNDRED || fine == fine.round_dp(2);
    in_dollars(&to_places(fine, if in_cents { 2 } else { 4 }))
}

/// `written` as an amount of US dollars: its sign stays before all of it.
fn in_dollars(written: &str) -> String {
    let digits = written.trim_start_matches(['+', '\u{2212}']);
    let sign = &written[..written.len() - digits.len()];
    format!("{sign}${digits}")
}

/// A figure as a page shows it. One that was made or lost has its sign, and
/// the color of it: the color says nothing that the sign does not
/// (ANI-005).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// `rise` or `fall`, as the styles name the two. Empty for a figure that
    /// is neither.
    pub tone: &'static str,
}

impl Shown {
    /// What was made, or lost, to `places` decimal places.
    pub fn made(amount: Decimal, places: u32) -> Self {
        Self {
            text: signed_to(amount, places),
            tone: tone(amount.round_dp(places)),
        }
    }

    /// The same, of US dollars.
    pub fn made_in_dollars(amount: Decimal, places: u32) -> Self {
        let made = Self::made(amount, places);
        Self {
            text: in_dollars(&made.text),
            ..made
        }
    }

    /// The same figure, with what it is a figure of after it.
    pub fn of(mut self, unit: &str) -> Self {
        self.text.push(' ');
        self.text.push_str(unit);
        self
    }

    /// The figure as the programming interface tells it (API-004): its text
    /// as a page shows it, and whether it was made or lost.
    pub fn told(&self) -> Value {
        json!({ "text": self.text, "tone": self.tone })
    }
}

impl From<String> for Shown {
    fn from(text: String) -> Self {
        Self { text, tone: "" }
    }
}

impl fmt::Display for Shown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

/// The class of the style sheet for an amount that was made, or lost.
pub fn tone(amount: Decimal) -> &'static str {
    match amount {
        amount if amount > Decimal::ZERO => "rise",
        amount if amount < Decimal::ZERO => "fall",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// UI-005: what an agent made is told to a hundredth of a percent of
    /// what it was given, whatever asset that is: a result in bitcoin is
    /// not rounded to nothing.
    #[test]
    fn an_amount_takes_the_places_that_its_whole_asks_for() {
        for (whole, places) in [
            ("0", 2),
            ("250000", 2),
            ("1000", 2),
            ("100", 2),
            ("99", 3),
            ("0.5", 5),
            ("-0.5", 5),
            ("0.0000001", 8),
        ] {
            assert_eq!(places_of(decimal(whole)), places, "{whole}");
        }
        assert_eq!(signed_to(decimal("0.0123456"), 5), "+0.01235");
        assert_eq!(signed_to(decimal("-1234.5"), 2), "\u{2212}1,234.50");
        // Nothing has no sign, and neither has what is rounded to nothing.
        assert_eq!(signed_to(decimal("0.004"), 2), "0.00");
        assert_eq!(signed_to(decimal("-0.004"), 2), "0.00");
        assert_eq!(to_places(decimal("4111.4856"), 2), "4,111.49");
    }

    /// COST-004: amounts of dollars that stand under one another have the
    /// same look, whether their last digit is a zero or not.
    #[test]
    fn dollars_are_written_in_cents_or_to_the_hundredth_of_one() {
        for (amount, written) in [
            ("0", "$0.00"),
            ("3.5", "$3.50"),
            ("40", "$40.00"),
            ("0.419", "$0.4190"),
            ("0.4364", "$0.4364"),
            ("0.00335", "$0.0034"),
            ("0.00004", "$0.00"),
            ("-0.00004", "$0.00"),
            ("99.99996", "$100.00"),
            ("1234.5678", "$1,234.57"),
            ("-12.34567", "\u{2212}$12.3457"),
        ] {
            assert_eq!(usd(decimal(amount)), written, "{amount}");
        }
    }

    /// What was made or lost says so by its sign, and its color says the
    /// same. What is rounded to nothing has neither.
    #[test]
    fn what_was_made_has_its_sign_and_the_color_of_it() {
        let shown = |text: &str, tone| Shown {
            text: text.to_owned(),
            tone,
        };
        let made = Shown::made(decimal("177.1277"), 2).of("USDT");
        assert_eq!(made, shown("+177.13 USDT", "rise"));
        let lost = Shown::made(decimal("-0.0123456"), 5).of("BTC");
        assert_eq!(lost, shown("\u{2212}0.01235 BTC", "fall"));
        for nothing in ["0", "0.004", "-0.004"] {
            assert_eq!(Shown::made(decimal(nothing), 2), shown("0.00", ""));
        }
        let dollars = |amount: &str| Shown::made_in_dollars(decimal(amount), 2);
        assert_eq!(dollars("175.4342"), shown("+$175.43", "rise"));
        assert_eq!(dollars("-1234.5"), shown("\u{2212}$1,234.50", "fall"));
        assert_eq!(dollars("0"), shown("$0.00", ""));
    }
}
