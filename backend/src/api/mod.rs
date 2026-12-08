//! HTTP routing, authentication and the request middleware.

mod auth;
mod children;
mod forecast;
mod registry;
mod schedules;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use prometheus::{Encoder, HistogramOpts, HistogramVec, IntCounterVec, Opts, Registry, TextEncoder};
use serde_json::json;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};
use tower_http::services::ServeDir;

use crate::config::Settings;
use crate::db::Db;
use crate::error::{ApiError, ApiResult};
use crate::logging;
use crate::models::{CHILD_COLUMNS, Child, User};
use crate::security::decode_access_token;
use crate::services::auth::find_by_id;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub settings: Arc<Settings>,
    pub http: reqwest::Client,
    metrics: Arc<Metrics>,
}

struct Metrics {
    registry: Registry,
    requests: IntCounterVec,
    latency: HistogramVec,
}

impl Metrics {
    fn new() -> prometheus::Result<Self> {
        let registry = Registry::new();
        let requests = IntCounterVec::new(
            Opts::new("http_requests_total", "HTTP requests"),
            &["method", "path", "status"],
        )?;
        let buckets = vec![
            0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
        ];
        let opts = HistogramOpts::new("http_request_duration_seconds", "HTTP request latency").buckets(buckets);
        let latency = HistogramVec::new(opts, &["method", "path"])?;
        registry.register(Box::new(requests.clone()))?;
        registry.register(Box::new(latency.clone()))?;
        #[cfg(target_os = "linux")]
        registry.register(Box::new(prometheus::process_collector::ProcessCollector::for_self()))?;
        Ok(Self {
            registry,
            requests,
            latency,
        })
    }
}

impl AppState {
    pub fn new(db: Db, settings: Settings) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let metrics = Metrics::new().map_err(|e| e.to_string())?;
        Ok(Self {
            db,
            settings: Arc::new(settings),
            http,
            metrics: Arc::new(metrics),
        })
    }
}

/// The signed-in user, taken from the bearer token.
pub struct CurrentUser(pub User);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, token)| token.trim())
            .ok_or(ApiError::NotAuthenticated)?;
        let user_id: i64 = decode_access_token(&state.settings.app_secret_key, token)
            .and_then(|sub| sub.parse().ok())
            .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Invalid authentication credentials"))?;
        find_by_id(&state.db, user_id)
            .await?
            .map(CurrentUser)
            .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "User not found"))
    }
}

/// The child whose college account this is, only if the user owns it.
async fn owned_account(db: &Db, user: &User, account_id: i64) -> ApiResult<Child> {
    let sql = format!(
        "SELECT {CHILD_COLUMNS} FROM children c JOIN college_accounts a ON a.child_id = c.id \
         WHERE a.id = $1 AND c.owner_id = $2"
    );
    let row = db.fetch_optional(db.query(sql).bind(account_id).bind(user.id)).await?;
    let row = row.ok_or_else(|| ApiError::not_found("Account not found"))?;
    Ok(Child::from_row(&row)?)
}

/// Delete an account's records, children before parents, as the database has no cascade rules.
async fn delete_child_records(tx: &mut sqlx::Transaction<'_, sqlx::Any>, db: &Db, child_id: i64) -> ApiResult<()> {
    for table in [
        "deposit_schedules",
        "expense_schedules",
        "forecast_scenarios",
        "balance_adjustments",
        "schedule_occurrence_overrides",
        "investment_income_overrides",
    ] {
        let sql =
            format!("DELETE FROM {table} WHERE account_id IN (SELECT id FROM college_accounts WHERE child_id = $1)");
        db.query(sql).bind(child_id).execute(&mut **tx).await?;
    }
    db.query("DELETE FROM college_accounts WHERE child_id = $1")
        .bind(child_id)
        .execute(&mut **tx)
        .await?;
    db.query("DELETE FROM children WHERE id = $1")
        .bind(child_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({"status": "ok"}))
}

async fn metrics(State(state): State<AppState>) -> ApiResult<Response> {
    let encoder = TextEncoder::new();
    let mut body = Vec::new();
    encoder
        .encode(&state.metrics.registry.gather(), &mut body)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(([(header::CONTENT_TYPE, encoder.format_type().to_string())], body).into_response())
}

