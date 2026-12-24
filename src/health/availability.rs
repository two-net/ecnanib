//! Availability (REL-004): how much of a month the service was up, as it
//! measured it itself.
//!
//! The SRS wants the service available 99.5% of each month, announced
//! maintenance aside, and leaves the number to be confirmed. This is how
//! the service knows where it stands:
//!
//! - **Runs.** A start adds a row to `service_runs` ([`begin`]). While the
//!   service runs it writes there every [`BEAT`] that it does ([`run`]),
//!   and a stop that it makes itself writes when ([`end`]). A run that
//!   broke off, because the service was killed or its host went down, ends
//!   where it last wrote: the time down is then counted up to [`BEAT`] too
//!   long, never too short.
//! - **Down** is the time of a month that no run covers ([`measure`]).
//! - **Announced maintenance** is the time down while an Administrator had
//!   new positions halted (RSK-008). Every user sees a halt on the pages of
//!   their agents, and reads its reason on the Risk page. So whoever
//!   operates the service halts new positions before a maintenance, says
//!   why, and resumes them after it. The SRS gives an Administrator no
//!   other way to announce anything (ADM-001), and this needs none.
//! - **A month** is a calendar month in UTC. Before the first run of the
//!   service nothing was measured, and nothing is counted.
//!
//! This is measured from inside. What a proxy or the network keeps from a
//! browser is not in it: `GET /health` is there to be asked from outside.

use std::time::Duration;

use chrono::{DateTime, Datelike, TimeDelta, TimeZone, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, QueryFilter,
    QueryOrder, Set, prelude::Expr,
};
use tokio_util::sync::CancellationToken;

use crate::{
    AppState,
    db::entity::{halt, service_run},
};

/// How much of a month the service is wanted to be available (REL-004), in
/// hundredths of a percent: 99.5%.
pub const WANTED: u32 = 9_950;

/// How often a run writes that it runs.
pub const BEAT: Duration = Duration::from_secs(30);

/// A stretch of time, from its start up to its end.
pub type Span = (DateTime<Utc>, DateTime<Utc>);

/// How available the service was in one month, or in what of it has been
/// measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
    /// From when it is measured: the start of the month, or the first run
    /// of the service if that came later.
    pub from: DateTime<Utc>,
    /// Up to when: the end of the month, or now.
    pub until: DateTime<Utc>,
    /// How long the service was down, announced or not.
    pub down: TimeDelta,
    /// How much of that was announced maintenance.
    pub announced: TimeDelta,
}

impl Month {
    /// The share of the time that the service was available, in hundredths
    /// of a percent, rounded down. Announced maintenance is no part of the
    /// time. None if nothing is left to measure.
    pub fn share(&self) -> Option<u32> {
        let counted = (self.until - self.from - self.announced).num_milliseconds();
        let down = (self.down - self.announced).num_milliseconds();
        if counted <= 0 {
            return None;
        }
        let up = i128::from(counted - down.clamp(0, counted));
        u32::try_from(up * 10_000 / i128::from(counted)).ok()
    }

    /// Whether the service was available as much as it is wanted to be.
    pub fn kept(&self) -> Option<bool> {
        self.share().map(|share| share >= WANTED)
    }
}

/// How the run before this one ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Before {
    /// When it stopped, or when it last wrote that it ran.
    pub ended_at: DateTime<Utc>,
    /// Whether the service stopped by itself. If not, the run broke off.
    pub stopped: bool,
    /// How long the service was down after it.
    pub down: TimeDelta,
}

/// The first instant of the month of `at`, in UTC.
pub fn month_start(at: DateTime<Utc>) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(at.year(), at.month(), 1, 0, 0, 0)
        .single()
        .expect("the first of a month is a time")
}

