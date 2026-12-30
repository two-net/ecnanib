//! Trade measurement: how the price moved while a position was open, and in
//! the follow-up window after it closed (ENX-002 to ENX-005), what the price
//! reached first after its exit (SLX-004, SLX-007, TPX-008), what its first
//! levels would have come to, had they been left unchanged (SLX-006,
//! TPX-007), and how far the price went in its favor since its take-profit
//! was moved last (TPX-005).
//!
//! A closed trade has one, written once its follow-up window has passed. It
//! holds the measured values and the version of the rule that measured them,
//! and none of the candles that they came from (DB-005). The rule is in
//! [`crate::experience::entries::measuring`].
//!
//! A distance is in the unit of the price, from the average fill price of
//! the entry. A report states it in percent of that price and in R.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "trade_measurements")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    /// A trade has one measurement.
    #[sea_orm(unique)]
    pub trade_id: i64,
    /// The candles that it was measured from, as the interface writes them:
    /// `1m`.
    pub interval: String,
    /// R: the distance from the entry to the stop-loss that the position
    /// was opened with. Null where it had none on the losing side of its
    /// entry: then nothing is stated in R.
    pub risk: Option<Decimal>,
    /// The furthest that the price went against the position while it was
    /// open, and in its favor. 0 if it never did.
    pub adverse_excursion: Decimal,
    pub favorable_excursion: Decimal,
    /// Whether the price moved 1R in favor of the entry first or 1R against
    /// it, while the position was open or in the follow-up window. Null
    /// where there is no R.
    pub first_r: Option<FirstR>,
    /// Whether one candle reached both, so that the move against the
    /// position was counted as first (ENX-003).
    pub ambiguous: bool,
    /// The lowest and the highest price of the follow-up window. Null where
    /// the exchange holds no candle of it.
    pub follow_up_low: Option<Decimal>,
    pub follow_up_high: Option<Decimal>,
    /// What the price reached first in the follow-up window, of a position
    /// that its stop-loss or a decision of the agent closed (SLX-004,
    /// SLX-007). Null of any other position, of one without the levels that
    /// it is judged by, and of one that version 1 of the rule measured.
    pub after_exit: Option<AfterExit>,
    /// Whether one candle reached both, so that the price less favorable to
    /// the position was counted as first (ENX-003). Null where nothing is
    /// judged.
    pub after_exit_ambiguous: Option<bool>,
    // What the stop-loss and the take-profit that the position was opened
    // with would have come to, had neither been moved: hypothetical,
    // wherever it is shown (SLX-006, ENX-004). Null of a position whose
    // levels were not moved or do not stand on their sides of its entry, and
    // of one that version 1 of the rule measured.
    /// Which of the two the price reached first, from the entry to the end
    /// of the follow-up window.
    pub unmoved_first: Option<super::entry_proposal::Reached>,
    /// Whether one candle reached both, so that the stop-loss was counted
    /// as first (ENX-003).
    pub unmoved_ambiguous: Option<bool>,
    /// The result for each unit of the base asset, in the quote asset, after
    /// the fees, the slippage and the funding that Paper mode assumes
    /// (EXC-011). A position that neither level closed is valued at the last
    /// price of the window.
    pub unmoved_result: Option<Decimal>,
    /// The furthest that the price went in favor of the position since its
    /// take-profit was moved last, while it was open: while the take-profit
    /// that was in force at its close stood (TPX-005). 0 if it never did.
    /// Null of a position whose take-profit was never moved, of which
    /// `favorable_excursion` says the same, and of one that version 1 or 2
    /// of the rule measured.
    pub favorable_since_move: Option<Decimal>,
    /// The version of the rule that measured it.
    pub rule_version: i32,
    pub measured_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "trade_id", to = "id")]
    pub trade: BelongsTo<super::trade::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// What the price reached first in the follow-up window after a position
/// closed.
///
/// Of a position that its stop-loss closed (SLX-004): the take-profit then
/// in force, a further 1R against the position, or neither. Of one that a
/// decision of the agent closed before either level was reached (SLX-007):
/// the stop-loss or the take-profit then in force, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum AfterExit {
    TakeProfit,
    /// Of a position that a decision closed.
    StopLoss,
    /// Of a position that its stop-loss closed: the price went on against
    /// it, by 1R beyond the stop-loss.
    FurtherRisk,
    /// The window passed before either.
    Neither,
}

/// Which way the price moved by 1R first after an entry (ENX-007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum FirstR {
    Favor,
    Against,
    /// The follow-up window passed before either.
    Neither,
}
