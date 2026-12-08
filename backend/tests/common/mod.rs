//! An application on an in-memory SQLite database, driven through its HTTP interface.
#![allow(dead_code)]

use std::collections::HashMap;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use college_planner::api::{AppState, router};
use college_planner::config::Settings;
use college_planner::db::Db;
use college_planner::services::auth::bootstrap_admin;
use serde_json::{Value, json};
use tower::ServiceExt;

pub struct App {
    router: Router,
    pub db: Db,
    token: Option<String>,
}

pub struct Reply {
    pub status: StatusCode,
    pub body: Value,
}

impl App {
    pub async fn start() -> App {
        // TEST_DATABASE_URL points the same tests at an empty PostgreSQL database.
        let url = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite:///:memory:".into());
        let env = HashMap::from([
            ("DATABASE_URL".to_string(), url),
            (
                "APP_SECRET_KEY".to_string(),
                "test-secret-change-me-for-local-use-only".to_string(),
            ),
        ]);
        let settings = Settings::from_sources(&env, &[]).unwrap();
        let db = Db::connect(&settings.database_url).await.unwrap();
        db.migrate().await.unwrap();
        bootstrap_admin(&db, &settings).await.unwrap();
        let router = router(AppState::new(db.clone(), settings).unwrap(), None);
        App {
            router,
            db,
            token: None,
        }
    }

    /// Start the app and sign in as a new user. Addresses are unique so tests can share a database.
    pub async fn signed_in() -> App {
        let mut app = App::start().await;
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        app.register(&email).await;
        app.login(&email, "ChangeM3!Now").await;
        app
    }

    pub async fn register(&mut self, email: &str) {
        let body = json!({"email": email, "first_name": "New", "last_name": "User", "password": "ChangeM3!Now"});
        assert_eq!(self.post("/api/auth/register", body).await.status, 201);
    }

    pub async fn login(&mut self, email: &str, password: &str) -> Reply {
        let reply = self
            .post("/api/auth/login", json!({"email": email, "password": password}))
            .await;
        if let Some(token) = reply.body["access_token"].as_str() {
            self.token = Some(token.to_string());
        }
        reply
    }

    pub async fn send(&self, method: &str, path: &str, body: Option<Value>) -> Reply {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = &self.token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(value) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        let response = self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    pub async fn get(&self, path: &str) -> Reply {
        self.send("GET", path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Reply {
        self.send("POST", path, Some(body)).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Reply {
        self.send("PATCH", path, Some(body)).await
    }

    /// Create a child and return `(child_id, account_id)`.
    pub async fn child(&self, balance: &str, rate: &str) -> (i64, i64) {
        let body = json!({"first_name": "Avery", "college_start_date": "2030-08-01",
                          "initial_balance": balance, "expected_annual_return_rate": rate});
        let reply = self.post("/api/children", body).await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        (
            reply.body["id"].as_i64().unwrap(),
            reply.body["account"]["id"].as_i64().unwrap(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn schedule(
        &self,
        kind: &str,
        account: i64,
        start: &str,
        end: &str,
        amount: &str,
        description: &str,
        frequency: &str,
        recurrence: Value,
    ) -> i64 {
        let body = json!({"account_id": account, "start_date": start, "end_date": end, "amount": amount,
                          "description": description, "frequency": frequency, "recurrence": recurrence});
        let reply = self.post(&format!("/api/schedules/{kind}"), body).await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        reply.body["id"].as_i64().unwrap()
    }

    pub async fn registry(&self, account: i64, start: &str, end: &str, extra: &str) -> Value {
        let reply = self
            .get(&format!(
                "/api/registry/{account}?start_date={start}&end_date={end}{extra}"
            ))
            .await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.body
    }
}

pub fn column(rows: &Value, key: &str) -> Vec<String> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row[key].as_str().map_or_else(|| row[key].to_string(), str::to_string))
        .collect()
}
