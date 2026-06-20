//! Authentication primitives: password hashing (argon2) and JWT
//! encode/decode (jsonwebtoken). Shared by the auth routes and the JWT
//! middleware so the token format stays in one place.

use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use chrono::Utc;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use uuid::Uuid;

use crate::config::JwtConfig;
use crate::domain::user::{Claims, Role};
use crate::error::{AppError, AppResult};

/// Hash a plaintext password with Argon2id and a random salt.
pub fn hash_password(plaintext: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(plaintext.as_bytes(), &salt)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("password hashing failed: {e}")))?;
    Ok(hash.to_string())
}

/// Verify a plaintext password against a stored PHC hash string.
pub fn verify_password(plaintext: &str, stored_hash: &str) -> AppResult<bool> {
    let parsed = PasswordHash::new(stored_hash)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("invalid stored hash: {e}")))?;
    Ok(Argon2::default()
        .verify_password(plaintext.as_bytes(), &parsed)
        .is_ok())
}

/// Issue a signed JWT for the given user identity.
pub fn issue_token(
    config: &JwtConfig,
    user_id: Uuid,
    email: &str,
    role: Role,
) -> AppResult<String> {
    let now = Utc::now().timestamp();
    let claims = Claims {
        sub: user_id,
        email: email.to_string(),
        role,
        iat: now,
        exp: now + config.expiry_secs,
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(config.secret.as_bytes()),
    )
    .map_err(|e| AppError::Internal(anyhow::anyhow!("token encoding failed: {e}")))
}

/// Validate and decode a JWT, returning its claims. Expired or malformed
/// tokens yield [`AppError::Unauthorized`].
pub fn decode_token(config: &JwtConfig, token: &str) -> AppResult<Claims> {
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(config.secret.as_bytes()),
        &Validation::default(),
    )
    .map(|data| data.claims)
    .map_err(|_| AppError::Unauthorized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip() {
        let hash = hash_password("s3cret-password").unwrap();
        assert!(verify_password("s3cret-password", &hash).unwrap());
        assert!(!verify_password("wrong", &hash).unwrap());
    }

    #[test]
    fn jwt_round_trip() {
        let config = JwtConfig {
            secret: "test-secret-test-secret-test-secret".into(),
            expiry_secs: 3600,
        };
        let id = Uuid::new_v4();
        let token = issue_token(&config, id, "a@b.com", Role::User).unwrap();
        let claims = decode_token(&config, &token).unwrap();
        assert_eq!(claims.sub, id);
        assert_eq!(claims.email, "a@b.com");
    }

    #[test]
    fn jwt_rejects_tampered_secret() {
        let config = JwtConfig {
            secret: "test-secret-test-secret-test-secret".into(),
            expiry_secs: 3600,
        };
        let token = issue_token(&config, Uuid::new_v4(), "a@b.com", Role::User).unwrap();
        let other = JwtConfig {
            secret: "different-secret-different-secret".into(),
            expiry_secs: 3600,
        };
        assert!(decode_token(&other, &token).is_err());
    }
}
