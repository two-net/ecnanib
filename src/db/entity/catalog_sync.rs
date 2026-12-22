//! Catalog synchronization: one synchronization of the catalog with one
//! provider, and how it ended (CAT-006).
//!
//! Every synchronization adds a row, and none is changed or removed. The
//! last row of a provider tells the outcome of its last synchronization.

use sea_orm::entity::prelude::*;

use crate::provider::ProviderId;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "catalog_syncs")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub provider: ProviderId,
    pub outcome: Outcome,
    /// Why it failed, for an Administrator. Null unless it failed.
    #[sea_orm(column_type = "Text", nullable)]
    pub error: Option<String>,
    pub finished_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}

/// A synchronization that failed changed nothing in the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    Failed,
}
