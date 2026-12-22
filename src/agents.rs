//! Where agents run (ARC-001), and how one that runs is paused.

use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, QueryFilter, prelude::Expr,
};
use serde_json::{Value, json};

use crate::{
    AppState, audit,
    db::entity::{agent, notification},
    notifications,
    scheduler::Timeframe,
};

/// Called by the scheduler when a candle of `timeframe` closes.
///
/// Issue #12 starts one decision cycle here for every running agent of that
/// timeframe. Until then a candle close is only recorded.
pub async fn on_candle_close(_state: AppState, timeframe: Timeframe, close_time: DateTime<Utc>) {
    tracing::info!(%timeframe, %close_time, "candle close");
}

/// Why agents are paused, as the audit trail holds it (AGT-004).
pub struct Pause {
    /// The name of the cause.
    pub cause: &'static str,
    /// What the cause is about, by name: the service of a credential, or a
    /// model. An identifier, never an address or a secret.
    pub about: (&'static str, Value),
    /// The user whose action it follows from, or nobody for the service
    /// itself.
    pub actor: Option<i64>,
}

/// Pauses the running agents among `which` and returns them.
///
/// The owner of each is notified (NTF-001), and each change of state is
/// written to the audit trail with its time, cause and actor (AGT-004). `why`
/// tells the owner the cause: it ends the sentence "*agent* is paused: …".
///
/// An agent that does not run is left as it is: only one that runs can be
/// paused.
pub async fn pause_running(
    db: &impl ConnectionTrait,
    which: Condition,
    pause: &Pause,
    why: impl Fn(&agent::Model) -> String,
    now: DateTime<Utc>,
) -> Result<Vec<agent::Model>, DbErr> {
    let paused = agent::Entity::update_many()
        .col_expr(agent::Column::State, Expr::value(agent::State::Paused))
        .col_expr(agent::Column::UpdatedAt, Expr::value(now))
        .filter(agent::Column::State.eq(agent::State::Running))
        .filter(which)
        .exec_with_returning(db)
        .await?;

    for agent in &paused {
        let message = format!("{} is paused: {}.", agent.name, why(agent));
        let event = notification::Event::AgentPaused;
        notifications::notify(db, agent.user_id, Some(agent.id), event, message, now).await?;
        let (about, value) = &pause.about;
        let mut details = json!({
            "user": agent.user_id,
            "agent": agent.id,
            "cause": pause.cause,
        });
        details[*about] = value.clone();
        audit::record(db, pause.actor, "agent_paused", Some(details), now).await?;
        tracing::info!(
            user = agent.user_id,
            agent = agent.id,
            cause = pause.cause,
            "agent paused"
        );
    }
    Ok(paused)
}
