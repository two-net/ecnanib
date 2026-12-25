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
    /// The models that a provider offers to the key, by their identifiers:
    /// what its last check found. Null for the Binance key.
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub models: Option<Json>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// A key for the exchange, and one for each provider of
/// [`crate::provider::with_providers`]: the list there is the one place
/// that names a provider (MNT-003).
macro_rules! service {
    ($($provider:ident: $module:ident::$adapter:ident),+ $(,)?) => {
        /// What the credential opens: the exchange or one of the providers
        /// (KEY-001).
        ///
        /// In the address of a page a service is written as the database
        /// stores it.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
        #[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
        pub enum Service {
            Binance,
            $($provider),+
        }

        impl Service {
            /// In the order a page shows them.
            pub const ALL: [Self; 1 + ProviderId::ALL.len()] =
                [Self::Binance, $(Self::$provider),+];

            /// The provider whose key this is. Binance is none.
            pub fn provider(self) -> Option<ProviderId> {
                match self {
                    Self::Binance => None,
                    $(Self::$provider => Some(ProviderId::$provider)),+
                }
            }
        }

        impl From<ProviderId> for Service {
            fn from(provider: ProviderId) -> Self {
                match provider {
                    $(ProviderId::$provider => Self::$provider),+
                }
            }
        }
    };
}
crate::provider::with_providers!(service);

impl Service {
    /// The service that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.slug() == slug)
    }

    /// The service as the database and the address of a page write it.
    pub fn slug(self) -> &'static str {
        match self.provider() {
            None => "binance",
            Some(provider) => provider.slug(),
        }
    }
}

impl Service {
    /// The hue that marks a provider beside its name, as the styles name
    /// it. The exchange has none.
    pub fn hue(self) -> &'static str {
        self.provider().map_or("", ProviderId::hue)
    }
}

/// The service as a person reads it.
impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.provider() {
            None => "Binance",
            Some(provider) => provider.name(),
        })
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
