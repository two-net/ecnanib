//! Provider entry experience (issue #29): the proposals to open a position
//! and what became of each (ENX-001), what is measured of a trade
//! (ENX-002 to ENX-005), and whether the Strategist and the Risk Reviewer
//! of an agent are told their model's own entry experience (ENX-011).
//!
//! What a rejected proposal would have come to is from now on what is
//! measured of its entry (ENX-008), so that the two agree. The judgment that
//! a scored stance carried of it (DXP-004) goes: reverting brings the column
//! back, and not what it held.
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
                    // and their Risk Reviewer are told their entry
                    // experience until the user switches that off. The
                    // default is then dropped: the application supplies
                    // every value.
                    .add_column(boolean("entries_in_prompts").default(true))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE agents ALTER COLUMN entries_in_prompts DROP DEFAULT")
            .await?;

        manager
            .create_table(
                Table::create()
                    .table("entry_proposals")
                    .col(big_pk_auto("id"))
                    .col(big_integer("user_id"))
                    .col(big_integer("agent_id"))
                    .col(big_integer("decision_id"))
                    .col(text("mode"))
                    .col(text("market_type"))
                    .col(text("timeframe"))
                    .col(string("pair"))
                    .col(text("direction"))
                    .col(text("entry_type"))
                    .col(big_integer("strategist_model_id"))
                    .col(big_integer("risk_reviewer_model_id"))
                    .col(timestamp_with_time_zone("decided_at"))
                    .col(decimal("decision_price"))
                    .col(decimal_null("proposed_entry"))
                    .col(decimal("proposed_stop_loss"))
                    .col(decimal("proposed_take_profit"))
                    .col(decimal_null("placed_entry"))
                    .col(decimal_null("placed_stop_loss"))
                    .col(decimal_null("placed_take_profit"))
                    .col(big_integer_null("trade_id"))
                    .col(decimal_null("fill_price"))
                    .col(timestamp_with_time_zone_null("filled_at"))
                    .col(text_null("cause"))
                    .col(timestamp_with_time_zone_null("settled_at"))
                    .col(text_null("first_reached"))
                    .col(boolean_null("ambiguous"))
                    .col(decimal_null("moved_in_favor"))
                    .col(decimal_null("hypothetical_result"))
                    .col(string_null("interval"))
                    .col(integer_null("rule_version"))
                    .col(timestamp_with_time_zone_null("measured_at"))
                    .col(timestamp_with_time_zone("created_at"))
                    .foreign_key(
                        reference("entry_proposals", "user_id", "users")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(&mut reference("entry_proposals", "agent_id", "agents"))
                    .foreign_key(&mut reference(
                        "entry_proposals",
                        "decision_id",
                        "decisions",
                    ))
                    .foreign_key(&mut reference("entry_proposals", "trade_id", "trades"))
                    .foreign_key(&mut reference(
                        "entry_proposals",
                        "strategist_model_id",
                        "provider_models",
                    ))
                    .foreign_key(&mut reference(
                        "entry_proposals",
                        "risk_reviewer_model_id",
                        "provider_models",
                    ))
                    .take(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table("trade_measurements")
                    .col(big_pk_auto("id"))
                    .col(big_integer("user_id"))
                    .col(big_integer("trade_id"))
                    .col(string("interval"))
                    .col(decimal_null("risk"))
                    .col(decimal("adverse_excursion"))
                    .col(decimal("favorable_excursion"))
                    .col(text_null("first_r"))
                    .col(boolean("ambiguous"))
                    .col(decimal_null("follow_up_low"))
                    .col(decimal_null("follow_up_high"))
                    .col(integer("rule_version"))
                    .col(timestamp_with_time_zone("measured_at"))
                    .foreign_key(
                        reference("trade_measurements", "user_id", "users")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(&mut reference("trade_measurements", "trade_id", "trades"))
                    .take(),
            )
            .await?;

        // A cycle has one proposal, a position one entry and a trade one
        // measurement.
        for (table, column) in UNIQUE_KEYS {
            manager
                .create_index(index(table, column).unique().take())
                .await?;
        }
        // Every other foreign key.
        for (table, column) in INDEXES {
            manager.create_index(index(table, column)).await?;
        }
        // The sweep reads the proposals that are not settled, and those that
        // opened no position and are not measured. Both are few among all
        // that are kept.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_entry_proposals_unsettled ON entry_proposals (id) \
                 WHERE settled_at IS NULL; \
                 CREATE INDEX idx_entry_proposals_unmeasured ON entry_proposals (decided_at) \
                 WHERE cause IS NOT NULL AND measured_at IS NULL",
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("experience_scores")
                    .drop_column("rejected_would_have")
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("experience_scores")
                    .add_column(text_null("rejected_would_have"))
                    .take(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table("trade_measurements").take())
            .await?;
        manager
            .drop_table(Table::drop().table("entry_proposals").take())
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("entries_in_prompts")
                    .take(),
            )
            .await
    }
}

const UNIQUE_KEYS: [(&str, &str); 3] = [
    ("entry_proposals", "decision_id"),
    ("entry_proposals", "trade_id"),
    ("trade_measurements", "trade_id"),
];

const INDEXES: [(&str, &str); 5] = [
    ("entry_proposals", "user_id"),
    ("entry_proposals", "agent_id"),
    ("entry_proposals", "strategist_model_id"),
    ("entry_proposals", "risk_reviewer_model_id"),
    ("trade_measurements", "user_id"),
];

/// A reference to a row of `to`. That row cannot be deleted while it is
/// referred to, unless the referring row goes in the same statement.
fn reference(
    table: &'static str,
    column: &'static str,
    to: &'static str,
) -> ForeignKeyCreateStatement {
    ForeignKey::create()
        .name(format!("fk_{table}_{column}"))
        .from(table, column)
        .to(to, "id")
        .take()
}

fn index(table: &'static str, column: &'static str) -> IndexCreateStatement {
    Index::create()
        .name(format!("idx_{table}_{column}"))
        .table(table)
        .col(column)
        .take()
}
