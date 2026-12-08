use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use super::{AppState, CurrentUser, delete_child_records};
use crate::error::{ApiError, ApiResult};
use crate::extract::{self, Form};
use crate::models::{User, UserRole};
use crate::security::{create_access_token, verify_password};
use crate::services::auth::{
    create_password_reset_token, create_user, find_by_email, find_by_id, reset_password_with_token, set_password,
};
use crate::services::email::send_password_reset_email;

const WRONG_PASSWORD: &str = "Current password is incorrect";
const EMAIL_TAKEN: &str = "Email already registered";
const MAX: usize = usize::MAX;

async fn reload(state: &AppState, id: i64) -> ApiResult<Json<User>> {
    find_by_id(&state.db, id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::Internal("user disappeared".into()))
}

async fn require_password(user: &User, password: String) -> ApiResult<()> {
    if verify_password(password, user.password_hash.clone()).await? {
        Ok(())
    } else {
        Err(ApiError::new(StatusCode::BAD_REQUEST, WRONG_PASSWORD))
    }
}

pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<User>)> {
    let mut form = Form::parse(&headers, &body)?;
    let email = form.required("email", extract::email);
    let first_name = form.required("first_name", extract::length(1, 100));
    let last_name = form.required("last_name", extract::length(1, 100));
    let password = form.required("password", extract::length(8, MAX));
    let (Some(email), Some(first_name), Some(last_name), Some(password)) = (email, first_name, last_name, password)
    else {
        return Err(form.error());
    };

    if find_by_email(&state.db, &email).await?.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, EMAIL_TAKEN));
    }
    let id = create_user(
        &state.db,
        &email,
        &first_name,
        &last_name,
        &password,
        UserRole::User,
        false,
    )
    .await?;
    Ok((StatusCode::CREATED, reload(&state, id).await?))
}

pub async fn login(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let mut form = Form::parse(&headers, &body)?;
    let email = form.required("email", extract::email);
    let password = form.required("password", extract::string);
    let (Some(email), Some(password)) = (email, password) else {
        return Err(form.error());
    };

    let rejected = || ApiError::new(StatusCode::UNAUTHORIZED, "Invalid email or password");
    let user = find_by_email(&state.db, &email).await?.ok_or_else(rejected)?;
    if !verify_password(password, user.password_hash.clone()).await? {
        return Err(rejected());
    }
    let settings = &state.settings;
    let token = create_access_token(
        &settings.app_secret_key,
        &user.id.to_string(),
        settings.access_token_minutes,
    )?;
    Ok(Json(
        json!({"access_token": token, "token_type": "bearer", "force_password_reset": user.force_password_reset}),
    ))
}

pub async fn me(CurrentUser(user): CurrentUser) -> Json<User> {
    Json(user)
}

pub async fn update_me(
    State(state): State<AppState>,
    CurrentUser(mut user): CurrentUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<User>> {
    let mut form = Form::parse(&headers, &body)?;
    let email = form.optional("email", extract::email);
    let first_name = form.optional("first_name", extract::length(1, 100));
    let last_name = form.optional("last_name", extract::length(1, 100));
    let current_password = form.optional("current_password", extract::string);
    form.finish()?;

    if let Some(email) = email.map(|e| e.to_lowercase()).filter(|e| *e != user.email) {
        require_password(&user, current_password.unwrap_or_default()).await?;
        if find_by_email(&state.db, &email)
            .await?
            .is_some_and(|other| other.id != user.id)
        {
            return Err(ApiError::new(StatusCode::CONFLICT, EMAIL_TAKEN));
        }
        user.email = email;
    }
    let sql =
        "UPDATE users SET email = $1, first_name = $2, last_name = $3, updated_at = CURRENT_TIMESTAMP WHERE id = $4";
    let query = state
        .db
        .query(sql)
        .bind(user.email)
        .bind(first_name.unwrap_or(user.first_name))
        .bind(last_name.unwrap_or(user.last_name))
        .bind(user.id);
    state.db.execute(query).await?;
    reload(&state, user.id).await
}

/// Serves both `change-password` and `force-password-reset`.
pub async fn change_password(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<User>> {
    let mut form = Form::parse(&headers, &body)?;
    let current = form.required("current_password", extract::string);
    let new = form.required("new_password", extract::length(8, MAX));
    let (Some(current), Some(new)) = (current, new) else {
        return Err(form.error());
    };

    require_password(&user, current).await?;
    set_password(&state.db, user.id, new).await?;
    reload(&state, user.id).await
}

pub async fn delete_me(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<StatusCode> {
    let mut form = Form::parse(&headers, &body)?;
    let Some(current) = form.required("current_password", extract::string) else {
        return Err(form.error());
    };
    require_password(&user, current).await?;

    let db = &state.db;
    let children = db
        .fetch_all(
            db.query("SELECT CAST(id AS BIGINT) FROM children WHERE owner_id = $1")
                .bind(user.id),
        )
        .await?;
    let mut tx = db.pool.begin().await?;
    for child in children {
        delete_child_records(&mut tx, db, sqlx::Row::try_get(&child, 0)?).await?;
    }
    db.query("DELETE FROM password_reset_tokens WHERE user_id = $1")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    db.query("DELETE FROM users WHERE id = $1")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn request_password_reset(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let mut form = Form::parse(&headers, &body)?;
    let Some(email) = form.required("email", extract::email) else {
        return Err(form.error());
    };
    if let Some(user) = find_by_email(&state.db, &email).await? {
        let token = create_password_reset_token(&state.db, &state.settings, user.id).await?;
        send_password_reset_email(&state.settings, &user.email, &token).await?;
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"detail": "If the account exists, a reset email has been sent."})),
    ))
}

pub async fn confirm_password_reset(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let mut form = Form::parse(&headers, &body)?;
    let token = form.required("token", extract::string);
    let password = form.required("password", extract::length(8, MAX));
    let (Some(token), Some(password)) = (token, password) else {
        return Err(form.error());
    };
    if !reset_password_with_token(&state.db, &token, password).await? {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Invalid or expired token"));
    }
    Ok(Json(json!({"detail": "Password reset complete"})))
}
