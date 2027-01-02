//! Support for the tests that need a database.
//!
//! They use the database of `config.toml` and run with
//! `cargo test -- --ignored`. Each works in a scratch schema that it drops
//! and creates again, so none touches the schema that a service uses.

use chrono::{DateTime, Utc};
use sea_orm::{ActiveModelTrait, ConnectionTrait, DatabaseConnection, Set, prelude::Decimal, sqlx};
use serde_json::json;

use super::entity::{
    action_record, agent, ai_call, ai_call_summary, ai_call_token, audit_event, catalog_sync,
    credential, decision, entry_proposal, experience_score, halt, lesson, model_price,
    notification, order, order_fill, prompt_version, protective_order_change, provider_model,
    provider_output, role_assignment, service_run, session, snapshot, trade, trade_measurement,
    user,
};
use crate::{
    config::Settings,
    exchange::MarketType,
    provider::{ProviderId, Role},
    scheduler::Timeframe,
};

/// The tests share one database and one instance lock, so they take turns.
pub static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub const SCHEMA: &str = "ecnanib_test";

/// A second scratch schema, for a test that compares two.
pub const OTHER_SCHEMA: &str = "ecnanib_test_entities";

/// A scratch database, for the test that has the service create one. The
/// user of `config.toml` needs the `CREATEDB` attribute for it.
pub const DATABASE: &str = "ecnanib_test_created";

/// A connection that works in the schema `name`, which is new and empty.
pub async fn empty_schema(name: &str) -> DatabaseConnection {
    let settings = Settings::load("config.toml".as_ref()).unwrap();
    let setup = super::connect(&settings.database).await.unwrap();
    setup
        .execute_unprepared(&format!(
            "DROP SCHEMA IF EXISTS {name} CASCADE; CREATE SCHEMA {name}"
        ))
        .await
        .unwrap();
    setup.close().await.unwrap();

    let options = super::connect_options(&settings.database).options([("search_path", name)]);
    super::connect_with(options, &settings.database)
        .await
        .unwrap()
}

/// A connection that works in the schema `name`, which is new and holds what
/// the migrations create.
pub async fn migrated_schema(name: &str) -> DatabaseConnection {
    let db = empty_schema(name).await;
    super::migrate(&db).await.unwrap();
    db
}

/// The rows that `sql` selects. It selects one text column.
pub async fn lines(db: &DatabaseConnection, sql: &str) -> Vec<String> {
    // The tests write these statements themselves.
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(db.get_postgres_connection_pool())
        .await
        .unwrap()
}

/// The tables of the connection's schema that hold the data model.
pub async fn tables(db: &DatabaseConnection) -> Vec<String> {
    lines(
        db,
        "SELECT table_name::text FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_name <> 'seaql_migrations' \
         ORDER BY 1",
    )
    .await
}

pub fn decimal(text: &str) -> Decimal {
    text.parse().unwrap()
}

/// One row of every table.
pub struct Seed {
    pub user: user::Model,
    pub session: session::Model,
    pub credential: credential::Model,
    pub provider_model: provider_model::Model,
    pub model_price: model_price::Model,
    pub prompt_version: prompt_version::Model,
    pub agent: agent::Model,
    pub role_assignment: role_assignment::Model,
    pub decision: decision::Model,
    pub snapshot: snapshot::Model,
    pub provider_output: provider_output::Model,
    pub ai_call: ai_call::Model,
    pub ai_call_token: ai_call_token::Model,
    pub ai_call_summary: ai_call_summary::Model,
    pub trade: trade::Model,
    pub order: order::Model,
    pub order_fill: order_fill::Model,
    pub experience_score: experience_score::Model,
    pub entry_proposal: entry_proposal::Model,
    pub trade_measurement: trade_measurement::Model,
    pub protective_order_change: protective_order_change::Model,
    pub action_record: action_record::Model,
    pub lesson: lesson::Model,
    pub notification: notification::Model,
    pub audit_event: audit_event::Model,
    pub catalog_sync: catalog_sync::Model,
    pub halt: halt::Model,
    pub service_run: service_run::Model,
}

