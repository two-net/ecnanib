//! The tables of the data model (SRS section 7), as `db::entity` describes
//! them.
//!
//! This file is a record of what was applied: it names tables and columns
//! itself and never changes. A later change to the schema is a new migration.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in tables() {
            manager.create_table(table).await?;
        }
        for (table, columns) in UNIQUE_KEYS {
            manager
                .create_index(index(table, columns).unique().take())
                .await?;
        }
        for (table, column) in INDEXES {
            manager.create_index(index(table, &[column])).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in tables().iter().rev() {
            let name = table
                .get_table_name()
                .expect("every table has a name")
                .clone();
            manager.drop_table(Table::drop().table(name).take()).await?;
        }
        Ok(())
    }
}

/// Every table, each after the tables it refers to.
fn tables() -> Vec<TableCreateStatement> {
    vec![
        Table::create()
            .table("users")
            .col(id())
            .col(string_uniq("email"))
            .col(string("password_hash"))
            .col(text("role"))
            .col(text("theme"))
            .col(text("motion"))
            .col(instant_null("terms_accepted_at"))
            .col(instant_null("risk_acknowledged_at"))
            .col(instant("created_at"))
            .col(instant("updated_at"))
            .take(),
        Table::create()
            .table("credentials")
            .col(id())
            .col(big_integer("user_id"))
            .col(text("service"))
            .col(blob("ciphertext"))
            .col(blob("nonce"))
            .col(string("masked"))
            .col(text("validation_state"))
            .col(instant_null("validated_at"))
            .col(instant("created_at"))
            .col(instant("updated_at"))
            .foreign_key(&mut owner("credentials"))
            .take(),
        Table::create()
            .table("provider_models")
            .col(id())
            .col(text("provider"))
            .col(string("model_id"))
            .col(string("display_name"))
            .col(text("status"))
            .col(boolean("structured_output"))
            .col(boolean("live_search"))
            .col(big_integer_null("context_tokens"))
            .col(instant("first_seen_at"))
            .col(instant("last_seen_at"))
            .take(),
        Table::create()
            .table("model_prices")
            .col(id())
            .col(big_integer("provider_model_id"))
            .col(string("token_type"))
            .col(decimal("usd_per_million"))
            .col(text("source"))
            .col(instant("effective_from"))
            .col(instant("created_at"))
            .foreign_key(&mut reference(
                "model_prices",
                "provider_model_id",
                "provider_models",
            ))
            .take(),
        Table::create()
            .table("prompt_versions")
            .col(id())
            .col(text("market_type"))
            .col(text("timeframe"))
            .col(text("role"))
            .col(integer("version"))
            .col(text("text"))
            .col(big_integer_null("created_by"))
            .col(instant("created_at"))
            .foreign_key(
                reference("prompt_versions", "created_by", "users")
                    .on_delete(ForeignKeyAction::SetNull),
            )
            .take(),
        Table::create()
            .table("agents")
            .col(id())
            .col(big_integer("user_id"))
            .col(string("name"))
            .col(text("market_type"))
            .col(string("pair"))
            .col(text("timeframe"))
            .col(text("mode"))
            .col(decimal("allocated_capital"))
            .col(decimal("risk_per_trade_percent"))
            .col(integer("leverage"))
            .col(decimal("daily_loss_percent"))
            .col(decimal("max_drawdown_percent"))
            .col(decimal("min_reward_to_risk"))
            .col(decimal("min_confidence"))
            .col(decimal_null("daily_ai_budget"))
            .col(decimal_null("monthly_ai_budget"))
            .col(text("state"))
            .col(instant("created_at"))
            .col(instant("updated_at"))
            .foreign_key(&mut owner("agents"))
            .take(),
        Table::create()
            .table("role_assignments")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("agent_id"))
            .col(text("role"))
            .col(big_integer("provider_model_id"))
            .foreign_key(&mut owner("role_assignments"))
            .foreign_key(&mut part("role_assignments", "agent_id", "agents"))
            .foreign_key(&mut reference(
                "role_assignments",
                "provider_model_id",
                "provider_models",
            ))
            .take(),
        Table::create()
            .table("decisions")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("agent_id"))
            .col(text("mode"))
            .col(instant("candle_close_at"))
            .col(text("status"))
            .col(text_null("action"))
            .col(json_binary_null("final_decision"))
            .col(json_binary_null("risk_guard"))
            .col(decimal_null("ai_cost"))
            .col(instant("started_at"))
            .col(instant_null("finished_at"))
            .foreign_key(&mut owner("decisions"))
            .foreign_key(&mut reference("decisions", "agent_id", "agents"))
            .take(),
        Table::create()
            .table("snapshots")
            .col(big_integer("decision_id").primary_key().take())
            .col(big_integer("user_id"))
            .col(json_binary("content"))
            .col(instant("created_at"))
            .foreign_key(&mut part("snapshots", "decision_id", "decisions"))
            .foreign_key(&mut owner("snapshots"))
            .take(),
        Table::create()
            .table("provider_outputs")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("decision_id"))
            .col(text("role"))
            .col(text("prompt"))
            .col(json_binary_null("output"))
            .col(instant("created_at"))
            .foreign_key(&mut owner("provider_outputs"))
            .foreign_key(&mut part("provider_outputs", "decision_id", "decisions"))
            .take(),
        Table::create()
            .table("ai_calls")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer_null("agent_id"))
            .col(big_integer_null("decision_id"))
            .col(text("purpose"))
            .col(text_null("role"))
            .col(text("provider"))
            .col(big_integer_null("provider_model_id"))
            .col(decimal_null("cost"))
            .col(text("outcome"))
            .col(instant("called_at"))
            .col(integer("response_ms"))
            .foreign_key(&mut owner("ai_calls"))
            .foreign_key(&mut reference("ai_calls", "agent_id", "agents"))
            .foreign_key(&mut reference("ai_calls", "decision_id", "decisions"))
            .foreign_key(&mut reference(
                "ai_calls",
                "provider_model_id",
                "provider_models",
            ))
            .take(),
        Table::create()
            .table("ai_call_tokens")
            .col(big_integer("ai_call_id"))
            .col(string("token_type"))
            .col(big_integer("user_id"))
            .col(big_integer("tokens"))
            .col(decimal_null("unit_price"))
            .primary_key(Index::create().col("ai_call_id").col("token_type"))
            .foreign_key(&mut part("ai_call_tokens", "ai_call_id", "ai_calls"))
            .foreign_key(&mut owner("ai_call_tokens"))
            .take(),
        Table::create()
            .table("ai_call_summaries")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer_null("agent_id"))
            .col(date("day"))
            .col(text("purpose"))
            .col(text_null("role"))
            .col(text("provider"))
            .col(big_integer_null("provider_model_id"))
            .col(big_integer("calls"))
            .col(big_integer("unpriced_calls"))
            .col(big_integer("tokens"))
            .col(decimal_null("cost"))
            .foreign_key(&mut owner("ai_call_summaries"))
            .foreign_key(&mut reference("ai_call_summaries", "agent_id", "agents"))
            .foreign_key(&mut reference(
                "ai_call_summaries",
                "provider_model_id",
                "provider_models",
            ))
            .take(),
        Table::create()
            .table("trades")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("agent_id"))
            .col(text("mode"))
            .col(text("market_type"))
            .col(string("pair"))
            .col(text("direction"))
            .col(big_integer_null("entry_decision_id"))
            .col(big_integer_null("strategist_model_id"))
            .col(big_integer_null("risk_reviewer_model_id"))
            .col(decimal("quantity"))
            .col(decimal("entry_price"))
            .col(decimal_null("exit_price"))
            .col(decimal_null("result"))
            .col(decimal("fees"))
            .col(decimal("funding"))
            .col(instant("opened_at"))
            .col(instant_null("closed_at"))
            .foreign_key(&mut owner("trades"))
            .foreign_key(&mut reference("trades", "agent_id", "agents"))
            .foreign_key(&mut reference("trades", "entry_decision_id", "decisions"))
            .foreign_key(&mut reference(
                "trades",
                "strategist_model_id",
                "provider_models",
            ))
            .foreign_key(&mut reference(
                "trades",
                "risk_reviewer_model_id",
                "provider_models",
            ))
            .take(),
        Table::create()
            .table("orders")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("agent_id"))
            .col(big_integer_null("decision_id"))
            .col(big_integer_null("trade_id"))
            .col(text("mode"))
            .col(text("market_type"))
            .col(string("pair"))
            .col(string_uniq("client_order_id"))
            .col(string_null("exchange_order_id"))
            .col(text("side"))
            .col(text("kind"))
            .col(boolean("reduce_only"))
            .col(decimal("quantity"))
            .col(decimal_null("price"))
            .col(decimal_null("stop_price"))
            .col(text("state"))
            .col(decimal("filled_quantity"))
            .col(decimal_null("average_price"))
            .col(instant("created_at"))
            .col(instant("updated_at"))
            .foreign_key(&mut owner("orders"))
            .foreign_key(&mut reference("orders", "agent_id", "agents"))
            .foreign_key(&mut reference("orders", "decision_id", "decisions"))
            .foreign_key(&mut reference("orders", "trade_id", "trades"))
            .take(),
        Table::create()
            .table("order_fills")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("order_id"))
            .col(string_null("exchange_trade_id"))
            .col(decimal("price"))
            .col(decimal("quantity"))
            .col(decimal("fee"))
            .col(string("fee_asset"))
            .col(instant("filled_at"))
            .foreign_key(&mut owner("order_fills"))
            .foreign_key(&mut part("order_fills", "order_id", "orders"))
            .take(),
        Table::create()
            .table("experience_scores")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("agent_id"))
            .col(big_integer("decision_id"))
            .col(text("role"))
            .col(text("provider"))
            .col(big_integer("provider_model_id"))
            .col(big_integer("prompt_version_id"))
            .col(text("mode"))
            .col(text("market_type"))
            .col(text("timeframe"))
            .col(string("pair"))
            .col(text_null("stance"))
            .col(decimal_null("confidence"))
            .col(text_null("outcome"))
            .col(integer_null("rule_version"))
            .col(instant_null("scored_at"))
            .foreign_key(&mut owner("experience_scores"))
            .foreign_key(&mut reference("experience_scores", "agent_id", "agents"))
            .foreign_key(&mut reference(
                "experience_scores",
                "decision_id",
                "decisions",
            ))
            .foreign_key(&mut reference(
                "experience_scores",
                "provider_model_id",
                "provider_models",
            ))
            .foreign_key(&mut reference(
                "experience_scores",
                "prompt_version_id",
                "prompt_versions",
            ))
            .take(),
        Table::create()
            .table("lessons")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer("agent_id"))
            .col(big_integer("trade_id"))
            .col(big_integer("provider_model_id"))
            .col(text("text"))
            .col(instant("created_at"))
            .foreign_key(&mut owner("lessons"))
            .foreign_key(&mut reference("lessons", "agent_id", "agents"))
            .foreign_key(&mut reference("lessons", "trade_id", "trades"))
            .foreign_key(&mut reference(
                "lessons",
                "provider_model_id",
                "provider_models",
            ))
            .take(),
        Table::create()
            .table("notifications")
            .col(id())
            .col(big_integer("user_id"))
            .col(big_integer_null("agent_id"))
            .col(text("event"))
            .col(text("message"))
            .col(instant_null("read_at"))
            .col(instant("created_at"))
            .foreign_key(&mut owner("notifications"))
            .foreign_key(&mut reference("notifications", "agent_id", "agents"))
            .take(),
        Table::create()
            .table("audit_events")
            .col(id())
            .col(big_integer_null("actor_user_id"))
            .col(string("action"))
            .col(json_binary_null("details"))
            .col(instant("occurred_at"))
            .foreign_key(
                reference("audit_events", "actor_user_id", "users")
                    .on_delete(ForeignKeyAction::SetNull),
            )
            .take(),
    ]
}

