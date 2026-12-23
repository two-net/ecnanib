//! The export of cost records (COST-008): the AI calls of a user, as CSV.
//!
//! One line for each call that is still kept, in the order that the calls
//! were recorded in, with all that COST-001 records of it. A call that was
//! summarized and removed after `retention.ai_calls_days` (DB-005) is no
//! record any more: it is in the totals of `costs`, and not here.
//!
//! - **Tokens and prices.** A column for the count and one for the unit
//!   price of each token type of [`TOKEN_TYPES`], in US dollars for one
//!   million tokens. Empty where the provider reported no tokens of the
//!   type, and where the type had no price.
//! - **Cost.** `estimated_cost_usd`: an estimate (COST-007). Empty where the
//!   cost is not known, and never 0 for that (COST-003).
//! - **Text.** A name is quoted. One that a spreadsheet would take for a
//!   formula is written after an apostrophe, so that it stays a name: the
//!   name of a model is its provider's to choose.
//!
//! The file is written a batch of calls at a time, so that an export of any
//! length holds only one batch in memory.

use std::{collections::HashMap, fmt::Write as _};

use chrono::{NaiveDate, SecondsFormat};
use sea_orm::{
    ActiveEnum, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, prelude::Decimal,
};

use super::midnight;
use crate::{
    agents::settings::written,
    db::entity::{Owned, agent, ai_call, ai_call_token, provider_model},
    provider::token_type,
};

/// The token types that a line has columns for: every one that an adapter
/// names.
pub const TOKEN_TYPES: [&str; 4] = [
    token_type::INPUT,
    token_type::OUTPUT,
    token_type::CACHE_READ,
    token_type::CACHE_WRITE,
];

/// How many calls one batch holds.
pub const BATCH: u64 = 1_000;

/// The calls that an export holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    /// Whose calls: an export is of one user's own (ACC-004).
    pub user_id: i64,
    /// The calls for one agent, or every call of the user: those for an
    /// agent, and those that validated a key.
    pub agent_id: Option<i64>,
    /// The calls that were made from this UTC day on, or all that are kept.
    pub from: Option<NaiveDate>,
}

/// The first line of an export: what the columns hold.
pub fn header() -> String {
    let mut header = "called_at,agent_id,agent,decision,purpose,role,provider,model,outcome,\
                      response_ms"
        .to_owned();
    for token_type in TOKEN_TYPES {
        let _ = write!(header, ",{token_type}_tokens,{token_type}_usd_per_million");
    }
    header.push_str(",estimated_cost_usd\r\n");
    header
}

