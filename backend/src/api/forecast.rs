use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use rust_decimal::Decimal;
use serde_json::json;

use super::{AppState, CurrentUser, owned_account};
use crate::error::ApiResult;
use crate::extract::{self, Bound, Form};
use crate::services::forecast::{ForecastRequest, ForecastResponse, create_forecast};

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<ForecastResponse>> {
    let mut form = Form::parse(&headers, &body)?;
    let account_id = form.required("account_id", extract::integer);
    let yearly_college_cost = form.optional("yearly_college_cost", extract::amount(Bound::Positive));
    let use_search = form.defaulted("use_search_estimate", false, extract::boolean);
    // Validated for compatibility; the value is not used or stored.
    form.optional("transient_income", extract::amount(Bound::Positive));
    let savings = form.defaulted("existing_savings", Decimal::ZERO, extract::amount(Bound::Any));
    let one_time = form.defaulted("one_time_contributions", json!([]), extract::object_list);
    let yearly = form.defaulted("yearly_contribution", Decimal::ZERO, extract::amount(Bound::Any));
    let rate = form.defaulted("expected_annual_return_rate", Decimal::new(6, 2), extract::rate);
    let selected = form.optional(
        "user_selected_monthly_contribution",
        extract::amount(Bound::NotNegative),
    );
    let (Some(account_id), Some(use_search), Some(savings), Some(one_time), Some(yearly), Some(rate)) =
        (account_id, use_search, savings, one_time, yearly, rate)
    else {
        return Err(form.error());
    };
    form.finish()?;

    let child = owned_account(&state.db, &user, account_id).await?;
    let request = ForecastRequest {
        yearly_college_cost,
        use_search_estimate: use_search,
        existing_savings: savings,
        one_time_contributions: one_time,
        yearly_contribution: yearly,
        expected_annual_return_rate: rate,
        user_selected_monthly_contribution: selected,
    };
    let today = chrono::Local::now().date_naive();
    Ok(Json(
        create_forecast(&state.db, &state.settings, &state.http, &child, today, request).await?,
    ))
}
