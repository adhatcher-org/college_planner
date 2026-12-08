mod common;

use common::{App, column};
use serde_json::json;

#[tokio::test]
async fn register_login_create_child_and_registry() {
    let app = App::signed_in().await;
    let child = app
        .post(
            "/api/children",
            json!({"first_name": "Avery", "college_start_date": "2030-08-01", "initial_balance": "500.00"}),
        )
        .await;
    assert_eq!(child.status, 201);
    assert_eq!(child.body["college_end_date"], "2034-05-01");
    assert_eq!(child.body["account"]["initial_balance"], "500.00");
    assert_eq!(child.body["account"]["expected_annual_return_rate"], "0.06000");
    let account = child.body["account"]["id"].as_i64().unwrap();
    app.schedule(
        "deposits",
        account,
        "2026-01-01",
        "2026-03-31",
        "100.00",
        "Monthly contribution",
        "monthly",
        json!({}),
    )
    .await;

    let body = app
        .registry(account, "2026-01-01", "2026-03-31", "&display_start_date=2026-02-01")
        .await;
    let rows = body["rows"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r["date"].as_str().unwrap() >= "2026-02-01"));
    assert!(
        rows.iter()
            .all(|r| r["ledger_sequence"].is_i64() && r["amount"].is_string())
    );
}

#[tokio::test]
async fn admin_bootstrap_forces_password_reset() {
    let mut app = App::start().await;
    let reply = app.login("admin@example.com", "ChangeM3!").await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body["force_password_reset"], true);
}

#[tokio::test]
async fn account_profile_email_password_and_delete() {
    let mut app = App::start().await;
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let (first, second, renamed) = (
        format!("first-{tag}@example.com"),
        format!("second-{tag}@example.com"),
        format!("renamed-{tag}@example.com"),
    );
    app.register(&first).await;
    app.register(&second).await;
    app.login(&first, "ChangeM3!Now").await;

    let profile = app
        .patch("/api/auth/me", json!({"first_name": "Updated", "last_name": "Parent"}))
        .await;
    assert_eq!(profile.status, 200);
    assert_eq!(profile.body["first_name"], "Updated");
    assert_eq!(profile.body["last_name"], "Parent");

    assert_eq!(app.patch("/api/auth/me", json!({"email": renamed})).await.status, 400);
    let duplicate = json!({"email": second, "current_password": "ChangeM3!Now"});
    assert_eq!(app.patch("/api/auth/me", duplicate).await.status, 409);
    let change = app
        .patch(
            "/api/auth/me",
            json!({"email": renamed, "current_password": "ChangeM3!Now"}),
        )
        .await;
    assert_eq!(change.body["email"], renamed.as_str());

    let bad = json!({"current_password": "wrong-password", "new_password": "ChangeM3!Later"});
    assert_eq!(app.post("/api/auth/change-password", bad).await.status, 400);
    let good = json!({"current_password": "ChangeM3!Now", "new_password": "ChangeM3!Later"});
    assert_eq!(app.post("/api/auth/change-password", good).await.status, 200);
    assert_eq!(app.login(&renamed, "ChangeM3!Now").await.status, 401);
    assert_eq!(app.login(&renamed, "ChangeM3!Later").await.status, 200);

    // Every kind of dependent record, so the delete order is exercised.
    let (_, account) = app.child("100.00", "0.06").await;
    let deposit = app
        .schedule(
            "deposits",
            account,
            "2026-01-01",
            "2026-03-31",
            "10",
            "D",
            "monthly",
            json!({}),
        )
        .await;
    app.schedule(
        "expenses",
        account,
        "2026-01-01",
        "2026-03-31",
        "5",
        "E",
        "monthly",
        json!({}),
    )
    .await;
    let override_body = json!({"account_id": account, "schedule_kind": "deposit", "schedule_id": deposit,
                               "original_date": "2026-01-01", "override_date": "2026-01-02", "amount": "1"});
    assert_eq!(
        app.post("/api/schedules/occurrence-overrides", override_body)
            .await
            .status,
        201
    );
    let adjustment = json!({"adjustment_date": "2026-01-05", "balance": "50"});
    assert_eq!(
        app.post(&format!("/api/registry/{account}/balance-adjustments"), adjustment)
            .await
            .status,
        201
    );
    let income = json!({"income_date": "2026-01-31", "amount": "2"});
    assert_eq!(
        app.post(&format!("/api/registry/{account}/investment-income-overrides"), income)
            .await
            .status,
        201
    );
    let forecast = json!({"account_id": account, "yearly_college_cost": "1000"});
    assert_eq!(app.post("/api/forecast", forecast).await.status, 200);
    assert_eq!(
        app.post("/api/auth/password-reset/request", json!({"email": renamed}))
            .await
            .status,
        202
    );

    let wrong = json!({"current_password": "wrong-password"});
    assert_eq!(app.send("DELETE", "/api/auth/me", Some(wrong)).await.status, 400);
    let right = json!({"current_password": "ChangeM3!Later"});
    assert_eq!(app.send("DELETE", "/api/auth/me", Some(right)).await.status, 204);
    assert_eq!(app.get("/api/auth/me").await.status, 401);
    let query = app
        .db
        .query("SELECT CAST(id AS BIGINT) FROM college_accounts WHERE id = $1")
        .bind(account);
    assert!(app.db.fetch_optional(query).await.unwrap().is_none());
}

