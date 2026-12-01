use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("not found")]
    NotFound,
    #[error("requested range is not satisfiable")]
    RangeNotSatisfiable,
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    TooManyRequests(String),
    #[error("internal error: {0}")]
    Internal(String),
    #[error("{0}")]
    Upstream(String),
}

impl IntoResponse for ServiceError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            ServiceError::NotFound => (StatusCode::NOT_FOUND, self.to_string()),
            ServiceError::RangeNotSatisfiable => {
                (StatusCode::RANGE_NOT_SATISFIABLE, self.to_string())
            }
            ServiceError::Invalid(_) => (StatusCode::BAD_REQUEST, self.to_string()),
            ServiceError::Forbidden(_) => (StatusCode::FORBIDDEN, self.to_string()),
            ServiceError::Conflict(_) => (StatusCode::CONFLICT, self.to_string()),
            ServiceError::TooManyRequests(_) => (StatusCode::TOO_MANY_REQUESTS, self.to_string()),
            ServiceError::Upstream(m) => (StatusCode::BAD_GATEWAY, m.clone()),
            ServiceError::Internal(detail) => {
                // Storage and library errors can name paths or SQL; log them, don't return them.
                tracing::error!("internal error: {detail}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal error".to_string(),
                )
            }
        };
        (status, Json(json!({"error": message}))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn internal_details_are_not_returned() {
        let res = ServiceError::Internal("no such table: secrets".into()).into_response();
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("internal error"));
        assert!(!text.contains("secrets"));
    }
}