/// What identifies a row besides its key. A unique key on one column is
/// declared with the column.
const UNIQUE_KEYS: [(&str, &[&str]); 6] = [
    ("provider_models", &["provider", "model_id"]),
    (
        "model_prices",
        &["provider_model_id", "token_type", "effective_from"],
    ),
    (
        "prompt_versions",
        &["market_type", "timeframe", "role", "version"],
    ),
    ("role_assignments", &["agent_id", "role"]),
    ("decisions", &["agent_id", "candle_close_at"]),
    ("experience_scores", &["decision_id", "role"]),
];

/// Every foreign key that no primary or unique key starts with, and the time
/// that each retention step filters by.
const INDEXES: [(&str, &str); 42] = [
    ("credentials", "user_id"),
    ("prompt_versions", "created_by"),
    ("agents", "user_id"),
    ("role_assignments", "user_id"),
    ("role_assignments", "provider_model_id"),
    ("decisions", "user_id"),
    ("snapshots", "user_id"),
    ("snapshots", "created_at"),
    ("provider_outputs", "user_id"),
    ("provider_outputs", "decision_id"),
    ("provider_outputs", "created_at"),
    ("ai_calls", "user_id"),
    ("ai_calls", "agent_id"),
    ("ai_calls", "decision_id"),
    ("ai_calls", "provider_model_id"),
    ("ai_calls", "called_at"),
    ("ai_call_tokens", "user_id"),
    ("ai_call_summaries", "user_id"),
    ("ai_call_summaries", "agent_id"),
    ("ai_call_summaries", "provider_model_id"),
    ("trades", "user_id"),
    ("trades", "agent_id"),
    ("trades", "entry_decision_id"),
    ("trades", "strategist_model_id"),
    ("trades", "risk_reviewer_model_id"),
    ("orders", "user_id"),
    ("orders", "agent_id"),
    ("orders", "decision_id"),
    ("orders", "trade_id"),
    ("order_fills", "user_id"),
    ("order_fills", "order_id"),
    ("experience_scores", "user_id"),
    ("experience_scores", "agent_id"),
    ("experience_scores", "provider_model_id"),
    ("experience_scores", "prompt_version_id"),
    ("lessons", "user_id"),
    ("lessons", "agent_id"),
    ("lessons", "trade_id"),
    ("lessons", "provider_model_id"),
    ("notifications", "user_id"),
    ("notifications", "agent_id"),
    ("audit_events", "actor_user_id"),
];

/// A key that the database generates.
fn id() -> ColumnDef {
    big_pk_auto("id")
}

/// A time, in UTC (DB-006).
fn instant(column: &'static str) -> ColumnDef {
    timestamp_with_time_zone(column)
}

fn instant_null(column: &'static str) -> ColumnDef {
    timestamp_with_time_zone_null(column)
}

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

/// A reference from a row that is a part of the row it refers to, and goes
/// when that row goes.
fn part(table: &'static str, column: &'static str, of: &'static str) -> ForeignKeyCreateStatement {
    reference(table, column, of)
        .on_delete(ForeignKeyAction::Cascade)
        .take()
}

/// The owner of a user-owned row (DB-007). Deleting a user deletes what they
/// own (ACC-007).
fn owner(table: &'static str) -> ForeignKeyCreateStatement {
    part(table, "user_id", "users")
}

fn index(table: &'static str, columns: &[&'static str]) -> IndexCreateStatement {
    let mut index = Index::create();
    index
        .name(format!("idx_{table}_{}", columns.join("_")))
        .table(table);
    for column in columns {
        index.col(*column);
    }
    index
}
