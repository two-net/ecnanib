//! Service run: one start of the service, up to its stop (REL-004).
//!
//! A start adds a row. While the service runs it writes `seen_at` every
//! half minute, and a stop that it makes itself writes `stopped_at`. A run
//! without one broke off: the service was killed, or its host went down. The
//! time between two runs is the time the service was down.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "service_runs")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// When the service began to serve.
    pub started_at: DateTimeUtc,
    /// When the run last wrote that it runs.
    pub seen_at: DateTimeUtc,
    /// When the service stopped by itself. Null while it runs, and for a
    /// run that broke off.
    pub stopped_at: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
