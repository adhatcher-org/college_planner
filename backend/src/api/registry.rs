use std::collections::HashMap;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::NaiveDate;
use serde_json::{Value, json};

use super::{AppState, CurrentUser, owned_account};
use crate::error::{ApiError, ApiResult};
use crate::extract::{self, Bound, Form, id_param, parse_date};
use crate::models::{ADJUSTMENT_COLUMNS, BalanceAdjustment, INCOME_COLUMNS, IncomeOverride};
use crate::money::money;
use crate::services::registry::{RegistryParams, RegistryResponse, project_registry};

fn account_param(value: &str) -> ApiResult<i64> {
    id_param("path", "account_id", Some(value))
}

fn date_param(params: &HashMap<String, String>, name: &str) -> ApiResult<Option<NaiveDate>> {
    params
        .get(name)
        .map(|value| {
            parse_date(value).ok_or_else(|| {
                ApiError::invalid(
                    &["query", name],
                    "date_from_datetime_parsing",
                    "Input should be a valid date in YYYY-MM-DD format",
                )
            })
        })
        .transpose()
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(account_id): Path<String>,
    Query(mut params): Query<HashMap<String, String>>,
) -> ApiResult<Json<RegistryResponse>> {
    let account_id = account_param(&account_id)?;
    let missing: Vec<_> = ["start_date", "end_date"]
        .into_iter()
        .filter(|name| !params.contains_key(*name))
        .map(|name| json!({"type": "missing", "loc": ["query", name], "msg": "Field required"}))
        .collect();
    if !missing.is_empty() {
        return Err(ApiError::Validation(missing));
    }
    let required = |name: &str| {
        date_param(&params, name)?.ok_or_else(|| ApiError::invalid(&["query", name], "missing", "Field required"))
    };
    let range_start = required("start_date")?;
    let range_end = required("end_date")?;
    let display_start_date = date_param(&params, "display_start_date")?;

    let child = owned_account(&state.db, &user, account_id).await?;
    let params = RegistryParams {
        range_start,
        range_end,
        display_start_date,
        description: params.remove("description"),
        row_type: params.remove("row_type"),
        grouping: params.remove("grouping").unwrap_or_else(|| "none".into()),
        sort: params.remove("sort").unwrap_or_else(|| "date_asc".into()),
    };
    Ok(Json(project_registry(&state.db, &child.account, &params).await?))
}

async fn find_adjustment(state: &AppState, account_id: i64, id: i64) -> ApiResult<BalanceAdjustment> {
    let sql = format!("SELECT {ADJUSTMENT_COLUMNS} FROM balance_adjustments WHERE id = $1 AND account_id = $2");
    let row = state
        .db
        .fetch_optional(state.db.query(sql).bind(id).bind(account_id))
        .await?;
    let row = row.ok_or_else(|| ApiError::not_found("Balance adjustment not found"))?;
    Ok(BalanceAdjustment::from_row(&row)?)
}

pub async fn list_adjustments(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(account_id): Path<String>,
) -> ApiResult<Json<Vec<BalanceAdjustment>>> {
    let account_id = account_param(&account_id)?;
    owned_account(&state.db, &user, account_id).await?;
    let sql = format!(
        "SELECT {ADJUSTMENT_COLUMNS} FROM balance_adjustments WHERE account_id = $1 ORDER BY adjustment_date, id"
    );
    let rows = state.db.fetch_all(state.db.query(sql).bind(account_id)).await?;
    Ok(Json(
        rows.iter().map(BalanceAdjustment::from_row).collect::<Result<_, _>>()?,
    ))
}

pub async fn create_adjustment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(account_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<BalanceAdjustment>)> {
    let account_id = account_param(&account_id)?;
    let mut form = Form::parse(&headers, &body)?;
    let date = form.required("adjustment_date", extract::date);
    let balance = form.required("balance", extract::amount(Bound::NotNegative));
    let description = form.defaulted(
        "description",
        "Actual balance adjustment".into(),
        extract::length(1, 255),
    );
    let (Some(date), Some(balance), Some(description)) = (date, balance, description) else {
        return Err(form.error());
    };

    owned_account(&state.db, &user, account_id).await?;
    let sql = "INSERT INTO balance_adjustments (account_id, adjustment_date, balance, description) \
               VALUES ($1, $2::date, $3::numeric, $4) RETURNING CAST(id AS BIGINT)";
    let query = state
        .db
        .query(sql)
        .bind(account_id)
        .bind(date.to_string())
        .bind(money(balance).to_string())
        .bind(description);
    let id = state.db.insert(query).await?;
    Ok((
        StatusCode::CREATED,
        Json(find_adjustment(&state, account_id, id).await?),
    ))
}

