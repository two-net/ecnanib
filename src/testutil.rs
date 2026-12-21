//! Helpers shared by the tests. No test makes an external call.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    Router,
    http::{HeaderMap, StatusCode, Uri, header},
};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;

use crate::{
    AppState,
    config::{ProviderSettings, Secret, Settings},
    exchange::fake::FakeExchange,
    provider::{ModelInfo, Provider, ProviderId, fake::FakeProvider},
};

const KEY: &str = "test-key";

pub fn key() -> Secret {
    Secret::new(KEY)
}

pub const MASTER_KEY: [u8; 32] = [7; 32];

/// The template, with the three settings that only an operator can give
/// filled in.
pub fn config_text() -> String {
    let master_key = BASE64_STANDARD.encode(MASTER_KEY);
    include_str!("../config.example.toml")
        .replace(
            "master_key = \"\"",
            &format!("master_key = \"{master_key}\""),
        )
        .replace("emails = []", "emails = [\"admin@example.com\"]")
        .replace("outbound_ips = []", "outbound_ips = [\"203.0.113.10\"]")
}

pub fn settings() -> Settings {
    Settings::parse(&config_text()).unwrap()
}

/// The client the application builds, with the template's timeouts.
pub fn http_client() -> reqwest::Client {
    crate::http_client(&settings().http).unwrap()
}

/// Serves `router` on a free local port and returns its base URL.
pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

/// A server that redirects every request to a second server, and a flag that
/// tells whether the second server was reached.
pub async fn redirecting_server() -> (String, Arc<AtomicBool>) {
    let reached = Arc::new(AtomicBool::new(false));
    let flag = reached.clone();
    let elsewhere = serve(Router::new().fallback(move || {
        flag.store(true, Ordering::SeqCst);
        async { "elsewhere" }
    }))
    .await;
    let base_url = serve(Router::new().fallback(move |uri: Uri| {
        let location = format!("{elsewhere}{}", uri.path());
        async move { (StatusCode::FOUND, [(header::LOCATION, location)]) }
    }))
    .await;
    (base_url, reached)
}

pub fn provider_settings(base_url: &str) -> ProviderSettings {
    ProviderSettings {
        base_url: base_url.to_owned(),
        catalog_api_key: key(),
    }
}

/// Whether the request carries the test key as a bearer token.
pub fn has_bearer(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|value| value.as_bytes() == format!("Bearer {KEY}").as_bytes())
}

/// Whether the request carries the test key in the header `name`.
pub fn has_key(headers: &HeaderMap, name: &str) -> bool {
    headers
        .get(name)
        .is_some_and(|value| value.as_bytes() == KEY.as_bytes())
}

pub fn exchange_time() -> DateTime<Utc> {
    DateTime::from_timestamp(1_797_870_000, 0).unwrap()
}

/// Application state with test doubles for every external system and no
/// database connection.
pub fn state() -> AppState {
    let providers = ProviderId::ALL
        .into_iter()
        .map(|id| {
            let model = ModelInfo {
                id: format!("{id}-fake-1"),
                display_name: format!("{id} fake 1"),
            };
            let provider: Arc<dyn Provider> = Arc::new(FakeProvider {
                id,
                models: vec![model],
            });
            (id, provider)
        })
        .collect::<HashMap<_, _>>();
    AppState {
        settings: Arc::new(settings()),
        db: DatabaseConnection::default(),
        exchange: Arc::new(FakeExchange {
            time: exchange_time(),
        }),
        providers: Arc::new(providers),
    }
}
