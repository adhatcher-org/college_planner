mod common;

use common::{App, column};
use serde_json::{Value, json};

const NONE: &str = "";

async fn with_expenses(balance: &str, expenses: &[(&str, &str)]) -> (App, i64) {
    let app = App::signed_in().await;
    let (_, account) = app.child(balance, "0").await;
    for (date, amount) in expenses {
        app.schedule(
            "expenses",
            account,
            date,
            date,
            amount,
            &format!("Expense {date}"),
            "one_time",
            json!({}),
        )
        .await;
    }
    (app, account)
}

fn rows_of<'a>(body: &'a Value, kind: &str) -> Vec<&'a Value> {
    body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["type"] == kind)
        .collect()
}

#[tokio::test]
async fn projects_running_balance_and_groups() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0.06").await;
    app.schedule(
        "deposits",
        account,
        "2026-01-01",
        "2026-03-31",
        "100.00",
        "Monthly deposit",
        "monthly",
        json!({}),
    )
    .await;
    app.schedule(
        "expenses",
        account,
        "2026-02-01",
        "2026-02-28",
        "50.00",
        "Fee",
        "monthly",
        json!({}),
    )
    .await;

    let flat = app.registry(account, "2026-01-01", "2026-03-31", NONE).await;
    assert!(!rows_of(&flat, "investment_income").is_empty());
    let dates = column(&flat["rows"], "date");
    assert_eq!(
        (dates[0].as_str(), dates.last().unwrap().as_str()),
        ("2026-01-01", "2026-03-31")
    );

    let grouped = app
        .registry(account, "2026-01-01", "2026-03-31", "&grouping=quarter")
        .await;
    assert_eq!(grouped["groups"][0]["period"], "Q1 2026");
    assert_eq!(grouped["groups"][0]["total_deposits"], "300.00");
    assert_eq!(grouped["groups"][0]["total_expenses"], "50.00");
}

#[tokio::test]
async fn groups_are_ordered_by_period() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0").await;
    app.schedule(
        "deposits",
        account,
        "2026-01-01",
        "2027-01-01",
        "100.00",
        "Annual",
        "yearly",
        json!({}),
    )
    .await;
    for (grouping, periods) in [
        ("month", ["Jan 2026", "Jan 2027"]),
        ("quarter", ["Q1 2026", "Q1 2027"]),
        ("year", ["2026", "2027"]),
    ] {
        let body = app
            .registry(account, "2026-01-01", "2027-01-01", &format!("&grouping={grouping}"))
            .await;
        assert_eq!(column(&body["groups"], "period"), periods);
    }
}

#[tokio::test]
async fn display_start_date_preserves_balances_and_plan_status() {
    let (app, account) = with_expenses("1000.00", &[("2026-01-01", "200.00"), ("2026-02-01", "900.00")]).await;
    let run = |extra: &'static str| app.registry(account, "2026-01-01", "2026-02-28", extra);
    let full = run(NONE).await;
    let cutoff = run("&display_start_date=2026-02-01").await;
    let after = run("&display_start_date=2027-01-01").await;

    assert_eq!(run("&display_start_date=2025-01-01").await["rows"], full["rows"]);
    assert_eq!(full["plan_status"], "Short Fall");
    assert_eq!(cutoff["plan_status"], "Short Fall");
    assert_eq!(column(&cutoff["rows"], "description"), ["Expense 2026-02-01"]);
    assert_eq!(cutoff["rows"][0]["running_balance"], "-100.00");
    assert_eq!(after["rows"], json!([]));
    assert_eq!(after["plan_status"], "Short Fall");
}

#[tokio::test]
async fn ledger_sequence_follows_balance_application_on_the_same_date() {
    let app = App::signed_in().await;
    let (_, account) = app.child("100.00", "0").await;
    app.schedule(
        "deposits",
        account,
        "2026-01-01",
        "2026-01-01",
        "50.00",
        "Deposit",
        "one_time",
        json!({}),
    )
    .await;
    app.schedule(
        "expenses",
        account,
        "2026-01-01",
        "2026-01-01",
        "20.00",
        "Expense",
        "one_time",
        json!({}),
    )
    .await;
    let adjustment = json!({"adjustment_date": "2026-01-01", "balance": "75.00", "description": "Actual balance"});
    app.post(&format!("/api/registry/{account}/balance-adjustments"), adjustment)
        .await;
    let income = json!({"income_date": "2026-01-31", "amount": "5.00", "description": "Actual income"});
    app.post(&format!("/api/registry/{account}/investment-income-overrides"), income)
        .await;

    let ascending = app.registry(account, "2026-01-01", "2026-01-31", NONE).await;
    let descending = app
        .registry(account, "2026-01-01", "2026-01-31", "&sort=date_desc")
        .await;
    assert_eq!(column(&ascending["rows"], "ledger_sequence"), ["1", "2", "3", "4", "5"]);
    assert_eq!(
        column(&ascending["rows"], "running_balance"),
        ["100.00", "150.00", "130.00", "75.00", "80.00"]
    );
    assert_eq!(
        column(&descending["rows"], "ledger_sequence"),
        ["5", "4", "3", "2", "1"]
    );
}