pub async fn update_adjustment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((account_id, adjustment_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<BalanceAdjustment>> {
    let account_id = account_param(&account_id)?;
    let id = id_param("path", "adjustment_id", Some(&adjustment_id))?;
    let mut form = Form::parse(&headers, &body)?;
    let date = form.optional("adjustment_date", extract::date);
    let balance = form.optional("balance", extract::amount(Bound::NotNegative));
    let description = form.optional("description", extract::length(1, 255));
    form.finish()?;

    owned_account(&state.db, &user, account_id).await?;
    let current = find_adjustment(&state, account_id, id).await?;
    let sql = "UPDATE balance_adjustments SET adjustment_date = $1::date, balance = $2::numeric, description = $3, \
               updated_at = CURRENT_TIMESTAMP WHERE id = $4";
    let query = state
        .db
        .query(sql)
        .bind(date.unwrap_or(current.adjustment_date).to_string())
        .bind(money(balance.unwrap_or(current.balance)).to_string())
        .bind(description.unwrap_or(current.description))
        .bind(id);
    state.db.execute(query).await?;
    Ok(Json(find_adjustment(&state, account_id, id).await?))
}

pub async fn delete_adjustment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((account_id, adjustment_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let account_id = account_param(&account_id)?;
    let id = id_param("path", "adjustment_id", Some(&adjustment_id))?;
    owned_account(&state.db, &user, account_id).await?;
    find_adjustment(&state, account_id, id).await?;
    state
        .db
        .execute(state.db.query("DELETE FROM balance_adjustments WHERE id = $1").bind(id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_opening_balance(state: &AppState, account_id: i64, balance: rust_decimal::Decimal) -> ApiResult<()> {
    let sql = "UPDATE college_accounts SET initial_balance = $1::numeric, updated_at = CURRENT_TIMESTAMP WHERE id = $2";
    state
        .db
        .execute(state.db.query(sql).bind(money(balance).to_string()).bind(account_id))
        .await?;
    Ok(())
}

pub async fn update_opening_balance(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(account_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let account_id = account_param(&account_id)?;
    let mut form = Form::parse(&headers, &body)?;
    let Some(balance) = form.required("initial_balance", extract::amount(Bound::NotNegative)) else {
        return Err(form.error());
    };
    owned_account(&state.db, &user, account_id).await?;
    set_opening_balance(&state, account_id, balance).await?;
    Ok(Json(json!({"status": "updated"})))
}

pub async fn clear_opening_balance(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(account_id): Path<String>,
) -> ApiResult<StatusCode> {
    let account_id = account_param(&account_id)?;
    owned_account(&state.db, &user, account_id).await?;
    set_opening_balance(&state, account_id, rust_decimal::Decimal::ZERO).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn upsert_income_override(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(account_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<IncomeOverride>)> {
    let account_id = account_param(&account_id)?;
    let mut form = Form::parse(&headers, &body)?;
    let date = form.required("income_date", extract::date);
    let amount = form.required("amount", extract::amount(Bound::NotNegative));
    let description = form.defaulted(
        "description",
        "Projected investment income".into(),
        extract::length(1, 255),
    );
    let is_deleted = form.defaulted("is_deleted", false, extract::boolean);
    let (Some(date), Some(amount), Some(description), Some(is_deleted)) = (date, amount, description, is_deleted)
    else {
        return Err(form.error());
    };

    let db = &state.db;
    owned_account(db, &user, account_id).await?;
    let find =
        "SELECT CAST(id AS BIGINT) FROM investment_income_overrides WHERE account_id = $1 AND income_date = $2::date";
    let existing: Option<i64> = db
        .fetch_optional(db.query(find).bind(account_id).bind(date.to_string()))
        .await?
        .map(|row| sqlx::Row::try_get(&row, 0))
        .transpose()?;
    let id = match existing {
        Some(id) => {
            let sql = "UPDATE investment_income_overrides SET amount = $1::numeric, description = $2, is_deleted = $3, \
                       updated_at = CURRENT_TIMESTAMP WHERE id = $4";
            let query = db
                .query(sql)
                .bind(money(amount).to_string())
                .bind(description)
                .bind(is_deleted)
                .bind(id);
            db.execute(query).await?;
            id
        }
        None => {
            let sql = "INSERT INTO investment_income_overrides (account_id, income_date, amount, description, is_deleted) \
                       VALUES ($1, $2::date, $3::numeric, $4, $5) RETURNING CAST(id AS BIGINT)";
            let query = db
                .query(sql)
                .bind(account_id)
                .bind(date.to_string())
                .bind(money(amount).to_string())
                .bind(description)
                .bind(is_deleted);
            db.insert(query).await?
        }
    };

    let sql = format!("SELECT {INCOME_COLUMNS} FROM investment_income_overrides WHERE id = $1");
    let row = db.fetch_optional(db.query(sql).bind(id)).await?;
    let row = row.ok_or_else(|| ApiError::Internal("override was not saved".into()))?;
    Ok((StatusCode::CREATED, Json(IncomeOverride::from_row(&row)?)))
}
