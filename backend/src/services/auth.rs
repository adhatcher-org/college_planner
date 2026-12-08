use chrono::{Duration, Utc};
use sqlx::Row;

use crate::config::Settings;
use crate::db::Db;
use crate::error::ApiResult;
use crate::models::{USER_COLUMNS, User, UserRole};
use crate::security::{hash_password, random_token, verify_password};

fn utc_text(value: chrono::DateTime<Utc>) -> String {
    value.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

pub async fn find_by_email(db: &Db, email: &str) -> ApiResult<Option<User>> {
    let sql = format!("SELECT {USER_COLUMNS} FROM users WHERE email = $1");
    let row = db.fetch_optional(db.query(sql).bind(email.to_lowercase())).await?;
    Ok(row.map(|r| User::from_row(&r)).transpose()?)
}

pub async fn find_by_id(db: &Db, id: i64) -> ApiResult<Option<User>> {
    let sql = format!("SELECT {USER_COLUMNS} FROM users WHERE id = $1");
    let row = db.fetch_optional(db.query(sql).bind(id)).await?;
    Ok(row.map(|r| User::from_row(&r)).transpose()?)
}

pub async fn create_user(
    db: &Db,
    email: &str,
    first_name: &str,
    last_name: &str,
    password: &str,
    role: UserRole,
    force_password_reset: bool,
) -> ApiResult<i64> {
    let hash = hash_password(password.to_string()).await?;
    let sql = "INSERT INTO users (email, first_name, last_name, password_hash, role, force_password_reset) \
               VALUES ($1, $2, $3, $4, $5::userrole, $6) RETURNING CAST(id AS BIGINT)";
    let query = db
        .query(sql)
        .bind(email.to_lowercase())
        .bind(first_name.to_string())
        .bind(last_name.to_string())
        .bind(hash)
        .bind(role.stored())
        .bind(force_password_reset);
    Ok(db.insert(query).await?)
}

pub async fn bootstrap_admin(db: &Db, settings: &Settings) -> ApiResult<()> {
    if find_by_email(db, &settings.admin_email).await?.is_some() {
        return Ok(());
    }
    let created = create_user(
        db,
        &settings.admin_email,
        "Default",
        "Admin",
        &settings.admin_initial_password,
        UserRole::Admin,
        true,
    )
    .await;
    match created {
        // Another instance starting at the same moment may have created it first.
        Err(error) if find_by_email(db, &settings.admin_email).await?.is_none() => Err(error),
        _ => Ok(()),
    }
}

pub async fn set_password(db: &Db, user_id: i64, new_password: String) -> ApiResult<()> {
    let hash = hash_password(new_password).await?;
    let sql =
        "UPDATE users SET password_hash = $1, force_password_reset = $2, updated_at = CURRENT_TIMESTAMP WHERE id = $3";
    db.execute(db.query(sql).bind(hash).bind(false).bind(user_id)).await?;
    Ok(())
}

pub async fn create_password_reset_token(db: &Db, settings: &Settings, user_id: i64) -> ApiResult<String> {
    let token = random_token()?;
    let hash = hash_password(token.clone()).await?;
    let expires = utc_text(Utc::now() + Duration::minutes(settings.password_reset_minutes));
    let sql = "INSERT INTO password_reset_tokens (user_id, token_hash, expires_at) VALUES ($1, $2, $3::timestamp)";
    db.execute(db.query(sql).bind(user_id).bind(hash).bind(expires)).await?;
    Ok(token)
}

pub async fn reset_password_with_token(db: &Db, token: &str, new_password: String) -> ApiResult<bool> {
    let sql = "SELECT CAST(id AS BIGINT), CAST(user_id AS BIGINT), CAST(token_hash AS TEXT) \
               FROM password_reset_tokens WHERE used_at IS NULL AND expires_at > $1::timestamp";
    for row in db.fetch_all(db.query(sql).bind(utc_text(Utc::now()))).await? {
        if !verify_password(token.to_string(), row.try_get(2)?).await? {
            continue;
        }
        let (token_id, user_id): (i64, i64) = (row.try_get(0)?, row.try_get(1)?);
        // Claim the token first so that two requests cannot both use it.
        let claim = "UPDATE password_reset_tokens SET used_at = $1::timestamp WHERE id = $2 AND used_at IS NULL \
                     RETURNING CAST(id AS BIGINT)";
        if db
            .fetch_optional(db.query(claim).bind(utc_text(Utc::now())).bind(token_id))
            .await?
            .is_none()
        {
            return Ok(false);
        }
        set_password(db, user_id, new_password).await?;
        return Ok(true);
    }
    Ok(false)
}