#[tokio::test]
async fn grouped_cutoff_marks_only_partial_periods() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0").await;
    app.schedule(
        "deposits",
        account,
        "2026-01-01",
        "2026-03-31",
        "100.00",
        "Twice",
        "semi_monthly",
        json!({"days": [1, 15]}),
    )
    .await;
    let run = async |grouping: &str, cutoff: &str| {
        let extra = format!("&grouping={grouping}&display_start_date={cutoff}");
        app.registry(account, "2026-01-01", "2026-03-31", &extra).await["groups"].clone()
    };
    for grouping in ["month", "quarter", "year"] {
        assert_eq!(run(grouping, "2026-02-10").await[0]["is_partial_period"], true);
    }
    let month = run("month", "2026-02-10").await;
    assert_eq!(month[0]["period"], "Feb 2026");
    assert_eq!(month[0]["total_deposits"], "100.00");
    assert_eq!(month[0]["ending_balance"], "1400.00");
    assert_eq!(month[1]["is_partial_period"], false);
    for (grouping, cutoff) in [
        ("month", "2026-02-01"),
        ("quarter", "2026-01-01"),
        ("year", "2026-01-01"),
    ] {
        assert_eq!(run(grouping, cutoff).await[0]["is_partial_period"], false);
    }
}

#[tokio::test]
async fn applies_balance_adjustments_and_occurrence_overrides() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0").await;
    let recurrence = json!({"months": [1, 8], "day": 1});
    let id = app
        .schedule(
            "expenses",
            account,
            "2026-01-01",
            "2027-12-31",
            "5000.00",
            "Tuition",
            "semi_yearly",
            recurrence,
        )
        .await;
    let moved = json!({"account_id": account, "schedule_kind": "expense", "schedule_id": id,
                       "original_date": "2027-08-01", "override_date": "2026-12-20", "amount": "5300.00",
                       "description": "Adjusted tuition"});
    app.post("/api/schedules/occurrence-overrides", moved).await;
    let adjustment = json!({"adjustment_date": "2026-12-21", "balance": "2500.00", "description": "Actual balance"});
    app.post(&format!("/api/registry/{account}/balance-adjustments"), adjustment)
        .await;

    let body = app.registry(account, "2026-01-01", "2026-12-31", NONE).await;
    assert!(
        rows_of(&body, "balance_adjustment")
            .iter()
            .any(|r| r["running_balance"] == "2500.00")
    );
    let adjusted: Vec<_> = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["description"] == "Adjusted tuition")
        .collect();
    assert_eq!(adjusted[0]["amount"], "-5300.00");
    assert_eq!(adjusted[0]["original_date"], "2027-08-01");
    assert_eq!(adjusted[0]["date"], "2026-12-20");
}

#[tokio::test]
async fn applies_investment_income_overrides() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0.06").await;
    let income = json!({"income_date": "2026-01-31", "amount": "25.00", "description": "Actual January income"});
    app.post(&format!("/api/registry/{account}/investment-income-overrides"), income)
        .await;
    let body = app.registry(account, "2026-01-01", "2026-01-31", NONE).await;
    let rows = rows_of(&body, "investment_income");
    assert_eq!(rows[0]["description"], "Actual January income");
    assert_eq!(rows[0]["amount"], "25.00");
    assert_eq!(rows[0]["running_balance"], "1025.00");
}

#[tokio::test]
async fn skips_projected_income_for_a_partial_first_month() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0.06").await;
    let body = app.registry(account, "2026-05-28", "2026-06-30", NONE).await;
    let dates: Vec<_> = rows_of(&body, "investment_income")
        .iter()
        .map(|r| r["date"].clone())
        .collect();
    assert_eq!(dates, [json!("2026-06-30")]);
    assert_eq!(body["rows"][0]["date"], "2026-05-28");
    assert_eq!(body["rows"][0]["running_balance"], "1000.00");
}

#[tokio::test]
async fn skips_deleted_occurrences_and_income() {
    let app = App::signed_in().await;
    let (_, account) = app.child("1000.00", "0.06").await;
    let id = app
        .schedule(
            "deposits",
            account,
            "2026-01-01",
            "2026-01-31",
            "100.00",
            "Deposit",
            "monthly",
            json!({}),
        )
        .await;
    let deleted = json!({"account_id": account, "schedule_kind": "deposit", "schedule_id": id,
                         "original_date": "2026-01-01", "override_date": "2026-01-01", "amount": "0.00",
                         "is_deleted": true});
    app.post("/api/schedules/occurrence-overrides", deleted).await;
    let income = json!({"income_date": "2026-01-31", "amount": "0.00", "is_deleted": true});
    app.post(&format!("/api/registry/{account}/investment-income-overrides"), income)
        .await;
    let body = app.registry(account, "2026-01-01", "2026-01-31", NONE).await;
    assert!(rows_of(&body, "deposit").is_empty());
    assert!(rows_of(&body, "investment_income").is_empty());
}

#[tokio::test]
async fn plan_status() {
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str, &'a str);
    let cases: [Case; 5] = [
        ("1000.00", &[("2026-01-01", "200.00")], "2026-01-31", "Successful"),
        ("100.00", &[("2026-01-01", "200.00")], "2026-01-31", "Loans Required"),
        ("100.00", &[("2026-01-01", "100.00")], "2026-01-31", "Loans Required"),
        (
            "1000.00",
            &[
                ("2026-01-01", "200.00"),
                ("2026-02-01", "900.00"),
                ("2026-03-01", "100.00"),
            ],
            "2026-03-31",
            "Short Fall",
        ),
        (
            "1000.00",
            &[("2026-01-01", "200.00"), ("2026-02-01", "900.00")],
            "2026-02-28",
            "Short Fall",
        ),
    ];
    for (balance, expenses, end, expected) in cases {
        let (app, account) = with_expenses(balance, expenses).await;
        assert_eq!(
            app.registry(account, "2026-01-01", end, NONE).await["plan_status"],
            expected
        );
    }
}