/// Stores a user named `name` who owns nothing yet. Every time in it is `at`.
pub async fn account(db: &DatabaseConnection, name: &str, at: DateTime<Utc>) -> user::Model {
    user::ActiveModel {
        email: Set(format!("{name}@example.com")),
        password_hash: Set("$argon2id$not-a-real-hash".to_owned()),
        role: Set(user::Role::User),
        theme: Set(user::Theme::System),
        motion: Set(user::Motion::System),
        times: Set(user::Times::Local),
        terms_accepted_at: Set(Some(at)),
        risk_acknowledged_at: Set(None),
        recovery_code_hash: Set(Some(vec![0, 159, 146, 150, 255])),
        failed_attempts: Set(0),
        locked_until: Set(None),
        suspended_at: Set(None),
        suspension_reason: Set(None),
        deleted_at: Set(None),
        created_at: Set(at),
        updated_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap()
}

/// Stores one row of every table: a user named `name`, everything a user can
/// own, and the catalog rows those refer to. Every time in them is `at`.
pub async fn seed(db: &DatabaseConnection, name: &str, at: DateTime<Utc>) -> Seed {
    let user = account(db, name, at).await;

    let session = session::ActiveModel {
        user_id: Set(user.id),
        token_hash: Set(format!("not a real hash, {name}").into_bytes()),
        created_at: Set(at),
        expires_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let credential = credential::ActiveModel {
        user_id: Set(user.id),
        service: Set(credential::Service::Binance),
        ciphertext: Set(vec![0, 159, 146, 150, 255]),
        nonce: Set(vec![7; 12]),
        masked: Set("abcd…wxyz".to_owned()),
        validation_state: Set(credential::ValidationState::Valid),
        validated_at: Set(Some(at)),
        spot_trading: Set(Some(true)),
        futures_trading: Set(Some(true)),
        ip_restricted: Set(Some(false)),
        one_way: Set(Some(true)),
        created_at: Set(at),
        updated_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let provider_model = provider_model::ActiveModel {
        provider: Set(ProviderId::Gpt),
        model_id: Set(format!("gpt-fake-{name}")),
        display_name: Set("GPT fake".to_owned()),
        status: Set(provider_model::Status::Active),
        structured_output: Set(Some(true)),
        live_search: Set(None),
        context_tokens: Set(Some(400_000)),
        first_seen_at: Set(at),
        last_seen_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let model_price = model_price::ActiveModel {
        provider_model_id: Set(provider_model.id),
        token_type: Set("input".to_owned()),
        usd_per_million: Set(decimal("1.25")),
        source: Set(model_price::Source::Administrator),
        effective_from: Set(at),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    // One user's prompt versions must not collide with another's.
    let version = i32::try_from(user.id).unwrap();
    let prompt_version = prompt_version::ActiveModel {
        market_type: Set(MarketType::Futures),
        timeframe: Set(Timeframe::M15),
        role: Set(Role::Strategist),
        version: Set(version),
        text: Set("Propose one action.".to_owned()),
        created_by: Set(Some(user.id)),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let agent = agent::ActiveModel {
        user_id: Set(user.id),
        name: Set("Scalper".to_owned()),
        market_type: Set(MarketType::Futures),
        pair: Set("BTCUSDT".to_owned()),
        timeframe: Set(Timeframe::M15),
        mode: Set(agent::Mode::Paper),
        allocated_capital: Set(decimal("1000")),
        risk_per_trade_percent: Set(decimal("2")),
        leverage: Set(5),
        daily_loss_percent: Set(decimal("6")),
        max_drawdown_percent: Set(decimal("25")),
        min_reward_to_risk: Set(decimal("1.2")),
        min_confidence: Set(decimal("0.55")),
        daily_ai_budget: Set(Some(decimal("3.50"))),
        monthly_ai_budget: Set(None),
        daily_budget_warned_at: Set(Some(at)),
        monthly_budget_warned_at: Set(None),
        automatic_roles: Set(false),
        experience_in_prompts: Set(true),
        lessons_in_prompts: Set(true),
        entries_in_prompts: Set(true),
        stop_losses_in_prompts: Set(true),
        take_profits_in_prompts: Set(true),
        actions_in_prompts: Set(true),
        state: Set(agent::State::Draft),
        archived_at: Set(None),
        paused_until: Set(Some(at)),
        drawdown_from: Set(None),
        created_at: Set(at),
        updated_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let role_assignment = role_assignment::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        role: Set(Role::Strategist),
        provider_model_id: Set(provider_model.id),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let decision = decision::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        mode: Set(agent::Mode::Paper),
        candle_close_at: Set(at),
        status: Set(decision::Status::Completed),
        action: Set(Some(decision::Action::OpenLong)),
        final_decision: Set(Some(json!({ "entry": "market", "stop_loss": "66000.5" }))),
        computed: Set(None),
        made: Set(None),
        risk_guard: Set(Some(json!({ "passed": true }))),
        ai_cost: Set(Some(decimal("0.0123"))),
        started_at: Set(at),
        finished_at: Set(Some(at)),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let snapshot = snapshot::ActiveModel {
        decision_id: Set(decision.id),
        user_id: Set(user.id),
        content: Set(json!({ "price": "67123.4", "candles": [] })),
        created_at: Set(at),
    }
    .insert(db)
    .await
    .unwrap();

    let provider_output = provider_output::ActiveModel {
        user_id: Set(user.id),
        decision_id: Set(decision.id),
        role: Set(Role::Strategist),
        prompt: Set("Propose one action.".to_owned()),
        output: Set(Some(json!({ "stance": "bullish", "confidence": 0.7 }))),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let ai_call = ai_call::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(Some(agent.id)),
        decision_id: Set(Some(decision.id)),
        purpose: Set(ai_call::Purpose::Decision),
        role: Set(Some(Role::Strategist)),
        provider: Set(ProviderId::Gpt),
        provider_model_id: Set(Some(provider_model.id)),
        cost: Set(Some(decimal("0.0123"))),
        outcome: Set(ai_call::Outcome::Succeeded),
        called_at: Set(at),
        response_ms: Set(2_150),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let ai_call_token = ai_call_token::ActiveModel {
        ai_call_id: Set(ai_call.id),
        token_type: Set("input".to_owned()),
        user_id: Set(user.id),
        tokens: Set(9_840),
        unit_price: Set(Some(decimal("1.25"))),
    }
    .insert(db)
    .await
    .unwrap();

    let ai_call_summary = ai_call_summary::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(Some(agent.id)),
        day: Set(at.date_naive()),
        purpose: Set(ai_call::Purpose::Decision),
        role: Set(Some(Role::Strategist)),
        provider: Set(ProviderId::Gpt),
        provider_model_id: Set(Some(provider_model.id)),
        mode: Set(Some(agent::Mode::Paper)),
        calls: Set(96),
        unpriced_calls: Set(0),
        tokens: Set(1_000_000),
        cost: Set(Some(decimal("1.1808"))),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let trade = trade::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        mode: Set(agent::Mode::Paper),
        market_type: Set(MarketType::Futures),
        pair: Set("BTCUSDT".to_owned()),
        quote_asset: Set(Some("USDT".to_owned())),
        direction: Set(trade::Direction::Long),
        entry_decision_id: Set(Some(decision.id)),
        strategist_model_id: Set(Some(provider_model.id)),
        risk_reviewer_model_id: Set(Some(provider_model.id)),
        quantity: Set(decimal("0.015")),
        entry_price: Set(decimal("67123.123456789012345")),
        exit_price: Set(None),
        result: Set(None),
        fees: Set(decimal("0.40273874")),
        funding: Set(decimal("-0.0001")),
        stop_loss: Set(Some(decimal("66000.5"))),
        take_profit: Set(Some(decimal("69000"))),
        margin: Set(None),
        liquidation_price: Set(None),
        exit_reason: Set(None),
        opened_at: Set(at),
        closed_at: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let order = order::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        decision_id: Set(Some(decision.id)),
        trade_id: Set(Some(trade.id)),
        mode: Set(agent::Mode::Paper),
        market_type: Set(MarketType::Futures),
        pair: Set("BTCUSDT".to_owned()),
        client_order_id: Set(format!("ecn-{name}-1")),
        exchange_order_id: Set(None),
        side: Set(order::Side::Buy),
        kind: Set(order::Kind::Market),
        reduce_only: Set(false),
        quantity: Set(decimal("0.015")),
        price: Set(None),
        stop_price: Set(None),
        state: Set(order::State::Filled),
        filled_quantity: Set(decimal("0.015")),
        average_price: Set(Some(decimal("67123.123456789012345"))),
        external: Set(false),
        cancel_requested_at: Set(None),
        followed_until: Set(Some(at)),
        stop_loss: Set(Some(decimal("66000.5"))),
        take_profit: Set(Some(decimal("69000"))),
        created_at: Set(at),
        updated_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let order_fill = order_fill::ActiveModel {
        user_id: Set(user.id),
        order_id: Set(order.id),
        exchange_trade_id: Set(None),
        price: Set(decimal("67123.123456789012345")),
        quantity: Set(decimal("0.015")),
        fee: Set(decimal("0.40273874")),
        fee_asset: Set("USDT".to_owned()),
        fee_in_quote: Set(Some(decimal("0.40273874"))),
        filled_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let experience_score = experience_score::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        decision_id: Set(decision.id),
        role: Set(Role::Strategist),
        provider: Set(ProviderId::Gpt),
        provider_model_id: Set(provider_model.id),
        prompt_version_id: Set(prompt_version.id),
        mode: Set(agent::Mode::Paper),
        market_type: Set(MarketType::Futures),
        timeframe: Set(Timeframe::M15),
        pair: Set("BTCUSDT".to_owned()),
        stance: Set(Some(experience_score::Stance::Bullish)),
        confidence: Set(Some(decimal("0.7"))),
        outcome: Set(None),
        rule_version: Set(None),
        scored_at: Set(None),
        reference_price: Set(None),
        horizon_price: Set(None),
        min_move: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let entry_proposal = entry_proposal::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        decision_id: Set(decision.id),
        mode: Set(agent::Mode::Paper),
        market_type: Set(MarketType::Futures),
        timeframe: Set(Timeframe::M15),
        pair: Set("BTCUSDT".to_owned()),
        direction: Set(trade::Direction::Long),
        entry_type: Set(entry_proposal::EntryType::Market),
        strategist_model_id: Set(provider_model.id),
        risk_reviewer_model_id: Set(provider_model.id),
        decided_at: Set(at),
        decision_price: Set(decimal("67123.4")),
        volatility: Set(Some(decimal("412.75"))),
        proposed_entry: Set(None),
        proposed_stop_loss: Set(decimal("66000.5")),
        proposed_take_profit: Set(decimal("69000")),
        placed_entry: Set(None),
        placed_stop_loss: Set(Some(decimal("66000.5"))),
        placed_take_profit: Set(Some(decimal("69000"))),
        trade_id: Set(Some(trade.id)),
        fill_price: Set(Some(decimal("67123.123456789012345"))),
        filled_at: Set(Some(at)),
        cause: Set(None),
        stop_loss_refused: Set(None),
        settled_at: Set(Some(at)),
        first_reached: Set(None),
        ambiguous: Set(None),
        moved_in_favor: Set(None),
        hypothetical_result: Set(None),
        interval: Set(None),
        rule_version: Set(None),
        measured_at: Set(None),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let trade_measurement = trade_measurement::ActiveModel {
        user_id: Set(user.id),
        trade_id: Set(trade.id),
        interval: Set("1m".to_owned()),
        risk: Set(Some(decimal("1122.623456789012345"))),
        adverse_excursion: Set(decimal("310.5")),
        favorable_excursion: Set(decimal("1420")),
        first_r: Set(Some(trade_measurement::FirstR::Favor)),
        ambiguous: Set(false),
        follow_up_low: Set(Some(decimal("66890.1"))),
        follow_up_high: Set(Some(decimal("68810"))),
        after_exit: Set(Some(trade_measurement::AfterExit::FurtherRisk)),
        after_exit_ambiguous: Set(Some(false)),
        unmoved_first: Set(Some(entry_proposal::Reached::StopLoss)),
        unmoved_ambiguous: Set(Some(false)),
        unmoved_result: Set(Some(decimal("-1190.2468"))),
        favorable_since_move: Set(Some(decimal("812.3456"))),
        rule_version: Set(3),
        measured_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let protective_order_change = protective_order_change::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        trade_id: Set(trade.id),
        level: Set(protective_order_change::Level::StopLoss),
        old_price: Set(Some(decimal("66000.5"))),
        new_price: Set(decimal("66500")),
        cause: Set(protective_order_change::Cause::Decision),
        decision_id: Set(Some(decision.id)),
        strategist_model_id: Set(Some(provider_model.id)),
        risk_reviewer_model_id: Set(Some(provider_model.id)),
        changed_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let action_record = action_record::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        decision_id: Set(decision.id),
        mode: Set(agent::Mode::Paper),
        market_type: Set(MarketType::Futures),
        timeframe: Set(Timeframe::M15),
        pair: Set("BTCUSDT".to_owned()),
        decided_at: Set(at),
        market_analyst_model_id: Set(Some(provider_model.id)),
        sentiment_news_analyst_model_id: Set(Some(provider_model.id)),
        strategist_model_id: Set(Some(provider_model.id)),
        risk_reviewer_model_id: Set(Some(provider_model.id)),
        situation: Set(Some(action_record::Situation::NoPosition)),
        trade_id: Set(None),
        decision_price: Set(Some(decimal("67123.4"))),
        volatility: Set(Some(decimal("412.75"))),
        min_confidence: Set(Some(decimal("0.55"))),
        proposed_action: Set(Some(decision::Action::OpenLong)),
        stance: Set(Some(experience_score::Stance::Bullish)),
        confidence: Set(Some(decimal("0.72"))),
        no_proposal: Set(None),
        verdict: Set(Some(action_record::Verdict::ApproveReduced)),
        risk_proposed: Set(Some(decimal("2"))),
        risk_approved: Set(Some(decimal("1.5"))),
        quantity_proposed: Set(Some(decimal("0.0178"))),
        quantity_approved: Set(Some(decimal("0.0133"))),
        risk_guard_passed: Set(Some(true)),
        carried_out: Set(Some(decision::Action::OpenLong)),
        cause: Set(None),
        settled_at: Set(Some(at)),
        first_move: Set(Some(action_record::FirstMove::Up)),
        ambiguous: Set(Some(false)),
        furthest_up: Set(Some(decimal("1420.123456789012345"))),
        furthest_down: Set(Some(decimal("310.5"))),
        outcome: Set(Some(experience_score::Outcome::Correct)),
        interval: Set(Some("1m".to_owned())),
        rule_version: Set(Some(1)),
        measured_at: Set(Some(at)),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let lesson = lesson::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(agent.id),
        trade_id: Set(trade.id),
        provider_model_id: Set(provider_model.id),
        text: Set("The stop was too tight for this volatility.".to_owned()),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let notification = notification::ActiveModel {
        user_id: Set(user.id),
        agent_id: Set(Some(agent.id)),
        mode: Set(Some(agent.mode)),
        event: Set(notification::Event::PositionOpened),
        message: Set("Scalper opened a long position on BTCUSDT.".to_owned()),
        read_at: Set(None),
        created_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let audit_event = audit_event::ActiveModel {
        actor_user_id: Set(Some(user.id)),
        action: Set("sign_in".to_owned()),
        details: Set(None),
        occurred_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let catalog_sync = catalog_sync::ActiveModel {
        provider: Set(ProviderId::Gpt),
        outcome: Set(catalog_sync::Outcome::Failed),
        error: Set(Some("The provider did not answer in time.".to_owned())),
        finished_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let halt = halt::ActiveModel {
        halted: Set(true),
        actor_user_id: Set(Some(user.id)),
        reason: Set(Some("Binance is under maintenance.".to_owned())),
        changed_at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    let service_run = service_run::ActiveModel {
        started_at: Set(at),
        seen_at: Set(at),
        stopped_at: Set(Some(at)),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();

    Seed {
        user,
        session,
        credential,
        provider_model,
        model_price,
        prompt_version,
        agent,
        role_assignment,
        decision,
        snapshot,
        provider_output,
        ai_call,
        ai_call_token,
        ai_call_summary,
        trade,
        order,
        order_fill,
        experience_score,
        entry_proposal,
        trade_measurement,
        protective_order_change,
        action_record,
        lesson,
        notification,
        audit_event,
        catalog_sync,
        halt,
        service_run,
    }
}
