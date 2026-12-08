//! Argon2id password hashing and HS256 access tokens, compatible with the previous Python service.

use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use jsonwebtoken::{Algorithm as JwtAlgorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, ApiResult};

fn hasher() -> Argon2<'static> {
    // Same cost as pwdlib's recommended settings: 64 MiB, 3 passes, 4 lanes.
    let params = Params::new(65_536, 3, 4, Some(32)).expect("constant Argon2 parameters are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

pub async fn hash_password(password: String) -> ApiResult<String> {
    tokio::task::spawn_blocking(move || hasher().hash_password(password.as_bytes()).map(|h| h.to_string()))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .map_err(|e| ApiError::Internal(e.to_string()))
}

pub async fn verify_password(password: String, hashed: String) -> ApiResult<bool> {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hashed).is_ok_and(|parsed| hasher().verify_password(password.as_bytes(), &parsed).is_ok())
    })
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))
}

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    exp: i64,
}

pub fn create_access_token(secret: &str, subject: &str, minutes: i64) -> ApiResult<String> {
    let claims = Claims {
        sub: subject.to_string(),
        exp: chrono::Utc::now().timestamp() + minutes * 60,
    };
    let internal = |e: jsonwebtoken::errors::Error| ApiError::Internal(e.to_string());
    let key = EncodingKey::from_secret(secret.as_bytes()).map_err(internal)?;
    jsonwebtoken::encode(&Header::new(JwtAlgorithm::HS256), &claims, &key).map_err(internal)
}

pub fn decode_access_token(secret: &str, token: &str) -> Option<String> {
    let mut validation = Validation::new(JwtAlgorithm::HS256);
    validation.leeway = 0;
    let key = DecodingKey::from_secret(secret.as_bytes()).ok()?;
    jsonwebtoken::decode::<Claims>(token, &key, &validation)
        .ok()
        .map(|data| data.claims.sub)
}

/// 32 random bytes, URL-safe base64 without padding.
pub fn random_token() -> ApiResult<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}
