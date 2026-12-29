//! Provider stop-loss experience (issue #30): every change of a protective
//! order of a position (SLX-001, TPX-001), what a proposal to open a
//! position holds of its stop-loss beside the prices (SLX-001, SLX-008),
//! what is measured of a position after its exit and of its first levels
//! left unchanged (SLX-004, SLX-006, SLX-007), and whether the Strategist
//! and the Risk Reviewer of an agent are told their model's own stop-loss
//! experience (SLX-010).
//!
//! Nothing is filled in for the past: a proposal from before this holds no
//! volatility measure, a move from before it is not on record, and a
//! position that was measured before it keeps what it was measured as.
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    // The agents that exist get the default: their Strategist
                    // and their Risk Reviewer are told their stop-loss
                    // experience until the user switches that off. The
                    // default is then dropped: the application supplies
                    // every value.
                    .add_column(boolean("stop_losses_in_prompts").default(true))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE agents ALTER COLUMN stop_losses_in_prompts DROP DEFAULT",
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("entry_proposals")
                    .add_column(decimal_null("volatility"))
                    .add_column(boolean_null("stop_loss_refused"))
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("trade_measurements")
                    .add_column(text_null("after_exit"))
                    .add_column(boolean_null("after_exit_ambiguous"))
                    .add_column(text_null("unmoved_first"))
                    .add_column(boolean_null("unmoved_ambiguous"))
                    .add_column(decimal_null("unmoved_result"))
                    .take(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(CHANGES)
                    .col(big_pk_auto("id"))
                    .col(big_integer("user_id"))
                    .col(big_integer("agent_id"))
                    .col(big_integer("trade_id"))
                    .col(text("level"))
                    .col(decimal_null("old_price"))
                    .col(decimal("new_price"))
                    .col(text("cause"))
                    .col(big_integer_null("decision_id"))
                    .col(big_integer_null("strategist_model_id"))
                    .col(big_integer_null("risk_reviewer_model_id"))
                    .col(timestamp_with_time_zone("changed_at"))
                    .foreign_key(reference("user_id", "users").on_delete(ForeignKeyAction::Cascade))
                    .foreign_key(&mut reference("agent_id", "agents"))
                    .foreign_key(&mut reference("trade_id", "trades"))
                    .foreign_key(&mut reference("decision_id", "decisions"))
                    .foreign_key(&mut reference("strategist_model_id", "provider_models"))
                    .foreign_key(&mut reference("risk_reviewer_model_id", "provider_models"))
                    .take(),
            )
            .await?;
        // Every foreign key.
        for column in INDEXES {
            let index = Index::create()
                .name(format!("idx_{CHANGES}_{column}"))
                .table(CHANGES)
                .col(column)
                .take();
            manager.create_index(index).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(CHANGES).take())
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("trade_measurements")
                    .drop_column("unmoved_result")
                    .drop_column("unmoved_ambiguous")
                    .drop_column("unmoved_first")
                    .drop_column("after_exit_ambiguous")
                    .drop_column("after_exit")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("entry_proposals")
                    .drop_column("stop_loss_refused")
                    .drop_column("volatility")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("stop_losses_in_prompts")
                    .take(),
            )
            .await
    }
}

const CHANGES: &str = "protective_order_changes";

const INDEXES: [&str; 6] = [
    "user_id",
    "agent_id",
    "trade_id",
    "decision_id",
    "strategist_model_id",
    "risk_reviewer_model_id",
];

/// A reference from a change to a row of `to`. That row cannot be deleted
/// while it is referred to, unless the change goes in the same statement.
fn reference(column: &'static str, to: &'static str) -> ForeignKeyCreateStatement {
    ForeignKey::create()
        .name(format!("fk_{CHANGES}_{column}"))
        .from(CHANGES, column)
        .to(to, "id")
        .take()
}
