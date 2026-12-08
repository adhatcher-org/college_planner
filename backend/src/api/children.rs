use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use rust_decimal::Decimal;

use super::{AppState, CurrentUser, delete_child_records};
use crate::error::{ApiError, ApiResult};
use crate::extract::{self, Bound, Form, id_param};
use crate::models::{CHILD_COLUMNS, Child, User};
use crate::money::{money, scaled};
use crate::services::dates::default_college_end_date;

async fn owned_child(state: &AppState, user: &User, id: i64) -> ApiResult<Child> {
    let sql = format!(
        "SELECT {CHILD_COLUMNS} FROM children c JOIN college_accounts a ON a.child_id = c.id \
         WHERE c.id = $1 AND c.owner_id = $2"
    );
    let row = state
        .db
        .fetch_optional(state.db.query(sql).bind(id).bind(user.id))
        .await?;
    let row = row.ok_or_else(|| ApiError::not_found("Child not found"))?;
    Ok(Child::from_row(&row)?)
}

pub async fn list(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Json<Vec<Child>>> {
    let sql = format!(
        "SELECT {CHILD_COLUMNS} FROM children c JOIN college_accounts a ON a.child_id = c.id \
         WHERE c.owner_id = $1 ORDER BY c.first_name, c.id"
    );
    let rows = state.db.fetch_all(state.db.query(sql).bind(user.id)).await?;
    Ok(Json(rows.iter().map(Child::from_row).collect::<Result<_, _>>()?))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Child>)> {
    let mut form = Form::parse(&headers, &body)?;
    let first_name = form.required("first_name", extract::length(1, 100));
    let start = form.required("college_start_date", extract::date);
    let end = form.optional("college_end_date", extract::date);
    let balance = form.defaulted("initial_balance", Decimal::ZERO, extract::amount(Bound::Any));
    let rate = form.defaulted("expected_annual_return_rate", Decimal::new(6, 2), extract::rate);
    let (Some(first_name), Some(start), Some(balance), Some(rate)) = (first_name, start, balance, rate) else {
        return Err(form.error());
    };
    form.finish()?;
    let end = match end {
        Some(end) => end,
        None => default_college_end_date(start)?,
    };

    let db = &state.db;
    let mut tx = db.pool.begin().await?;
    let child = db
        .query(
            "INSERT INTO children (owner_id, first_name, college_start_date, college_end_date) \
             VALUES ($1, $2, $3::date, $4::date) RETURNING CAST(id AS BIGINT)",
        )
        .bind(user.id)
        .bind(first_name)
        .bind(start.to_string())
        .bind(end.to_string())
        .fetch_one(&mut *tx)
        .await?;
    let child_id: i64 = sqlx::Row::try_get(&child, 0)?;
    db.query(
        "INSERT INTO college_accounts (child_id, initial_balance, expected_annual_return_rate) \
         VALUES ($1, $2::numeric, $3::numeric)",
    )
    .bind(child_id)
    .bind(money(balance).to_string())
    .bind(scaled(rate, 5).to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(owned_child(&state, &user, child_id).await?)))
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(child_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Child>> {
    let child_id = id_param("path", "child_id", Some(&child_id))?;
    let mut form = Form::parse(&headers, &body)?;
    let first_name = form.optional("first_name", extract::length(1, 100));
    let start = form.optional("college_start_date", extract::date);
    let end = form.optional("college_end_date", extract::date);
    let balance = form.optional("initial_balance", extract::amount(Bound::Any));
    let rate = form.optional("expected_annual_return_rate", extract::rate);
    form.finish()?;

    let child = owned_child(&state, &user, child_id).await?;
    let start = start.unwrap_or(child.college_start_date);
    // Sending `null` asks for the default end date to be recalculated.
    let end = if form.is_null("college_end_date") {
        default_college_end_date(start)?
    } else {
        end.unwrap_or(child.college_end_date)
    };

    let db = &state.db;
    let mut tx = db.pool.begin().await?;
    db.query(
        "UPDATE children SET first_name = $1, college_start_date = $2::date, college_end_date = $3::date, \
         updated_at = CURRENT_TIMESTAMP WHERE id = $4",
    )
    .bind(first_name.unwrap_or(child.first_name))
    .bind(start.to_string())
    .bind(end.to_string())
    .bind(child_id)
    .execute(&mut *tx)
    .await?;
    if balance.is_some() || rate.is_some() {
        db.query(
            "UPDATE college_accounts SET initial_balance = $1::numeric, expected_annual_return_rate = $2::numeric, \
             updated_at = CURRENT_TIMESTAMP WHERE id = $3",
        )
        .bind(money(balance.unwrap_or(child.account.initial_balance)).to_string())
        .bind(scaled(rate.unwrap_or(child.account.expected_annual_return_rate), 5).to_string())
        .bind(child.account.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(owned_child(&state, &user, child_id).await?))
}

pub async fn delete(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(child_id): Path<String>,
) -> ApiResult<StatusCode> {
    let child_id = id_param("path", "child_id", Some(&child_id))?;
    owned_child(&state, &user, child_id).await?;
    let mut tx = state.db.pool.begin().await?;
    delete_child_records(&mut tx, &state.db, child_id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
