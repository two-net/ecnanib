//! Performance (issue #24): the indexes that a page and the work of a
//! candle close read by, as the records of many agents grow (PRF-001,
//! PRF-004). No table and no column changes.
//!
//! - The timeline of an agent reads its decisions, the newest first, a page
//!   at a time. The key of a decision led to those of an agent, and not in
//!   that order.
//! - A cycle that starts looks for one of its agent that still runs. There
//!   is one at most, among all the decisions that the agent has made.
//! - The follow loop asks every few seconds which agents hold a position
//!   and which have an order with the exchange. They are few among all the
//!   trades and orders that are kept.
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// The indexes on one or more whole columns: their name, their table and
/// their columns.
const INDEXES: [(&str, &str, &[&str]); 3] = [
    (
        "idx_decisions_agent_id_id",
        "decisions",
        &["agent_id", "id"],
    ),
    (
        "idx_decisions_agent_id_status",
        "decisions",
        &["agent_id", "status"],
    ),
    ("idx_orders_state", "orders", &["state"]),
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (name, table, columns) in INDEXES {
            let mut index = Index::create().name(name).table(table).take();
            for column in columns {
                index.col(*column);
            }
            manager.create_index(index).await?;
        }
        // The open positions: of an agent, or of them all.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_trades_open ON trades (agent_id) \
                 WHERE closed_at IS NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX idx_trades_open")
            .await?;
        for (name, _, _) in INDEXES.iter().rev() {
            manager
                .drop_index(Index::drop().name(*name).to_owned())
                .await?;
        }
        Ok(())
    }
}
