//! Stop-loss experience (SLX-001 to SLX-010): each provider's measured
//! record on stop-losses. How far from the entry a stop-loss stood, whether
//! it closed its position, and what the price did afterwards.
//!
//! It is counted from what the service records of a position anyway, and
//! adds nothing of its own to a decision cycle:
//!
//! - **Recorded.** The entry proposal of a position holds its stop-loss as
//!   proposed and as placed, and the volatility measure of its cycle
//!   ([`entries::record`](super::entries::record)). Every later move of the
//!   stop-loss is a protective order change, with the old and the new
//!   price, the time, the cause and the models that proposed and approved
//!   it ([`ledger::levels`](crate::orders::ledger::levels)). The trade
//!   holds what closed the position (SLX-001).
//! - **Measured.** The [sweep](super::entries::sweep) of entry experience
//!   measures a closed position once, by the rule of
//!   [`measuring`](super::entries::measuring): the adverse excursion, what
//!   the price reached first after the exit, and what the first levels
//!   would have come to where one was moved (SLX-002, ENX-002 to ENX-005).
//! - **Reported.** [`report`] counts what is recorded and measured of each
//!   model as Strategist and as Risk Reviewer (SLX-003 to SLX-009), and by
//!   provider for the comparison (SLX-010).
//! - **Told.** [`summary`] says in a few lines what a model's own
//!   stop-losses came to, for its prompt as Strategist or Risk Reviewer
//!   (SLX-010).
//!
//! # What closes a position
//!
//! A position is closed by its stop-loss, by its take-profit, by a decision
//! of the agent, by its user, by the service for lack of a stop-loss
//! (RSK-004), or by something outside the service (EXC-008). The service
//! closes no position at a loss limit: a limit of RSK-006 pauses or stops
//! the agent, and its position stays under its stop-loss. So a report has no
//! close by a risk limit to count.
//!
//! # What moves a stop-loss
//!
//! A decision of the agent to adjust its protective orders, and nothing
//! else. A protective order that the service places again rests at the
//! price it had.

pub mod report;
pub mod summary;
