//! Credential: owner, service, encrypted value, masked form, validation state.
//!
//! A user has one credential for each service. The rules are in
//! [`crate::credentials`].

use std::fmt;

use sea_orm::entity::prelude::*;

use crate::provider::ProviderId;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "credentials")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique_key = "user_service")]
    pub user_id: i64,
    #[sea_orm(unique_key = "user_service")]
    pub service: Service,
    /// The value under authenticated encryption with the master key (KEY-002).
    pub ciphertext: Vec<u8>,
    /// Unique for each stored value (KEY-002).
    pub nonce: Vec<u8>,
    /// All that is ever shown again (KEY-003).
    pub masked: String,
    pub validation_state: ValidationState,
    pub validated_at: Option<DateTimeUtc>,
    // What Binance told about the key when it was last checked (KEY-007,
    // KEY-008). Null for a provider's key.
    /// Whether the key may trade on the Spot market.
    pub spot_trading: Option<bool>,
    /// Whether the key may trade on the Futures market.
    pub futures_trading: Option<bool>,
    /// Whether the key works from listed addresses only.
    pub ip_restricted: Option<bool>,
    /// Whether the Futures account of the key is in one-way position mode
    /// (EXC-006). Null for a key that may not trade on Futures.
    pub one_way: Option<bool>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// What the credential opens: the exchange or one of the providers (KEY-001).
///
/// In the address of a page a service is written as the database stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Service {
    Binance,
    Claude,
    Gemini,
    Gpt,
    Grok,
}

impl Service {
    /// In the order a page shows them.
    pub const ALL: [Self; 5] = [
        Self::Binance,
        Self::Claude,
        Self::Gemini,
        Self::Gpt,
        Self::Grok,
    ];

    /// The provider whose key this is. Binance is none.
    pub fn provider(self) -> Option<ProviderId> {
        match self {
            Self::Binance => None,
            Self::Claude => Some(ProviderId::Claude),
            Self::Gemini => Some(ProviderId::Gemini),
            Self::Gpt => Some(ProviderId::Gpt),
            Self::Grok => Some(ProviderId::Grok),
        }
    }

    /// The service that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.slug() == slug)
    }

    /// The service as the database and the address of a page write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Binance => "binance",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::Gpt => "gpt",
            Self::Grok => "grok",
        }
    }
}

/// The service as a person reads it.
impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Binance => "Binance",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Gpt => "GPT",
            Self::Grok => "Grok",
        })
    }
}

impl From<ProviderId> for Service {
    fn from(provider: ProviderId) -> Self {
        match provider {
            ProviderId::Claude => Self::Claude,
            ProviderId::Gemini => Self::Gemini,
            ProviderId::Gpt => Self::Gpt,
            ProviderId::Grok => Self::Grok,
        }
    }
}

/// The result of the last validation (KEY-006).
///
/// Only a key that passed its check is stored, so nothing is `Unchecked`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum ValidationState {
    Unchecked,
    Valid,
    Invalid,
}

#[cfg(test)]
mod tests {
    use sea_orm::{ActiveEnum, Iterable};

    use super::*;

    /// A service has one name in the database and in the address of a page,
    /// and each provider has its own.
    #[test]
    fn a_service_is_written_one_way() {
        assert_eq!(Service::iter().collect::<Vec<_>>(), Service::ALL);
        for service in Service::ALL {
            assert_eq!(service.to_value(), service.slug());
            assert_eq!(Service::named(service.slug()), Some(service));
        }
        for unknown in ["", "Binance", "binance ", "openai", "1"] {
            assert_eq!(Service::named(unknown), None, "{unknown}");
        }
        assert_eq!(Service::Binance.provider(), None);
        for provider in ProviderId::ALL {
            let service = Service::from(provider);
            assert_eq!(service.provider(), Some(provider));
            assert_eq!(service.slug(), provider.to_string());
        }
        assert_eq!(Service::Gpt.to_string(), "GPT");
    }
}
