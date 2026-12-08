use std::collections::HashMap;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde_json::json;

use super::{AppState, CurrentUser, owned_account};
use crate::error::{ApiError, ApiResult};
use crate::extract::{self, Bound, Form, id_param};
use crate::models::{
    Frequency, OCCURRENCE_COLUMNS, OccurrenceOverride, SCHEDULE_COLUMNS, Schedule, ScheduleKind, User,
};
use crate::money::money;

type Params = Query<HashMap<String, String>>;
type Created = ApiResult<(StatusCode, Json<Schedule>)>;

/// Look up a schedule and check that the user owns its account.
async fn owned_schedule(state: &AppState, user: &User, kind: ScheduleKind, id: i64) -> ApiResult<Schedule> {
    let sql = format!("SELECT {SCHEDULE_COLUMNS} FROM {} WHERE id = $1", kind.table());
    let row = state.db.fetch_optional(state.db.query(sql).bind(id)).await?;
    let schedule = Schedule::from_row(&row.ok_or_else(|| ApiError::not_found("Schedule not found"))?)?;
    owned_account(&state.db, user, schedule.account_id).await?;
    Ok(schedule)
}

async fn list(
    state: AppState,
    user: User,
    params: HashMap<String, String>,
    kind: ScheduleKind,
) -> ApiResult<Json<Vec<Schedule>>> {
    let account_id = id_param("query", "account_id", params.get("account_id").map(String::as_str))?;
    owned_account(&state.db, &user, account_id).await?;
    let sql = format!(
        "SELECT {SCHEDULE_COLUMNS} FROM {} WHERE account_id = $1 ORDER BY id",
        kind.table()
    );
    let rows = state.db.fetch_all(state.db.query(sql).bind(account_id)).await?;
    Ok(Json(rows.iter().map(Schedule::from_row).collect::<Result<_, _>>()?))
}

async fn create(state: AppState, user: User, headers: HeaderMap, body: Bytes, kind: ScheduleKind) -> Created {
    let mut form = Form::parse(&headers, &body)?;
    let account_id = form.required("account_id", extract::integer);
    let start = form.required("start_date", extract::date);
    let end = form.required("end_date", extract::date);
    let amount = form.required("amount", extract::amount(Bound::Positive));
    let description = form.required("description", extract::length(1, 255));
    let frequency = form.required("frequency", extract::frequency);
    let recurrence = form.defaulted("recurrence", json!({}), extract::object);
    let (Some(account_id), Some(start), Some(end), Some(amount), Some(description), Some(frequency), Some(recurrence)) =
        (account_id, start, end, amount, description, frequency, recurrence)
    else {
        return Err(form.error());
    };

    owned_account(&state.db, &user, account_id).await?;
    let end = if frequency == Frequency::OneTime { start } else { end };
    let sql = format!(
        "INSERT INTO {} (account_id, start_date, end_date, amount, description, frequency, recurrence) \
         VALUES ($1, $2::date, $3::date, $4::numeric, $5, $6::schedulefrequency, $7::json) RETURNING CAST(id AS BIGINT)",
        kind.table()
    );
    let query = state
        .db
        .query(sql)
        .bind(account_id)
        .bind(start.to_string())
        .bind(end.to_string())
        .bind(money(amount).to_string())
        .bind(description)
        .bind(frequency.stored())
        .bind(recurrence.to_string());
    let id = state.db.insert(query).await?;
    Ok((
        StatusCode::CREATED,
        Json(owned_schedule(&state, &user, kind, id).await?),
    ))
}

async fn update(
    state: AppState,
    user: User,
    id: String,
    headers: HeaderMap,
    body: Bytes,
    kind: ScheduleKind,
) -> ApiResult<Json<Schedule>> {
    let id = id_param("path", "schedule_id", Some(&id))?;
    let mut form = Form::parse(&headers, &body)?;
    let start = form.optional("start_date", extract::date);
    let end = form.optional("end_date", extract::date);
    let amount = form.optional("amount", extract::amount(Bound::Positive));
    let description = form.optional("description", extract::length(1, 255));
    let frequency = form.optional("frequency", extract::frequency);
    let recurrence = form.optional("recurrence", extract::object);
    form.finish()?;

    let schedule = owned_schedule(&state, &user, kind, id).await?;
    let start = start.unwrap_or(schedule.start_date);
    let frequency = frequency.unwrap_or(schedule.frequency);
    let end = if frequency == Frequency::OneTime {
        start
    } else {
        end.unwrap_or(schedule.end_date)
    };
    let sql = format!(
        "UPDATE {} SET start_date = $1::date, end_date = $2::date, amount = $3::numeric, description = $4, \
         frequency = $5::schedulefrequency, recurrence = $6::json, updated_at = CURRENT_TIMESTAMP WHERE id = $7",
        kind.table()
    );
    let query = state
        .db
        .query(sql)
        .bind(start.to_string())
        .bind(end.to_string())
        .bind(money(amount.unwrap_or(schedule.amount)).to_string())
        .bind(description.unwrap_or(schedule.description))
        .bind(frequency.stored())
        .bind(recurrence.unwrap_or(schedule.recurrence).to_string())
        .bind(id);
    state.db.execute(query).await?;
    Ok(Json(owned_schedule(&state, &user, kind, id).await?))
}

