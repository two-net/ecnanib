//! Credential: owner, service, encrypted value, masked form, validation state.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "credentials")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub service: Service,
    /// The value under authenticated encryption with the master key (KEY-002).
    pub ciphertext: Vec<u8>,
    /// Unique for each stored value (KEY-002).
    pub nonce: Vec<u8>,
    /// All that is ever shown again (KEY-003).
    pub masked: String,
    pub validation_state: ValidationState,
    pub validated_at: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// What the credential opens: the exchange or one of the providers (KEY-001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Service {
    Binance,
    Claude,
    Gemini,
    Gpt,
    Grok,
}

/// The result of the last validation (KEY-006).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum ValidationState {
    Unchecked,
    Valid,
    Invalid,
}
