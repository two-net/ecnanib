//! Take-profit experience (TPX-001 to TPX-010): each provider's measured
//! record on take-profits. How far from the entry a take-profit stood,
//! whether it was reached, and how much of the move the position kept.
//!
//! Like [stop-loss experience](super::stop_losses), it is counted from what
//! the service records of a position anyway, and adds nothing of its own to
//! a decision cycle:
//!
//! - **Recorded.** The entry proposal of a position holds its take-profit as
//!   proposed and as placed ([`entries::record`](super::entries::record)).
//!   Its distance from the entry is the distance from the average fill price
//!   to the take-profit as placed: in percent of that price, and in R, which
//!   is the planned reward-to-risk ratio. Every later move of the
//!   take-profit is a protective order change, with the old and the new
//!   price, the time, the cause and the models that proposed and approved it
//!   ([`ledger::levels`](crate::orders::ledger::levels)). The trade holds
//!   what closed the position (TPX-001).
//! - **Measured.** The [sweep](super::entries::sweep) of entry experience
//!   measures a closed position once, by the rule of
//!   [`measuring`](super::entries::measuring): the favorable excursion, the
//!   low and the high of the follow-up window, what the price reached first
//!   after a decision closed it, what its first levels would have come to
//!   where one was moved, and how far the price went in its favor since its
//!   take-profit was moved last (TPX-002, ENX-002 to ENX-005).
//! - **Reported.** [`report`] counts what is recorded and measured of each
//!   model as Strategist and as Risk Reviewer (TPX-003 to TPX-009), and by
//!   provider for the comparison (TPX-010).
//! - **Told.** [`summary`] says in a few lines what a model's own
//!   take-profits came to, for its prompt as Strategist or Risk Reviewer
//!   (TPX-010).
//!
//! # What moves a take-profit
//!
//! A decision of the agent to adjust its protective orders, and nothing
//! else: see [stop-loss experience](super::stop_losses). A decision that
//! moves the stop-loss and leaves the take-profit where it stood is no move
//! of the take-profit.

pub mod report;
pub mod summary;