async fn delete(state: AppState, user: User, id: String, kind: ScheduleKind) -> ApiResult<StatusCode> {
    let id = id_param("path", "schedule_id", Some(&id))?;
    owned_schedule(&state, &user, kind, id).await?;
    let sql = format!("DELETE FROM {} WHERE id = $1", kind.table());
    state.db.execute(state.db.query(sql).bind(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The deposit and expense routes differ only in which table they use.
macro_rules! schedule_routes {
    ($kind:expr, $list:ident, $create:ident, $update:ident, $delete:ident) => {
        pub async fn $list(
            State(state): State<AppState>,
            CurrentUser(user): CurrentUser,
            Query(params): Params,
        ) -> ApiResult<Json<Vec<Schedule>>> {
            list(state, user, params, $kind).await
        }

        pub async fn $create(
            State(state): State<AppState>,
            CurrentUser(user): CurrentUser,
            headers: HeaderMap,
            body: Bytes,
        ) -> Created {
            create(state, user, headers, body, $kind).await
        }

        pub async fn $update(
            State(state): State<AppState>,
            CurrentUser(user): CurrentUser,
            Path(id): Path<String>,
            headers: HeaderMap,
            body: Bytes,
        ) -> ApiResult<Json<Schedule>> {
            update(state, user, id, headers, body, $kind).await
        }

        pub async fn $delete(
            State(state): State<AppState>,
            CurrentUser(user): CurrentUser,
            Path(id): Path<String>,
        ) -> ApiResult<StatusCode> {
            delete(state, user, id, $kind).await
        }
    };
}

schedule_routes!(
    ScheduleKind::Deposit,
    list_deposits,
    create_deposit,
    update_deposit,
    delete_deposit
);
schedule_routes!(
    ScheduleKind::Expense,
    list_expenses,
    create_expense,
    update_expense,
    delete_expense
);

pub async fn upsert_occurrence_override(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<OccurrenceOverride>)> {
    let mut form = Form::parse(&headers, &body)?;
    let account_id = form.required("account_id", extract::integer);
    let kind = form.required("schedule_kind", extract::schedule_kind);
    let schedule_id = form.required("schedule_id", extract::integer);
    let original = form.required("original_date", extract::date);
    let moved = form.required("override_date", extract::date);
    let amount = form.required("amount", extract::amount(Bound::NotNegative));
    let description = form.optional("description", extract::length(0, 255));
    let is_deleted = form.defaulted("is_deleted", false, extract::boolean);
    let (Some(account_id), Some(kind), Some(schedule_id), Some(original), Some(moved), Some(amount), Some(is_deleted)) =
        (account_id, kind, schedule_id, original, moved, amount, is_deleted)
    else {
        return Err(form.error());
    };
    form.finish()?;

    let db = &state.db;
    owned_account(db, &user, account_id).await?;
    owned_schedule(&state, &user, kind, schedule_id).await?;

    let find = "SELECT CAST(id AS BIGINT) FROM schedule_occurrence_overrides \
                WHERE account_id = $1 AND schedule_kind = $2::schedulekind AND schedule_id = $3 AND original_date = $4::date";
    let query = db
        .query(find)
        .bind(account_id)
        .bind(kind.stored())
        .bind(schedule_id)
        .bind(original.to_string());
    let existing: Option<i64> = db
        .fetch_optional(query)
        .await?
        .map(|row| sqlx::Row::try_get(&row, 0))
        .transpose()?;

    let id = match existing {
        Some(id) => {
            let sql = "UPDATE schedule_occurrence_overrides SET override_date = $1::date, amount = $2::numeric, \
                       description = $3, is_deleted = $4, updated_at = CURRENT_TIMESTAMP WHERE id = $5";
            let query = db
                .query(sql)
                .bind(moved.to_string())
                .bind(money(amount).to_string())
                .bind(description)
                .bind(is_deleted)
                .bind(id);
            db.execute(query).await?;
            id
        }
        None => {
            let sql = "INSERT INTO schedule_occurrence_overrides \
                       (account_id, schedule_kind, schedule_id, original_date, override_date, amount, description, is_deleted) \
                       VALUES ($1, $2::schedulekind, $3, $4::date, $5::date, $6::numeric, $7, $8) RETURNING CAST(id AS BIGINT)";
            let query = db
                .query(sql)
                .bind(account_id)
                .bind(kind.stored())
                .bind(schedule_id)
                .bind(original.to_string())
                .bind(moved.to_string())
                .bind(money(amount).to_string())
                .bind(description)
                .bind(is_deleted);
            db.insert(query).await?
        }
    };

    let sql = format!("SELECT {OCCURRENCE_COLUMNS} FROM schedule_occurrence_overrides WHERE id = $1");
    let row = db.fetch_optional(db.query(sql).bind(id)).await?;
    let row = row.ok_or_else(|| ApiError::Internal("override was not saved".into()))?;
    Ok((StatusCode::CREATED, Json(OccurrenceOverride::from_row(&row)?)))
}
