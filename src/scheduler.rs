//! The in-process candle clock (ARC-003).
//!
//! Binance candles of every supported timeframe open and close on multiples
//! of their length since the Unix epoch, in UTC. The shortest timeframe is 15
//! minutes and divides the others, so one loop that wakes on every quarter
//! hour sees every candle close.

use std::{fmt, time::Duration};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{DeriveActiveEnum, EnumIter};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{AppState, agents, health::Job};

/// In the database a timeframe is written as it is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text")]
pub enum Timeframe {
    #[sea_orm(string_value = "15m")]
    M15,
    #[sea_orm(string_value = "1H")]
    H1,
    #[sea_orm(string_value = "4H")]
    H4,
    #[sea_orm(string_value = "1D")]
    D1,
}

impl Timeframe {
    pub const ALL: [Self; 4] = [Self::M15, Self::H1, Self::H4, Self::D1];

    /// The timeframe that `text` writes, as it is displayed.
    pub fn named(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|timeframe| timeframe.to_string() == text)
    }

    pub const fn seconds(self) -> i64 {
        match self {
            Self::M15 => 15 * 60,
            Self::H1 => 60 * 60,
            Self::H4 => 4 * 60 * 60,
            Self::D1 => 24 * 60 * 60,
        }
    }

    /// The first close of a candle of this length strictly after `now`: when
    /// an agent of the timeframe decides next.
    pub fn next_close(self, now: DateTime<Utc>) -> DateTime<Utc> {
        let step = self.seconds();
        let next = (now.timestamp().div_euclid(step) + 1) * step;
        DateTime::from_timestamp(next, 0).expect("a candle from now is a valid time")
    }
}

impl fmt::Display for Timeframe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::M15 => "15m",
            Self::H1 => "1H",
            Self::H4 => "4H",
            Self::D1 => "1D",
        })
    }
}

/// The wall clock is read again at least this often while waiting, so that a
/// suspended machine or a clock adjustment cannot shift a candle close.
const MAX_SLEEP: Duration = Duration::from_secs(30);

/// A candle close noticed later than this is skipped, not replayed (REL-001).
const LATE_TOLERANCE: TimeDelta = TimeDelta::seconds(60);

/// The first quarter-hour boundary strictly after `now`.
pub fn next_boundary(now: DateTime<Utc>) -> DateTime<Utc> {
    let step = Timeframe::M15.seconds();
    let next = (now.timestamp().div_euclid(step) + 1) * step;
    DateTime::from_timestamp(next, 0).expect("a quarter hour from now is a valid time")
}

/// The timeframes whose candle closes exactly at `boundary`.
pub fn closing_at(boundary: DateTime<Utc>) -> impl Iterator<Item = Timeframe> {
    Timeframe::ALL
        .into_iter()
        .filter(move |timeframe| boundary.timestamp().rem_euclid(timeframe.seconds()) == 0)
}

fn is_missed(boundary: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - boundary > LATE_TOLERANCE
}

/// Runs until `shutdown`. Work started at a candle close is spawned on
/// `tasks`, so that shutdown can wait for it.
pub async fn run(state: AppState, shutdown: CancellationToken, tasks: TaskTracker) {
    // A candle close is a fixed instant, so boundaries only move forward: none
    // is handled twice, even if the wall clock steps back.
    let mut after = Utc::now();
    loop {
        let boundary = next_boundary(after.max(Utc::now()));
        tracing::info!(%boundary, "next candle close");
        if !sleep_until(boundary, &shutdown).await {
            return;
        }
        after = boundary;
        at_close(&state, boundary, Utc::now(), &shutdown, &tasks);
    }
}

