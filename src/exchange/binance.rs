//! Binance adapter: Spot and USDⓈ-margined Futures.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde::Deserialize;

use super::{Exchange, ExchangeError, MarketType};
use crate::config::BinanceSettings;

pub struct Binance {
    spot_url: String,
    futures_url: String,
    http: reqwest::Client,
}

impl Binance {
    pub fn new(settings: &BinanceSettings, http: reqwest::Client) -> Self {
        Self {
            spot_url: settings.spot_url.clone(),
            futures_url: settings.futures_url.clone(),
            http,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerTime {
    server_time: i64,
}

#[async_trait]
impl Exchange for Binance {
    async fn server_time(&self, market: MarketType) -> Result<DateTime<Utc>, ExchangeError> {
        let url = match market {
            MarketType::Spot => format!("{}/api/v3/time", self.spot_url),
            MarketType::Futures => format!("{}/fapi/v1/time", self.futures_url),
        };
        let response = self.http.get(url).send().await.map_err(transport_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(status));
        }
        let body: ServerTime = response.json().await.map_err(transport_error)?;
        DateTime::from_timestamp_millis(body.server_time)
            .ok_or_else(|| ExchangeError::InvalidResponse("server time out of range".into()))
    }
}

fn transport_error(error: reqwest::Error) -> ExchangeError {
    let error = error.without_url();
    if error.is_timeout() {
        ExchangeError::Timeout
    } else if error.is_decode() {
        ExchangeError::InvalidResponse(error.to_string())
    } else {
        ExchangeError::Unavailable(error.to_string())
    }
}

fn status_error(status: StatusCode) -> ExchangeError {
    match status.as_u16() {
        // 429: a request limit was breached. 418: banned for ignoring 429.
        // 403: the limit of the firewall in front of the API was breached.
        403 | 418 | 429 => ExchangeError::RateLimited,
        500..=599 => ExchangeError::Unavailable(format!("HTTP {status}")),
        _ => ExchangeError::InvalidResponse(format!("HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::{Json, Router, http::StatusCode, routing::get};
    use serde_json::json;

    use super::*;
    use crate::{config::HttpSettings, testutil};

    fn binance(base_url: &str) -> Binance {
        let settings = BinanceSettings {
            spot_url: base_url.to_owned(),
            futures_url: base_url.to_owned(),
        };
        Binance::new(&settings, testutil::http_client())
    }

    #[tokio::test]
    async fn reads_the_clock_of_each_market() {
        let router = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": 1_797_870_103_286_i64 })) }),
            )
            .route(
                "/fapi/v1/time",
                get(|| async { Json(json!({ "serverTime": 1_797_870_999_000_i64 })) }),
            );
        let exchange = binance(&testutil::serve(router).await);

        let spot = exchange.server_time(MarketType::Spot).await.unwrap();
        let futures = exchange.server_time(MarketType::Futures).await.unwrap();

        assert_eq!(spot.timestamp_millis(), 1_797_870_103_286);
        assert_eq!(futures.timestamp_millis(), 1_797_870_999_000);
    }

    #[tokio::test]
    async fn maps_failures_onto_the_contract() {
        let router = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { StatusCode::TOO_MANY_REQUESTS }),
            )
            .route("/fapi/v1/time", get(|| async { StatusCode::BAD_GATEWAY }));
        let exchange = binance(&testutil::serve(router).await);

        assert!(matches!(
            exchange.server_time(MarketType::Spot).await,
            Err(ExchangeError::RateLimited)
        ));
        assert!(matches!(
            exchange.server_time(MarketType::Futures).await,
            Err(ExchangeError::Unavailable(_))
        ));
    }

    /// The limit for one call is `http.timeout_seconds` (DEC-010).
    #[tokio::test]
    async fn gives_up_after_the_configured_timeout() {
        let silent = get(std::future::pending::<()>);
        let base_url = testutil::serve(Router::new().route("/api/v3/time", silent)).await;
        let settings = BinanceSettings {
            spot_url: base_url.clone(),
            futures_url: base_url,
        };
        let limits = HttpSettings {
            timeout: Duration::from_millis(50),
            connect_timeout: Duration::from_secs(5),
        };
        let exchange = Binance::new(&settings, crate::http_client(&limits).unwrap());

        let result = exchange.server_time(MarketType::Spot).await;
        assert!(matches!(result, Err(ExchangeError::Timeout)), "{result:?}");
    }

    #[tokio::test]
    async fn rejects_a_body_that_is_not_a_clock() {
        let router = Router::new().route("/api/v3/time", get(|| async { Json(json!({})) }));
        let exchange = binance(&testutil::serve(router).await);

        assert!(matches!(
            exchange.server_time(MarketType::Spot).await,
            Err(ExchangeError::InvalidResponse(_))
        ));
    }
}
