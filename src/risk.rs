//! The Risk Guard (RSK-002): fixed program logic that every proposed order
//! passes before it is sent (DEC-009).
//!
//! No provider output reaches this module: it is given the agent and the
//! plan that the system computed, and it answers with a [`Verdict`]. The
//! decision record keeps the verdict (DEC-013).
//!
//! **Not built yet.** Issue #13 writes the checks against the limits of
//! Table 3 and the exchange's trading rules. Until then [`guard`] passes
//! nothing, so no cycle can end in an order.

use sea_orm::prelude::Decimal;
use serde_json::{Value, json};

use crate::{
    agents::settings::written,
    config::RiskSettings,
    db::entity::{agent, decision::Action, trade::Direction},
    decisions::sizing::Size,
};

/// What a cycle would do, as the system computed it from a proposal that
/// the Risk Reviewer approved: the action, its levels and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Never hold: a cycle that holds orders nothing.
    pub action: Action,
    /// Of the position that is opened. None for a close or an adjust.
    pub direction: Option<Direction>,
    /// Whether an entry rests in the book at `entry_price`. None where
    /// nothing is opened.
    pub entry_at_limit: Option<bool>,
    /// The price of a limit entry, or the price at the decision for a market
    /// entry.
    pub entry_price: Option<Decimal>,
    pub stop_loss: Option<Decimal>,
    pub take_profit: Option<Decimal>,
    /// Of the position that is opened.
    pub size: Option<Size>,
}

impl Plan {
    /// The plan as a decision record holds it. Prices are text, so that
    /// they stay exact (DB-006).
    pub fn to_json(&self) -> Value {
        json!({
            "direction": self.direction.map(|direction| match direction {
                Direction::Long => "long",
                Direction::Short => "short",
            }),
            "entry_type": self.entry_at_limit.map(|limit| if limit { "limit" } else { "market" }),
            "entry_price": self.entry_price.map(written),
            "stop_loss": self.stop_loss.map(written),
            "take_profit": self.take_profit.map(written),
            "size": self.size.as_ref().map(Size::to_json),
        })
    }
}

/// One reason why the Risk Guard did not pass a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The rule, by a name that does not change.
    pub rule: &'static str,
    /// For the user.
    pub detail: String,
}

/// The Risk Guard's result for one plan (RSK-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub passed: bool,
    /// Every rule that the plan broke. Empty if it passed.
    pub refusals: Vec<Refusal>,
}

impl Verdict {
    /// The verdict as a decision record holds it.
    pub fn to_json(&self) -> Value {
        let refusals: Vec<Value> = self
            .refusals
            .iter()
            .map(|refusal| json!({ "rule": refusal.rule, "detail": refusal.detail }))
            .collect();
        json!({ "passed": self.passed, "refusals": refusals })
    }
}

/// The rule that refuses every plan until the checks exist.
pub const NOT_BUILT: &str = "not_built";

/// Checks `plan` for `agent` against `limits`.
///
/// Issue #13 writes the checks. Until then nothing passes: an order that no
/// guard has checked is not sent (DEC-009).
pub fn guard(_agent: &agent::Model, _plan: &Plan, _limits: &RiskSettings) -> Verdict {
    Verdict {
        passed: false,
        refusals: vec![Refusal {
            rule: NOT_BUILT,
            detail: "The Risk Guard is not built yet, and no order is sent without its check."
                .to_owned(),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        decisions::snapshot::tests::agent, exchange::MarketType, scheduler::Timeframe, testutil,
    };

    /// DEC-009: until the Risk Guard is built, it passes nothing, and says
    /// why.
    #[test]
    fn nothing_passes_a_guard_that_is_not_built() {
        let plan = Plan {
            action: Action::Close,
            direction: None,
            entry_at_limit: None,
            entry_price: None,
            stop_loss: None,
            take_profit: None,
            size: None,
        };
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let verdict = guard(&agent, &plan, &testutil::settings().risk);
        assert!(!verdict.passed);
        assert_eq!(verdict.refusals.len(), 1);
        assert_eq!(verdict.refusals[0].rule, NOT_BUILT);
        let stored = verdict.to_json();
        assert_eq!(stored["passed"], false);
        assert_eq!(stored["refusals"][0]["rule"], "not_built");
        assert!(
            stored["refusals"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("not built yet")
        );
        assert_eq!(
            plan.to_json(),
            json!({
                "direction": null,
                "entry_type": null,
                "entry_price": null,
                "stop_loss": null,
                "take_profit": null,
                "size": null,
            })
        );
    }
}
