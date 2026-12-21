//! Where agents run (ARC-001).

use chrono::{DateTime, Utc};

use crate::{AppState, scheduler::Timeframe};

/// Called by the scheduler when a candle of `timeframe` closes.
///
/// Issue #12 starts one decision cycle here for every running agent of that
/// timeframe. Until then a candle close is only recorded.
pub async fn on_candle_close(_state: AppState, timeframe: Timeframe, close_time: DateTime<Utc>) {
    tracing::info!(%timeframe, %close_time, "candle close");
}