/// What the clock does at the candle close `boundary`, which it came to at
/// `now`: it starts the work of every timeframe that closes then, on
/// `tasks`, and tells service health. A close that it came to too late is
/// skipped, and is a pass that failed.
fn at_close(
    state: &AppState,
    boundary: DateTime<Utc>,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
    tasks: &TaskTracker,
) {
    if is_missed(boundary, now) {
        state.work.failed(Job::CandleClock, now);
        tracing::warn!(%boundary, %now, "candle close missed; skipped, not replayed");
        return;
    }
    for timeframe in closing_at(boundary) {
        let closed =
            agents::on_candle_close(state.clone(), timeframe, boundary, now, shutdown.clone());
        tasks.spawn(closed);
    }
    // How the cycles end is on record, each with its decision.
    state.work.done(Job::CandleClock, now);
}

/// Waits for the wall clock to reach `deadline`. Returns `false` if shutdown
/// was requested first.
pub async fn sleep_until(deadline: DateTime<Utc>, shutdown: &CancellationToken) -> bool {
    loop {
        let Ok(remaining) = (deadline - Utc::now()).to_std() else {
            return true;
        };
        if remaining.is_zero() {
            return true;
        }
        tokio::select! {
            () = shutdown.cancelled() => return false,
            () = tokio::time::sleep(remaining.min(MAX_SLEEP)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::Timeframe::{D1, H1, H4, M15};
    use super::*;

    fn at(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, hour, minute, second)
            .unwrap()
    }

    #[test]
    fn next_boundary_is_the_coming_quarter_hour() {
        assert_eq!(next_boundary(at(12, 7, 30)), at(12, 15, 0));
        assert_eq!(next_boundary(at(12, 14, 59)), at(12, 15, 0));
        assert_eq!(
            next_boundary(at(23, 59, 59)),
            at(0, 0, 0) + TimeDelta::days(1)
        );
    }

    #[test]
    fn next_boundary_is_strictly_after_now() {
        assert_eq!(next_boundary(at(12, 15, 0)), at(12, 30, 0));
    }

    #[test]
    fn each_timeframe_closes_on_its_own_boundaries() {
        let closing = |time| closing_at(time).collect::<Vec<_>>();
        assert_eq!(closing(at(12, 15, 0)), [M15]);
        assert_eq!(closing(at(13, 0, 0)), [M15, H1]);
        assert_eq!(closing(at(16, 0, 0)), [M15, H1, H4]);
        assert_eq!(closing(at(0, 0, 0)), [M15, H1, H4, D1]);
        assert_eq!(closing(at(12, 7, 30)), []);
    }

    #[test]
    fn a_late_wake_up_is_a_missed_close() {
        assert!(!is_missed(at(12, 15, 0), at(12, 15, 0)));
        assert!(!is_missed(at(12, 15, 0), at(12, 15, 5)));
        assert!(is_missed(at(12, 15, 0), at(12, 16, 1)));
        assert!(is_missed(at(12, 15, 0), at(14, 2, 0)));
    }

    #[tokio::test]
    async fn waiting_stops_at_shutdown() {
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        assert!(!sleep_until(Utc::now() + TimeDelta::hours(1), &shutdown).await);
        assert!(sleep_until(Utc::now() - TimeDelta::seconds(1), &shutdown).await);
    }

    /// Service health is told of every candle close: that its work was
    /// started, or that the clock came to it too late.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_clock_tells_service_health_of_a_close() {
        use crate::{agents::tests::service, db::testing};

        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (shutdown, tasks) = (CancellationToken::new(), TaskTracker::new());
        let told = || state.work.of(Job::CandleClock);
        assert_eq!(told().last, None);

        // In time: the work of the timeframes that close is started.
        let close = at(12, 15, 0);
        at_close(&state, close, at(12, 15, 1), &shutdown, &tasks);
        assert_eq!(tasks.len(), 1);
        assert_eq!(told().last, Some((at(12, 15, 1), false)));
        assert_eq!(told().failed_at, None);

        // Too late: nothing is started.
        let late = at(12, 30, 0) + LATE_TOLERANCE + TimeDelta::seconds(1);
        at_close(&state, at(12, 30, 0), late, &shutdown, &tasks);
        tasks.close();
        tasks.wait().await;
        assert_eq!(told().last, Some((late, true)));
        assert_eq!(told().failed_at, Some(late));
    }
}