/// `spans` cut to what lies between `from` and `until`, in order, with
/// those that touch or overlap put together.
fn merged(spans: &[Span], from: DateTime<Utc>, until: DateTime<Utc>) -> Vec<Span> {
    let mut within: Vec<Span> = spans
        .iter()
        .map(|(start, end)| ((*start).max(from), (*end).min(until)))
        .filter(|(start, end)| start < end)
        .collect();
    within.sort();
    let mut merged: Vec<Span> = Vec::with_capacity(within.len());
    for (start, end) in within {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// How available the service was from `from` until `until`.
///
/// `runs` are the stretches that the service ran, and `halted` those that
/// new positions were halted for. What no run covers is time down, and what
/// of that lies within a halt was announced.
pub fn measure(from: DateTime<Utc>, until: DateTime<Utc>, runs: &[Span], halted: &[Span]) -> Month {
    let mut gaps = Vec::new();
    let mut covered = from;
    for (start, end) in merged(runs, from, until) {
        if start > covered {
            gaps.push((covered, start));
        }
        covered = end;
    }
    if until > covered {
        gaps.push((covered, until));
    }
    let length = |spans: &[Span]| {
        spans
            .iter()
            .fold(TimeDelta::zero(), |sum, (start, end)| sum + (*end - *start))
    };
    let halted = merged(halted, from, until);
    let mut announced = TimeDelta::zero();
    for (start, end) in &gaps {
        announced += length(&merged(&halted, *start, *end));
    }
    Month {
        from,
        until,
        down: length(&gaps),
        announced,
    }
}

/// The stretches that new positions were halted for, as the rows of `halts`
/// tell them, oldest first. A halt that is in force lasts until `until`.
fn halted(rows: &[halt::Model], until: DateTime<Utc>) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut since = None;
    for row in rows {
        match (row.halted, since) {
            (true, None) => since = Some(row.changed_at),
            (false, Some(from)) => {
                spans.push((from, row.changed_at));
                since = None;
            }
            _ => {}
        }
    }
    if let Some(from) = since {
        spans.push((from, until));
    }
    spans
}

/// When `run` ended, as far as its row tells.
fn ended(run: &service_run::Model) -> DateTime<Utc> {
    run.stopped_at.unwrap_or(run.seen_at).max(run.started_at)
}

/// How available the service was in the month of `now` so far, and in the
/// month before it. None for a month that no run of the service reaches
/// into: nothing was measured then.
///
/// `running` is the run that this service is, which counts up to `now`.
/// Every other run counts up to where its row ends.
pub async fn months(
    db: &impl ConnectionTrait,
    running: Option<i64>,
    now: DateTime<Utc>,
) -> Result<[Option<Month>; 2], DbErr> {
    let this = month_start(now);
    let last = month_start(this - TimeDelta::days(1));
    let first = service_run::Entity::find()
        .order_by_asc(service_run::Column::Id)
        .one(db)
        .await?;
    let Some(first) = first.map(|first| first.started_at) else {
        return Ok([None, None]);
    };
    let recent = Condition::any()
        .add(service_run::Column::SeenAt.gte(last))
        .add(service_run::Column::StoppedAt.gte(last));
    let rows = service_run::Entity::find()
        .filter(recent)
        .order_by_asc(service_run::Column::Id)
        .all(db)
        .await?;
    let runs: Vec<Span> = rows
        .iter()
        .map(|run| {
            let end = if Some(run.id) == running {
                now
            } else {
                ended(run)
            };
            (run.started_at, end)
        })
        .collect();
    let halts = halt::Entity::find()
        .order_by_asc(halt::Column::Id)
        .all(db)
        .await?;
    let halted = halted(&halts, now);
    let month = |from: DateTime<Utc>, until: DateTime<Utc>| {
        let from = from.max(first);
        (from < until).then(|| measure(from, until, &runs, &halted))
    };
    Ok([month(this, now), month(last, this.min(now))])
}

/// How the run before the run `run` ended. None for the first run.
pub async fn before(db: &impl ConnectionTrait, run: i64) -> Result<Option<Before>, DbErr> {
    let Some(this) = service_run::Entity::find_by_id(run).one(db).await? else {
        return Ok(None);
    };
    let before = service_run::Entity::find()
        .filter(service_run::Column::Id.lt(run))
        .order_by_desc(service_run::Column::Id)
        .one(db)
        .await?;
    Ok(before.map(|before| {
        let ended_at = ended(&before);
        Before {
            ended_at,
            stopped: before.stopped_at.is_some(),
            down: (this.started_at - ended_at).max(TimeDelta::zero()),
        }
    }))
}

/// Records that the service begins to serve at `now`, and returns its run.
/// Logs how long the service was down, and whether the run before stopped
/// or broke off.
pub async fn begin(db: &impl ConnectionTrait, now: DateTime<Utc>) -> Result<i64, DbErr> {
    let run = service_run::ActiveModel {
        started_at: Set(now),
        seen_at: Set(now),
        stopped_at: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await?
    .id;
    match before(db, run).await? {
        None => tracing::info!(run, "the first run of the service begins"),
        Some(before) => {
            let (ended_at, down_seconds) = (before.ended_at, before.down.num_seconds());
            if before.stopped {
                tracing::info!(run, %ended_at, down_seconds, "the service was down after a stop");
            } else {
                // LOG-005.
                tracing::warn!(
                    run,
                    %ended_at,
                    down_seconds,
                    "the service was down after its run before broke off"
                );
            }
        }
    }
    Ok(run)
}

/// Writes that the run `run` runs at `now`.
pub async fn beat(db: &impl ConnectionTrait, run: i64, now: DateTime<Utc>) -> Result<(), DbErr> {
    service_run::Entity::update_many()
        .col_expr(service_run::Column::SeenAt, Expr::value(now))
        .filter(service_run::Column::Id.eq(run))
        .exec(db)
        .await?;
    Ok(())
}

/// Records that the service stops the run `run` at `now`, by itself.
pub async fn end(db: &impl ConnectionTrait, run: i64, now: DateTime<Utc>) -> Result<(), DbErr> {
    service_run::Entity::update_many()
        .col_expr(service_run::Column::SeenAt, Expr::value(now))
        .col_expr(service_run::Column::StoppedAt, Expr::value(Some(now)))
        .filter(service_run::Column::Id.eq(run))
        .exec(db)
        .await?;
    Ok(())
}

/// Writes every [`BEAT`] that the run `run` runs, until `shutdown`.
pub async fn run(state: AppState, run: i64, shutdown: CancellationToken) {
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(BEAT) => {}
        }
        if let Err(error) = beat(&state.db, run, Utc::now()).await {
            tracing::warn!(run, %error, "the service could not write that it runs");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing;

    /// A time of December 2026, in UTC.
    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
    }

    fn minutes(count: i64) -> TimeDelta {
        TimeDelta::minutes(count)
    }

    #[test]
    fn a_month_starts_on_its_first_in_utc() {
        assert_eq!(month_start(at(24, 13, 5)), at(1, 0, 0));
        assert_eq!(month_start(at(1, 0, 0)), at(1, 0, 0));
        let january = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();
        assert_eq!(month_start(january + minutes(1)), january);
        assert_eq!(month_start(january - minutes(1)), at(1, 0, 0));
    }

    /// REL-004: what no run covers is time down, and the share is what is
    /// left of the time.
    #[test]
    fn the_time_between_two_runs_is_down() {
        let (from, until) = (at(1, 0, 0), at(11, 0, 0));
        // One run that covers it all.
        let whole = measure(
            from,
            until,
            &[(at(1, 0, 0) - minutes(5), at(12, 0, 0))],
            &[],
        );
        assert_eq!(whole.down, TimeDelta::zero());
        assert_eq!(whole.announced, TimeDelta::zero());
        assert_eq!(whole.share(), Some(10_000));
        assert_eq!(whole.kept(), Some(true));

        // Ten days are 14,400 minutes. Down for 72 of them: 99.5%.
        let runs = [(at(1, 0, 0), at(3, 10, 0)), (at(3, 11, 12), at(11, 0, 0))];
        let broken = measure(from, until, &runs, &[]);
        assert_eq!(broken.down, minutes(72));
        assert_eq!(broken.share(), Some(9_950));
        assert_eq!(broken.kept(), Some(true));
        // One minute more is below what is wanted. The share is rounded
        // down, so that it never tells more than was.
        let runs = [(at(1, 0, 0), at(3, 10, 0)), (at(3, 11, 13), at(11, 0, 0))];
        let below = measure(from, until, &runs, &[]);
        assert_eq!(below.down, minutes(73));
        assert_eq!(below.share(), Some(9_949));
        assert_eq!(below.kept(), Some(false));

        // Before the first run and after the last one of the period, the
        // service was down as well. The order of the runs does not matter,
        // and one that lies within another adds nothing.
        let runs = [
            (at(5, 0, 0), at(9, 0, 0)),
            (at(2, 0, 0), at(4, 0, 0)),
            (at(2, 6, 0), at(3, 0, 0)),
        ];
        let ragged = measure(from, until, &runs, &[]);
        assert_eq!(ragged.down, TimeDelta::days(1 + 1 + 2));
        assert_eq!(ragged.share(), Some(6_000));

        // No run at all: down throughout.
        let never = measure(from, until, &[], &[]);
        assert_eq!(never.down, TimeDelta::days(10));
        assert_eq!(never.share(), Some(0));
        // No time, no share.
        assert_eq!(measure(from, from, &[], &[]).share(), None);
    }

    /// REL-004: the time down while new positions were halted is announced
    /// maintenance, and no part of the time that is measured.
    #[test]
    fn the_time_down_within_a_halt_is_announced_maintenance() {
        let (from, until) = (at(1, 0, 0), at(11, 0, 0));
        // Down for two hours on the third, and for 73 minutes on the fifth.
        let runs = [
            (at(1, 0, 0), at(3, 10, 0)),
            (at(3, 12, 0), at(5, 10, 0)),
            (at(5, 11, 13), at(11, 0, 0)),
        ];
        let unannounced = measure(from, until, &runs, &[]);
        assert_eq!(unannounced.down, minutes(120 + 73));
        assert_eq!(unannounced.kept(), Some(false));

        // New positions were halted before the first, and resumed after it.
        let halts = [(at(3, 9, 30), at(3, 12, 30))];
        let announced = measure(from, until, &runs, &halts);
        assert_eq!(announced.down, minutes(120 + 73));
        assert_eq!(announced.announced, minutes(120));
        // 73 minutes down in 14,400 less 120.
        assert_eq!(announced.share(), Some(9_948));

        // A halt that covers part of the time down announces that part: one
        // that came when the service was down already, and one that was
        // resumed before the service was back.
        let late = measure(from, until, &runs, &[(at(3, 11, 0), at(3, 13, 0))]);
        assert_eq!(late.announced, minutes(60));
        let short = measure(from, until, &runs, &[(at(3, 9, 0), at(3, 10, 20))]);
        assert_eq!(short.announced, minutes(20));
        // A halt while the service ran announces nothing.
        let apart = measure(from, until, &runs, &[(at(4, 0, 0), at(4, 6, 0))]);
        assert_eq!(apart.announced, TimeDelta::zero());
        assert_eq!(apart.share(), unannounced.share());

        // Down for the whole of what is measured, and all of it announced:
        // nothing is left to tell a share of.
        let all = measure(from, until, &[], &[(from - minutes(1), until)]);
        assert_eq!(all.announced, all.down);
        assert_eq!((all.share(), all.kept()), (None, None));
    }

    #[test]
    fn a_halt_lasts_until_it_is_resumed() {
        let row = |id: i64, halted: bool, changed_at: DateTime<Utc>| halt::Model {
            id,
            halted,
            actor_user_id: None,
            reason: None,
            changed_at,
        };
        let now = at(20, 0, 0);
        assert_eq!(halted(&[], now), []);
        let rows = [
            row(1, true, at(2, 0, 0)),
            row(2, false, at(2, 6, 0)),
            row(3, true, at(9, 0, 0)),
        ];
        assert_eq!(
            halted(&rows, now),
            [(at(2, 0, 0), at(2, 6, 0)), (at(9, 0, 0), now)]
        );
        assert_eq!(halted(&rows[..2], now), [(at(2, 0, 0), at(2, 6, 0))]);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    async fn stored(db: &sea_orm::DatabaseConnection) -> Vec<service_run::Model> {
        service_run::Entity::find()
            .order_by_asc(service_run::Column::Id)
            .all(db)
            .await
            .unwrap()
    }

    /// REL-004: the service records its runs, and tells from them how much
    /// of this month and of the month before it was available.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_runs_of_the_service_tell_how_available_it_was() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let november =
            |day: u32, hour: u32| Utc.with_ymd_and_hms(2026, 11, day, hour, 0, 0).unwrap();

        // Nothing was measured before the first run.
        let none = months(&db, None, at(1, 0, 0)).await.unwrap();
        assert_eq!(none, [None, None]);

        // The first run begins on 21 November, writes that it runs, and is
        // stopped on 2 December at 10:00.
        let first = begin(&db, november(21, 0)).await.unwrap();
        assert_eq!(before(&db, first).await.unwrap(), None);
        beat(&db, first, november(30, 0)).await.unwrap();
        let running = months(&db, Some(first), at(1, 12, 0)).await.unwrap();
        let [Some(this), Some(last)] = running else {
            panic!("{running:?}");
        };
        // A run that goes on counts up to now, whenever it last wrote.
        assert_eq!((this.from, this.until), (at(1, 0, 0), at(1, 12, 0)));
        assert_eq!((this.down, this.share()), (TimeDelta::zero(), Some(10_000)));
        // The month before is measured from the first run on.
        assert_eq!((last.from, last.until), (november(21, 0), at(1, 0, 0)));
        assert_eq!((last.down, last.share()), (TimeDelta::zero(), Some(10_000)));
        end(&db, first, at(2, 10, 0)).await.unwrap();
        let rows = stored(&db).await;
        assert_eq!(rows[0].started_at, november(21, 0));
        assert_eq!(rows[0].seen_at, at(2, 10, 0));
        assert_eq!(rows[0].stopped_at, Some(at(2, 10, 0)));

        // The second run begins half an hour later. It breaks off: it last
        // wrote on the fourth at 08:00.
        let second = begin(&db, at(2, 10, 30)).await.unwrap();
        let after_a_stop = Before {
            ended_at: at(2, 10, 0),
            stopped: true,
            down: minutes(30),
        };
        assert_eq!(before(&db, second).await.unwrap(), Some(after_a_stop));
        beat(&db, second, at(4, 8, 0)).await.unwrap();
        assert_eq!(stored(&db).await[1].stopped_at, None);

        // The third begins 45 minutes after that, while new positions are
        // halted since the fourth at 08:30: the halt came when the service
        // was down already, and is resumed at 09:00.
        let third = begin(&db, at(4, 8, 45)).await.unwrap();
        let after_a_break = Before {
            ended_at: at(4, 8, 0),
            stopped: false,
            down: minutes(45),
        };
        assert_eq!(before(&db, third).await.unwrap(), Some(after_a_break));
        for (halted, changed_at) in [(true, at(4, 8, 30)), (false, at(4, 9, 0))] {
            halt::ActiveModel {
                halted: Set(halted),
                actor_user_id: Set(None),
                reason: Set(None),
                changed_at: Set(changed_at),
                ..Default::default()
            }
            .insert(&db)
            .await
            .unwrap();
        }

        let now = at(11, 0, 0);
        let told = months(&db, Some(third), now).await.unwrap();
        let [Some(this), Some(last)] = told else {
            panic!("{told:?}");
        };
        assert_eq!((this.from, this.until), (at(1, 0, 0), now));
        assert_eq!(this.down, minutes(30 + 45));
        assert_eq!(this.announced, minutes(15));
        // 60 minutes down in 14,400 less 15.
        assert_eq!(this.share(), Some(9_958));
        assert_eq!(this.kept(), Some(true));
        assert_eq!(last.down, TimeDelta::zero());

        // Without the run that goes on, the service counts as down since
        // that run last wrote.
        let stale = months(&db, None, now).await.unwrap()[0].unwrap();
        assert_eq!(stale.down, minutes(30 + 45) + (now - at(4, 8, 45)));

        // In January, December is the month before, and whole.
        let january = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();
        let later = months(&db, Some(third), january + minutes(90)).await;
        let [Some(this), Some(last)] = later.unwrap() else {
            panic!("no month is told");
        };
        assert_eq!((this.from, this.until), (january, january + minutes(90)));
        assert_eq!(this.down, TimeDelta::zero());
        assert_eq!((last.from, last.until), (at(1, 0, 0), january));
        assert_eq!((last.down, last.announced), (minutes(75), minutes(15)));
    }
}
