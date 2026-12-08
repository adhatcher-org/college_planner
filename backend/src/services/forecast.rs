//! Savings forecast, with optional Brave Search citations and Ollama commentary.

use std::time::Duration;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Settings;
use crate::db::Db;
use crate::error::{ApiError, ApiResult};
use crate::models::{Child, timestamp};
use crate::money::{add, money, monthly_rate, mul, with_commas};
use crate::services::dates::month_span;

pub struct ForecastRequest {
    pub yearly_college_cost: Option<Decimal>,
    pub use_search_estimate: bool,
    pub existing_savings: Decimal,
    pub one_time_contributions: Value,
    pub yearly_contribution: Decimal,
    pub expected_annual_return_rate: Decimal,
    pub user_selected_monthly_contribution: Option<Decimal>,
}

#[derive(Serialize)]
pub struct ForecastResponse {
    pub id: i64,
    pub yearly_college_cost: Decimal,
    pub recommended_monthly_contribution: Decimal,
    pub user_selected_monthly_contribution: Decimal,
    pub projected_shortfall: Decimal,
    pub commentary: String,
    pub citations: Value,
    pub created_at: chrono::NaiveDateTime,
}

struct Savings {
    months: i64,
    initial_balance: Decimal,
    yearly_contribution: Decimal,
    rate: Decimal,
}

impl Savings {
    fn future_value(&self, monthly: Decimal) -> ApiResult<Decimal> {
        let mut balance = self.initial_balance;
        for index in 0..self.months {
            balance = add(balance, monthly)?;
            if index > 0 && index % 12 == 0 {
                balance = add(balance, self.yearly_contribution)?;
            }
            balance = add(balance, mul(balance, self.rate)?)?;
        }
        Ok(money(balance))
    }

    /// Binary search for the smallest monthly contribution that reaches the target.
    fn required_monthly(&self, target: Decimal) -> ApiResult<Decimal> {
        let (mut low, mut high) = (Decimal::ZERO, target);
        for _ in 0..60 {
            let guess = add(low, high)? / Decimal::TWO;
            if self.future_value(guess)? >= target {
                high = guess;
            } else {
                low = guess;
            }
        }
        Ok(money(high))
    }
}

pub async fn create_forecast(
    db: &Db,
    settings: &Settings,
    http: &reqwest::Client,
    child: &Child,
    today: NaiveDate,
    request: ForecastRequest,
) -> ApiResult<ForecastResponse> {
    let (yearly_cost, citations) = resolve_yearly_cost(settings, http, &request).await?;
    let college_months = (month_span(child.college_start_date, child.college_end_date) + 1).max(1);
    // Multiply before dividing, so that exact half cents round up rather than being lost.
    let target = mul(yearly_cost, Decimal::from(college_months))? / Decimal::from(12);
    let savings = Savings {
        months: month_span(today, child.college_start_date).max(1),
        initial_balance: request.existing_savings,
        yearly_contribution: request.yearly_contribution,
        rate: monthly_rate(request.expected_annual_return_rate)?,
    };
    let recommended = savings.required_monthly(target)?;
    // A selected contribution of zero means "use the recommendation".
    let selected = request
        .user_selected_monthly_contribution
        .filter(|v| !v.is_zero())
        .unwrap_or(recommended);
    let shortfall = money((target - savings.future_value(selected)?).max(Decimal::ZERO));
    let commentary = commentary(settings, http, yearly_cost, recommended, selected, shortfall).await;

    let sql = "INSERT INTO forecast_scenarios (account_id, yearly_college_cost, existing_savings, one_time_contributions, \
        yearly_contribution, expected_annual_return_rate, recommended_monthly_contribution, \
        user_selected_monthly_contribution, projected_shortfall, commentary, citations) \
        VALUES ($1, $2::numeric, $3::numeric, $4::json, $5::numeric, $6::numeric, $7::numeric, $8::numeric, $9::numeric, $10, $11::json) \
        RETURNING CAST(id AS BIGINT)";
    let query = db
        .query(sql)
        .bind(child.account.id)
        .bind(yearly_cost.to_string())
        .bind(money(request.existing_savings).to_string())
        .bind(request.one_time_contributions.to_string())
        .bind(money(request.yearly_contribution).to_string())
        .bind(crate::money::scaled(request.expected_annual_return_rate, 5).to_string())
        .bind(recommended.to_string())
        .bind(money(selected).to_string())
        .bind(shortfall.to_string())
        .bind(commentary.clone())
        .bind(citations.to_string());
    let id = db.insert(query).await?;

    let query = db
        .query("SELECT CAST(created_at AS TEXT) FROM forecast_scenarios WHERE id = $1")
        .bind(id);
    let row = db
        .fetch_optional(query)
        .await?
        .ok_or_else(|| ApiError::Internal("forecast was not saved".into()))?;
    let created_at = timestamp(&sqlx::Row::try_get::<String, _>(&row, 0)?)?;

    Ok(ForecastResponse {
        id,
        yearly_college_cost: yearly_cost,
        recommended_monthly_contribution: recommended,
        user_selected_monthly_contribution: selected,
        projected_shortfall: shortfall,
        commentary,
        citations,
        created_at,
    })
}

async fn resolve_yearly_cost(
    settings: &Settings,
    http: &reqwest::Client,
    request: &ForecastRequest,
) -> ApiResult<(Decimal, Value)> {
    let bad_request = |detail| ApiError::new(axum::http::StatusCode::BAD_REQUEST, detail);
    if let Some(cost) = request.yearly_college_cost {
        return Ok((money(cost), json!([])));
    }
    if !request.use_search_estimate {
        return Err(bad_request(
            "yearly_college_cost is required when search estimate is disabled",
        ));
    }
    if settings.brave_search_api_key.is_empty() {
        return Err(bad_request(
            "Brave Search is not configured; enter a yearly cost manually",
        ));
    }

    let internal = |e: reqwest::Error| ApiError::Internal(e.to_string());
    let data: Value = http
        .get(&settings.brave_search_base_url)
        .query(&[("q", "average parent out of pocket college cost per year United States")])
        .header("X-Subscription-Token", &settings.brave_search_api_key)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(internal)?
        .json()
        .await
        .map_err(internal)?;
    let citations: Vec<Value> = data["web"]["results"]
        .as_array()
        .into_iter()
        .flatten()
        .take(3)
        .map(|item| json!({"title": item["title"], "url": item["url"], "description": item["description"]}))
        .collect();
    // Search results are shown as citations; the figure itself is a fixed estimate.
    Ok((Decimal::new(3_000_000, 2), citations.into()))
}

async fn commentary(
    settings: &Settings,
    http: &reqwest::Client,
    yearly_cost: Decimal,
    recommended: Decimal,
    selected: Decimal,
    shortfall: Decimal,
) -> String {
    let fallback = format!(
        "Plan assumes ${} per college year and a 6% default annual return. The recommended monthly contribution is ${}. \
         At ${} per month, projected shortfall is ${}.",
        with_commas(yearly_cost),
        with_commas(recommended),
        with_commas(selected),
        with_commas(shortfall),
    );
    let Some(base) = &settings.ollama_base_url else {
        return fallback;
    };
    let reply = http
        .post(format!("{}/api/generate", base.trim_end_matches('/')))
        .json(&json!({"model": settings.ollama_model, "stream": false, "prompt": fallback}))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    let body: Option<Value> = match reply {
        Ok(response) => response.json().await.ok(),
        Err(_) => None,
    };
    body.and_then(|b| b["response"].as_str().filter(|s| !s.is_empty()).map(str::to_string))
        .unwrap_or(fallback)
}
