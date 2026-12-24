//! Error conversion, matching the Go package's table so failover behaves
//! the same as with the built-in providers.

use std::time::Duration;

use laravel::Error;
use laravel::ai::{InsufficientCredits, Overloaded, ProviderError, RateLimited};

pub(crate) const PROVIDER: &str = "copilot";

/// A `session.error` event, reduced to the fields conversion needs.
#[derive(Debug, Clone, Default)]
pub(crate) struct SessionError {
    pub error_type: String,
    pub message: String,
    pub error_code: Option<String>,
    pub retry_after_seconds: Option<f64>,
}

pub(crate) fn convert_session_error(error: &SessionError) -> Error {
    let code = error.error_code.as_deref().unwrap_or("");
    let message = error.message.clone();
    if error.error_type == "rate_limit" || code.contains("rate_limited") {
        let retry_after = error
            .retry_after_seconds
            .filter(|seconds| *seconds > 0.0)
            .map(Duration::from_secs_f64);
        return Error::from(RateLimited::new(PROVIDER, message, retry_after));
    }
    if error.error_type == "quota" || code == "ai_credit_soft_cap_exhausted" {
        return Error::from(InsufficientCredits::new(PROVIDER, message));
    }
    if error.error_type == "capacity" || code == "flex_capacity_unavailable" {
        return Error::from(Overloaded::new(PROVIDER, message, None));
    }
    let failoverable = !matches!(
        error.error_type.as_str(),
        "authentication" | "authorization" | "policy"
    );
    Error::from(
        ProviderError::new(PROVIDER, None, message, failoverable).with_code(code.to_owned()),
    )
}

/// Client start / session creation / send failures. Authentication and
/// model-availability problems surface here as RPC errors, so they are
/// classified by message, in this order.
pub(crate) fn convert_error(error: &dyn std::fmt::Display) -> Error {
    let message = error.to_string();
    let lower = message.to_lowercase();
    if lower.contains("authentication failed")
        || lower.contains("bad credentials")
        || lower.contains("no_account")
        || lower.contains("is not available")
    {
        return Error::from(ProviderError::new(PROVIDER, None, message, false));
    }
    if lower.contains("rate limit") || lower.contains("rate_limited") {
        return Error::from(RateLimited::new(PROVIDER, message, None));
    }
    if lower.contains("ai_credit") || lower.contains("quota") {
        return Error::from(InsufficientCredits::new(PROVIDER, message));
    }
    Error::from(ProviderError::new(PROVIDER, None, message, true))
}

pub(crate) fn provider_error(message: impl Into<String>) -> Error {
    Error::from(ProviderError::new(PROVIDER, None, message, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_error(error_type: &str, code: Option<&str>) -> SessionError {
        SessionError {
            error_type: error_type.to_owned(),
            message: "boom".to_owned(),
            error_code: code.map(str::to_owned),
            retry_after_seconds: None,
        }
    }

    #[test]
    fn session_error_table() {
        assert!(convert_session_error(&session_error("rate_limit", None)).is::<RateLimited>());
        assert!(
            convert_session_error(&session_error("query", Some("rate_limited")))
                .is::<RateLimited>()
        );
        assert!(convert_session_error(&session_error("quota", None)).is::<InsufficientCredits>());
        assert!(
            convert_session_error(&session_error(
                "query",
                Some("ai_credit_soft_cap_exhausted")
            ))
            .is::<InsufficientCredits>()
        );
        assert!(convert_session_error(&session_error("capacity", None)).is::<Overloaded>());

        let auth = convert_session_error(&session_error("authentication", Some("no_account")));
        let provider = auth.downcast_ref::<ProviderError>().unwrap();
        assert!(!provider.failoverable);
        assert_eq!(provider.code.as_deref(), Some("no_account"));

        let unknown = convert_session_error(&session_error("something_new", None));
        assert!(
            unknown
                .downcast_ref::<ProviderError>()
                .unwrap()
                .failoverable
        );
    }

    #[test]
    fn rpc_error_table() {
        let auth = convert_error(&"Authentication failed: bad credentials");
        assert!(!auth.downcast_ref::<ProviderError>().unwrap().failoverable);
        let model = convert_error(&"Model gpt-x is not available");
        assert!(!model.downcast_ref::<ProviderError>().unwrap().failoverable);
        assert!(convert_error(&"rate limit exceeded").is::<RateLimited>());
        assert!(convert_error(&"ai_credit_soft_cap_exhausted").is::<InsufficientCredits>());
        let other = convert_error(&"connection reset");
        assert!(other.downcast_ref::<ProviderError>().unwrap().failoverable);
    }
}
