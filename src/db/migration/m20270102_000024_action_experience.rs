//! Provider action experience (issue #33): the action of every decision
//! cycle, whether it was carried out, and what the price did next (ACX-001
//! to ACX-005), and whether the Strategist and the Risk Reviewer of an agent
//! are told their model's own action experience (ACX-014).
//!
//! Nothing is filled in for the past: a cycle from before this has no
//! action record, and is in no figure of action experience.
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
                    // and their Risk Reviewer are told their action
                    // experience until the user switches that off. The
                    // default is then dropped: the application supplies
                    // every value.
                    .add_column(boolean("actions_in_prompts").default(true))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE agents ALTER COLUMN actions_in_prompts DROP DEFAULT")
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(RECORDS)
                    .col(big_pk_auto("id"))
                    .col(big_integer("user_id"))
                    .col(big_integer("agent_id"))
                    .col(big_integer("decision_id"))
                    .col(text("mode"))
                    .col(text("market_type"))
                    .col(text("timeframe"))
                    .col(string("pair"))
                    .col(timestamp_with_time_zone("decided_at"))
                    .col(big_integer_null("market_analyst_model_id"))
                    .col(big_integer_null("sentiment_news_analyst_model_id"))
                    .col(big_integer_null("strategist_model_id"))
                    .col(big_integer_null("risk_reviewer_model_id"))
                    .col(text_null("situation"))
                    .col(big_integer_null("trade_id"))
                    .col(decimal_null("decision_price"))
                    .col(decimal_null("volatility"))
                    .col(decimal_null("min_confidence"))
                    .col(text_null("proposed_action"))
                    .col(text_null("stance"))
                    .col(decimal_null("confidence"))
                    .col(text_null("no_proposal"))
                    .col(text_null("verdict"))
                    .col(decimal_null("risk_proposed"))
                    .col(decimal_null("risk_approved"))
                    .col(decimal_null("quantity_proposed"))
                    .col(decimal_null("quantity_approved"))
                    .col(boolean_null("risk_guard_passed"))
                    .col(text_null("carried_out"))
                    .col(text_null("cause"))
                    .col(timestamp_with_time_zone_null("settled_at"))
                    .col(text_null("first_move"))
                    .col(boolean_null("ambiguous"))
                    .col(decimal_null("furthest_up"))
                    .col(decimal_null("furthest_down"))
                    .col(text_null("outcome"))
                    .col(string_null("interval"))
                    .col(integer_null("rule_version"))
                    .col(timestamp_with_time_zone_null("measured_at"))
                    .col(timestamp_with_time_zone("created_at"))
                    .foreign_key(reference("user_id", "users").on_delete(ForeignKeyAction::Cascade))
                    .foreign_key(&mut reference("agent_id", "agents"))
                    .foreign_key(&mut reference("decision_id", "decisions"))
                    .foreign_key(&mut reference("trade_id", "trades"))
                    .foreign_key(&mut reference("market_analyst_model_id", "provider_models"))
                    .foreign_key(&mut reference(
                        "sentiment_news_analyst_model_id",
                        "provider_models",
                    ))
                    .foreign_key(&mut reference("strategist_model_id", "provider_models"))
                    .foreign_key(&mut reference("risk_reviewer_model_id", "provider_models"))
                    .take(),
            )
            .await?;

        // A cycle has one action record.
        manager
            .create_index(index("decision_id").unique().take())
            .await?;
        // Every other foreign key.
        for column in INDEXES {
            manager.create_index(index(column)).await?;
        }
        // The sweep reads the records that are not settled, and those with a
        // valid proposal that are not measured. Both are few among all that
        // are kept.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_action_records_unsettled ON action_records (id) \
                 WHERE settled_at IS NULL; \
                 CREATE INDEX idx_action_records_unmeasured ON action_records (decided_at) \
                 WHERE proposed_action IS NOT NULL AND no_proposal IS NULL AND measured_at IS NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(RECORDS).take())
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("actions_in_prompts")
                    .take(),
            )
            .await
    }
}

const RECORDS: &str = "action_records";

const INDEXES: [&str; 7] = [
    "user_id",
    "agent_id",
    "trade_id",
    "market_analyst_model_id",
    "sentiment_news_analyst_model_id",
    "strategist_model_id",
    "risk_reviewer_model_id",
];

/// A reference from an action record to a row of `to`. That row cannot be
/// deleted while it is referred to, unless the record goes in the same
/// statement.
fn reference(column: &'static str, to: &'static str) -> ForeignKeyCreateStatement {
    ForeignKey::create()
        .name(format!("fk_{RECORDS}_{column}"))
        .from(RECORDS, column)
        .to(to, "id")
        .take()
}

fn index(column: &'static str) -> IndexCreateStatement {
    Index::create()
        .name(format!("idx_{RECORDS}_{column}"))
        .table(RECORDS)
        .col(column)
        .take()
}
