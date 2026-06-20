//! Authentication routes: registration, login, and an authenticated `/me`
//! example that demonstrates the [`AuthUser`] extractor guarding a handler.

use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};
use validator::Validate;

use crate::db::user_repo;
use crate::domain::user::{Role, UserView};
use crate::error::{AppError, AppResult};
use crate::middleware::jwt::AuthUser;
use crate::response::ApiResponse;
use crate::services::auth_service;
use crate::state::AppState;

#[derive(Debug, Deserialize, Validate)]
pub struct RegisterRequest {
    #[validate(email(message = "must be a valid email address"))]
    pub email: String,
    #[validate(length(min = 8, message = "password must be at least 8 characters"))]
    pub password: String,
}

#[derive(Debug, Deserialize, Validate)]
pub struct LoginRequest {
    #[validate(email)]
    pub email: String,
    #[validate(length(min = 1))]
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
}

/// `POST /auth/register` — create a new user, returning its public view.
pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRequest>,
) -> AppResult<ApiResponse<UserView>> {
    payload.validate()?;

    if user_repo::find_by_email(&state.db, &payload.email)
        .await?
        .is_some()
    {
        return Err(AppError::Conflict);
    }

    let hash = auth_service::hash_password(&payload.password)?;
    let user = user_repo::create_user(&state.db, &payload.email, &hash, Role::User).await?;

    metrics::counter!("auth_registrations_total").increment(1);
    Ok(ApiResponse::created(user.into()).description("user account created"))
}

/// `POST /auth/login` — verify credentials and issue a JWT access token.
pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> AppResult<ApiResponse<TokenResponse>> {
    payload.validate()?;

    // Generic error for both "no such user" and "bad password" to avoid
    // leaking which emails are registered.
    let user = user_repo::find_by_email(&state.db, &payload.email)
        .await?
        .ok_or(AppError::Unauthorized)?;

    if !auth_service::verify_password(&payload.password, &user.password_hash)? {
        return Err(AppError::Unauthorized);
    }

    let token = auth_service::issue_token(&state.config.jwt, user.id, &user.email, user.role)?;

    metrics::counter!("auth_logins_total").increment(1);
    Ok(ApiResponse::ok(TokenResponse {
        access_token: token,
        token_type: "Bearer",
        expires_in: state.config.jwt.expiry_secs,
    }))
}

/// `GET /me` — return the authenticated caller's profile. Guarded by the
/// [`AuthUser`] extractor; an absent or invalid token yields `401`.
pub async fn me(State(state): State<AppState>, user: AuthUser) -> AppResult<ApiResponse<UserView>> {
    let found = user_repo::find_by_id(&state.db, user.claims.sub)
        .await?
        .ok_or(AppError::Unauthorized)?;
    Ok(ApiResponse::ok(found.into()))
}