async fn not_found() -> ApiError {
    ApiError::not_found("Not Found")
}

async fn method_not_allowed() -> ApiError {
    ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed")
}

async fn request_logging(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let header_name = HeaderName::from_static("x-request-id");
    let request_id = request
        .headers()
        .get(&header_name)
        .and_then(|v| v.to_str().ok())
        .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string);
    let method = request.method().to_string();
    let path = request.uri().path().to_string();
    let start = Instant::now();

    let mut response = next.run(request).await;

    let duration_ms = (start.elapsed().as_secs_f64() * 100_000.0).round() / 100.0;
    let status = response.status().as_u16();
    state
        .metrics
        .requests
        .with_label_values(&[method.as_str(), path.as_str(), &status.to_string()])
        .inc();
    state
        .metrics
        .latency
        .with_label_values(&[method.as_str(), path.as_str()])
        .observe(duration_ms / 1000.0);
    logging::log(
        "INFO",
        "college_planner",
        "request complete",
        &[
            ("request_id", request_id.clone().into()),
            ("method", method.into()),
            ("path", path.into()),
            ("status_code", status.into()),
            ("duration_ms", duration_ms.into()),
        ],
    );
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response.headers_mut().insert(header_name, value);
    }
    response
}

fn cors(origins: &[String]) -> CorsLayer {
    let allow = if origins.iter().any(|o| o == "*") {
        AllowOrigin::mirror_request()
    } else {
        AllowOrigin::list(origins.iter().filter_map(|o| HeaderValue::from_str(o).ok()))
    };
    CorsLayer::new()
        .allow_origin(allow)
        .allow_credentials(true)
        .allow_methods(AllowMethods::mirror_request())
        .allow_headers(AllowHeaders::mirror_request())
}

/// Build the application. `static_dir` holds the built frontend and is skipped when absent.
pub fn router(state: AppState, static_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/me", get(auth::me).patch(auth::update_me).delete(auth::delete_me))
        .route("/auth/change-password", post(auth::change_password))
        .route("/auth/force-password-reset", post(auth::change_password))
        .route("/auth/password-reset/request", post(auth::request_password_reset))
        .route("/auth/password-reset/confirm", post(auth::confirm_password_reset))
        .route("/children", get(children::list).post(children::create))
        .route("/children/{child_id}", patch(children::update).delete(children::delete))
        .route(
            "/schedules/deposits",
            get(schedules::list_deposits).post(schedules::create_deposit),
        )
        .route(
            "/schedules/deposits/{schedule_id}",
            patch(schedules::update_deposit).delete(schedules::delete_deposit),
        )
        .route(
            "/schedules/expenses",
            get(schedules::list_expenses).post(schedules::create_expense),
        )
        .route(
            "/schedules/expenses/{schedule_id}",
            patch(schedules::update_expense).delete(schedules::delete_expense),
        )
        .route(
            "/schedules/occurrence-overrides",
            post(schedules::upsert_occurrence_override),
        )
        .route("/registry/{account_id}", get(registry::show))
        .route(
            "/registry/{account_id}/balance-adjustments",
            get(registry::list_adjustments).post(registry::create_adjustment),
        )
        .route(
            "/registry/{account_id}/balance-adjustments/{adjustment_id}",
            patch(registry::update_adjustment).delete(registry::delete_adjustment),
        )
        .route(
            "/registry/{account_id}/opening-balance",
            patch(registry::update_opening_balance).delete(registry::clear_opening_balance),
        )
        .route(
            "/registry/{account_id}/investment-income-overrides",
            post(registry::upsert_income_override),
        )
        .route("/forecast", post(forecast::create))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed);

    let mut app = Router::new()
        .nest("/api", api)
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .method_not_allowed_fallback(method_not_allowed);
    app = match static_dir.filter(|dir| dir.is_dir()) {
        Some(dir) => app.fallback_service(ServeDir::new(dir)),
        None => app.fallback(not_found),
    };

    app.layer(CatchPanicLayer::new())
        .layer(cors(&state.settings.cors_allowed_origins))
        .layer(middleware::from_fn_with_state(state.clone(), request_logging))
        .with_state(state)
}
