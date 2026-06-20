//! JWT authentication extractor.
//!
//! [`AuthUser`] is an Axum extractor: any handler that names it in its
//! signature is automatically guarded. It pulls the `Authorization: Bearer`
//! header, validates the token via [`auth_service::decode_token`], and exposes
//! the decoded [`Claims`] to the handler. A missing or invalid token yields a
//! `401` through [`AppError::Unauthorized`].

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use crate::domain::user::{Claims, Role};
use crate::error::AppError;
use crate::services::auth_service;
use crate::state::AppState;

/// Authenticated user identity, extracted from a validated JWT.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub claims: Claims,
}

impl AuthUser {
    pub fn role(&self) -> Role {
        self.claims.role
    }

    /// Require that the caller has the admin role, else `403`.
    pub fn require_admin(&self) -> Result<(), AppError> {
        if self.claims.role == Role::Admin {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(AppError::Unauthorized)?;

        let token = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
            .ok_or(AppError::Unauthorized)?
            .trim();

        let claims = auth_service::decode_token(&state.config.jwt, token)?;
        Ok(AuthUser { claims })
    }
}