#[tokio::test]
async fn schedules_children_and_adjustments_can_be_edited() {
    let app = App::signed_in().await;
    let (child, account) = app.child("0", "0.06").await;
    let id = app
        .schedule(
            "expenses",
            account,
            "2026-01-01",
            "2026-12-31",
            "10",
            "Books",
            "monthly",
            json!({"day": 3}),
        )
        .await;

    let once = app
        .patch(
            &format!("/api/schedules/expenses/{id}"),
            json!({"frequency": "one_time"}),
        )
        .await;
    assert_eq!(once.body["end_date"], "2026-01-01");
    assert_eq!(once.body["recurrence"]["day"], 3);

    let updated = app
        .patch(
            &format!("/api/children/{child}"),
            json!({"college_end_date": "2031-01-01"}),
        )
        .await;
    assert_eq!(updated.body["college_end_date"], "2031-01-01");
    let reset = app
        .patch(&format!("/api/children/{child}"), json!({"college_end_date": null}))
        .await;
    assert_eq!(reset.body["college_end_date"], "2034-05-01");

    let base = format!("/api/registry/{account}/balance-adjustments");
    let created = app
        .post(&base, json!({"adjustment_date": "2026-02-01", "balance": 12.5}))
        .await;
    let adjustment = created.body["id"].as_i64().unwrap();
    assert_eq!(created.body["balance"], "12.50");
    assert_eq!(
        app.patch(&format!("{base}/{adjustment}"), json!({"balance": "20"}))
            .await
            .body["balance"],
        "20.00"
    );
    assert_eq!(column(&app.get(&base).await.body, "balance"), ["20.00"]);
    assert_eq!(
        app.send("DELETE", &format!("{base}/{adjustment}"), None).await.status,
        204
    );

    let opening = format!("/api/registry/{account}/opening-balance");
    assert_eq!(app.patch(&opening, json!({"initial_balance": "75"})).await.status, 200);
    assert_eq!(
        app.get("/api/children").await.body[0]["account"]["initial_balance"],
        "75.00"
    );
    assert_eq!(app.send("DELETE", &opening, None).await.status, 204);

    assert_eq!(
        app.send("DELETE", &format!("/api/schedules/expenses/{id}"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.send("DELETE", &format!("/api/children/{child}"), None).await.status,
        204
    );
}

#[tokio::test]
async fn other_users_records_are_hidden_and_bad_input_is_rejected() {
    let owner = App::signed_in().await;
    let (child, account) = owner.child("0", "0.06").await;
    let id = owner
        .schedule(
            "deposits",
            account,
            "2026-01-01",
            "2026-03-31",
            "10",
            "D",
            "monthly",
            json!({}),
        )
        .await;

    let mut other = owner;
    let email = format!("{}@example.com", uuid::Uuid::new_v4());
    other.register(&email).await;
    other.login(&email, "ChangeM3!Now").await;
    assert_eq!(
        other
            .get(&format!("/api/schedules/deposits?account_id={account}"))
            .await
            .status,
        404
    );
    assert_eq!(
        other
            .send("DELETE", &format!("/api/schedules/deposits/{id}"), None)
            .await
            .status,
        404
    );
    assert_eq!(
        other
            .send("DELETE", &format!("/api/children/{child}"), None)
            .await
            .status,
        404
    );
    let range = "start_date=2026-01-01&end_date=2026-02-01";
    assert_eq!(other.get(&format!("/api/registry/{account}?{range}")).await.status, 404);

    let bad = json!({"account_id": account, "start_date": "soon", "amount": "-1"});
    let reply = other.post("/api/schedules/deposits", bad).await;
    assert_eq!(reply.status, 422);
    assert_eq!(reply.body["detail"][0]["loc"], json!(["body", "start_date"]));
    assert_eq!(other.get("/api/registry/abc?start_date=2026-01-01").await.status, 422);
    assert_eq!(other.get("/api/nope").await.status, 404);
    assert_eq!(other.send("PUT", "/api/children", None).await.status, 405);
}

#[tokio::test]
async fn forecast_and_password_reset() {
    let app = App::signed_in().await;
    let (_, account) = app.child("0", "0.06").await;
    let missing = app.post("/api/forecast", json!({"account_id": account})).await;
    assert_eq!(missing.status, 400);
    let unconfigured = app
        .post(
            "/api/forecast",
            json!({"account_id": account, "use_search_estimate": true}),
        )
        .await;
    assert_eq!(
        unconfigured.body["detail"],
        "Brave Search is not configured; enter a yearly cost manually"
    );

    let reply = app
        .post(
            "/api/forecast",
            json!({"account_id": account, "yearly_college_cost": "30000"}),
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.body["yearly_college_cost"], "30000.00");
    assert!(
        reply.body["commentary"]
            .as_str()
            .unwrap()
            .starts_with("Plan assumes $30,000.00 per college year")
    );
    assert!(reply.body["created_at"].is_string());

    // Tiny and half-cent costs, including the case that rounds on a tie.
    for cost in ["0.005", "0.01", "1", "38407.95"] {
        let body = json!({"account_id": account, "yearly_college_cost": cost});
        assert_eq!(app.post("/api/forecast", body).await.status, 200, "{cost}");
    }

    // The emailed token is only stored hashed, so take one from the service.
    let me = app.get("/api/auth/me").await.body;
    let env = std::collections::HashMap::new();
    let settings = college_planner::config::Settings::from_sources(&env, &[]).unwrap();
    let token =
        college_planner::services::auth::create_password_reset_token(&app.db, &settings, me["id"].as_i64().unwrap())
            .await
            .unwrap();
    let confirm = json!({"token": token, "password": "BrandNewPassword1"});
    assert_eq!(
        app.post("/api/auth/password-reset/confirm", confirm.clone())
            .await
            .status,
        200
    );
    assert_eq!(app.post("/api/auth/password-reset/confirm", confirm).await.status, 400);
}