/// A text field: quoted, with a quote in it doubled. A text that a
/// spreadsheet would take for a formula follows an apostrophe.
fn text(field: &str) -> String {
    let mut quoted = String::with_capacity(field.len() + 3);
    quoted.push('"');
    if field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        quoted.push('\'');
    }
    for character in field.chars() {
        if character == '"' {
            quoted.push('"');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// A number, or nothing where there is none.
fn number(number: Option<impl ToString>) -> String {
    number.map(|number| number.to_string()).unwrap_or_default()
}

/// An exact amount as a person would type it, or nothing where it is not
/// known.
fn amount(amount: Option<Decimal>) -> String {
    amount.map(written).unwrap_or_default()
}

/// The line of `call`, which used `tokens`.
fn line(
    call: &ai_call::Model,
    tokens: &[ai_call_token::Model],
    agent: Option<&str>,
    model: Option<&str>,
) -> String {
    let mut line = format!(
        "{},{},{},{},{},{},{},{},{},{}",
        call.called_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        number(call.agent_id),
        agent.map(text).unwrap_or_default(),
        number(call.decision_id),
        call.purpose.to_value(),
        call.role.map(|role| role.slug()).unwrap_or_default(),
        call.provider,
        model.map(text).unwrap_or_default(),
        call.outcome.to_value(),
        call.response_ms,
    );
    for token_type in TOKEN_TYPES {
        let used = tokens.iter().find(|used| used.token_type == token_type);
        let _ = write!(
            line,
            ",{},{}",
            number(used.map(|used| used.tokens)),
            amount(used.and_then(|used| used.unit_price)),
        );
    }
    let _ = write!(line, ",{}\r\n", amount(call.cost));
    line
}

/// The lines of the next calls of `scope`: those that were recorded after
/// the call `after`, [`BATCH`] at most, with the last of them to ask on
/// from. None once there is no call left.
pub async fn batch(
    db: &impl ConnectionTrait,
    scope: &Scope,
    after: i64,
) -> Result<Option<(String, i64)>, DbErr> {
    let mut calls = ai_call::Entity::owned_by(scope.user_id)
        .filter(ai_call::Column::Id.gt(after))
        .order_by_asc(ai_call::Column::Id)
        .limit(BATCH);
    if let Some(agent) = scope.agent_id {
        calls = calls.filter(ai_call::Column::AgentId.eq(agent));
    }
    if let Some(from) = scope.from {
        calls = calls.filter(ai_call::Column::CalledAt.gte(midnight(from)));
    }
    let calls = calls.all(db).await?;
    let Some(last) = calls.last().map(|call| call.id) else {
        return Ok(None);
    };

    let mut tokens: HashMap<i64, Vec<ai_call_token::Model>> = HashMap::new();
    let used = ai_call_token::Entity::find()
        .filter(ai_call_token::Column::AiCallId.is_in(calls.iter().map(|call| call.id)))
        .all(db)
        .await?;
    for used in used {
        tokens.entry(used.ai_call_id).or_default().push(used);
    }
    let agents: HashMap<i64, String> = agent::Entity::owned_by(scope.user_id)
        .filter(agent::Column::Id.is_in(calls.iter().filter_map(|call| call.agent_id)))
        .all(db)
        .await?
        .into_iter()
        .map(|agent| (agent.id, agent.name))
        .collect();
    let called = calls.iter().filter_map(|call| call.provider_model_id);
    let models: HashMap<i64, String> = provider_model::Entity::find()
        .filter(provider_model::Column::Id.is_in(called))
        .all(db)
        .await?
        .into_iter()
        .map(|model| (model.id, model.model_id))
        .collect();

    let mut lines = String::new();
    for call in &calls {
        let used = tokens.get(&call.id).map_or(&[][..], Vec::as_slice);
        let agent = call.agent_id.and_then(|agent| agents.get(&agent));
        let model = call.provider_model_id.and_then(|model| models.get(&model));
        lines.push_str(&line(
            call,
            used,
            agent.map(String::as_str),
            model.map(String::as_str),
        ));
    }
    Ok(Some((lines, last)))
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::provider::{ProviderId, Role};

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn call(cost: Option<&str>) -> ai_call::Model {
        ai_call::Model {
            id: 7,
            user_id: 1,
            agent_id: Some(3),
            decision_id: Some(41),
            purpose: ai_call::Purpose::Decision,
            role: Some(Role::Strategist),
            provider: ProviderId::Gpt,
            provider_model_id: Some(9),
            cost: cost.map(decimal),
            outcome: ai_call::Outcome::Succeeded,
            called_at: Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 5).unwrap(),
            response_ms: 1840,
        }
    }

    fn used(token_type: &str, tokens: i64, unit_price: Option<&str>) -> ai_call_token::Model {
        ai_call_token::Model {
            ai_call_id: 7,
            token_type: token_type.to_owned(),
            user_id: 1,
            tokens,
            unit_price: unit_price.map(decimal),
        }
    }

    /// COST-008, COST-001: a line holds all that is recorded of a call, under
    /// the columns that the first line names.
    #[test]
    fn a_line_holds_what_is_recorded_of_a_call() {
        assert_eq!(
            header(),
            "called_at,agent_id,agent,decision,purpose,role,provider,model,outcome,response_ms,\
             input_tokens,input_usd_per_million,output_tokens,output_usd_per_million,\
             cache_read_tokens,cache_read_usd_per_million,cache_write_tokens,\
             cache_write_usd_per_million,estimated_cost_usd\r\n"
        );
        let tokens = [
            used("output", 200, Some("10.00")),
            used("input", 1_000, Some("1.25")),
            used("cache_read", 400, Some("0.125")),
        ];
        let line = line(
            &call(Some("0.003300")),
            &tokens,
            Some("Scalper"),
            Some("gpt-fake-1"),
        );
        assert_eq!(
            line,
            "2026-12-23T09:00:05Z,3,\"Scalper\",41,decision,strategist,gpt,\"gpt-fake-1\",\
             succeeded,1840,1000,1.25,200,10,400,0.125,,,0.0033\r\n"
        );
        assert_eq!(
            line.matches(',').count(),
            header().matches(',').count(),
            "{line}"
        );
    }

    /// COST-003: a cost that is not known is an empty field, and never 0.
    /// A call that validated a key names no agent, cycle, role or model.
    #[test]
    fn an_unknown_cost_is_an_empty_field() {
        let unpriced = line(
            &call(None),
            &[used("input", 300, None)],
            Some("Scalper"),
            None,
        );
        assert!(
            unpriced.ends_with(",succeeded,1840,300,,,,,,,,\r\n"),
            "{unpriced}"
        );

        let validation = ai_call::Model {
            agent_id: None,
            decision_id: None,
            purpose: ai_call::Purpose::Validation,
            role: None,
            provider_model_id: None,
            outcome: ai_call::Outcome::TimedOut,
            ..call(Some("0"))
        };
        assert_eq!(
            line(&validation, &[], None, None),
            "2026-12-23T09:00:05Z,,,,validation,,gpt,,timed_out,1840,,,,,,,,,0\r\n"
        );
    }

    /// COST-008: a name is one field whatever is in it, and no spreadsheet
    /// takes it for a formula.
    #[test]
    fn a_name_stays_a_name() {
        assert_eq!(text("Scalper"), "\"Scalper\"");
        assert_eq!(text("BTC, 15m"), "\"BTC, 15m\"");
        assert_eq!(text("The \"fast\" one"), "\"The \"\"fast\"\" one\"");
        assert_eq!(text("two\nlines"), "\"two\nlines\"");
        for formula in ["=1+1", "+1", "-1", "@SUM(A1)", "\t=1"] {
            assert_eq!(text(formula), format!("\"'{formula}\""));
        }
        assert_eq!(text(""), "\"\"");
    }
}
