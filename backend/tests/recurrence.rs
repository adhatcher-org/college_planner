use chrono::NaiveDate;
use college_planner::models::{Frequency, Schedule};
use college_planner::services::dates::default_college_end_date;
use college_planner::services::recurrence::expand_schedule;
use serde_json::{Value, json};

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn schedule(frequency: Frequency, recurrence: Value) -> Schedule {
    Schedule {
        id: 1,
        account_id: 1,
        start_date: date("2026-01-01"),
        end_date: date("2026-12-31"),
        amount: "100.00".parse().unwrap(),
        description: "Test".into(),
        frequency,
        recurrence,
    }
}

fn expand(schedule: &Schedule, start: &str, end: &str) -> Vec<String> {
    expand_schedule(schedule, date(start), date(end))
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn default_college_end_date_is_45_months_after_start() {
    assert_eq!(
        default_college_end_date(date("2026-08-31")).unwrap(),
        date("2030-05-31")
    );
}

#[test]
fn each_frequency_expands() {
    let cases: [(Frequency, Value, &str, &str, &[&str]); 7] = [
        (
            Frequency::Monthly,
            json!({}),
            "2026-01-01",
            "2026-03-31",
            &["2026-01-01", "2026-02-01", "2026-03-01"],
        ),
        (
            Frequency::OneTime,
            json!({}),
            "2026-01-01",
            "2026-12-31",
            &["2026-01-01"],
        ),
        (
            Frequency::EveryTwoWeeks,
            json!({}),
            "2026-01-01",
            "2026-01-31",
            &["2026-01-01", "2026-01-15", "2026-01-29"],
        ),
        (
            Frequency::SemiMonthly,
            json!({}),
            "2026-02-01",
            "2026-02-28",
            &["2026-02-01", "2026-02-15"],
        ),
        (
            Frequency::Quarterly,
            json!({}),
            "2026-01-01",
            "2026-07-31",
            &["2026-01-01", "2026-04-01", "2026-07-01"],
        ),
        (
            Frequency::Yearly,
            json!({"month": 8, "day": 15}),
            "2026-01-01",
            "2026-12-31",
            &["2026-08-15"],
        ),
        (
            Frequency::SemiYearly,
            json!({"months": [1, 8], "day": 10}),
            "2026-01-01",
            "2026-12-31",
            &["2026-01-10", "2026-08-10"],
        ),
    ];
    for (frequency, recurrence, start, end, expected) in cases {
        assert_eq!(
            expand(&schedule(frequency, recurrence), start, end),
            expected,
            "{frequency:?}"
        );
    }
}

#[test]
fn semi_yearly_includes_august_start_before_next_january() {
    let mut august = schedule(Frequency::SemiYearly, json!({"months": [1, 8], "day": 1}));
    august.start_date = date("2045-08-01");
    august.end_date = date("2049-01-01");
    let expected = [
        "2045-08-01",
        "2046-01-01",
        "2046-08-01",
        "2047-01-01",
        "2047-08-01",
        "2048-01-01",
        "2048-08-01",
        "2049-01-01",
    ];
    assert_eq!(expand(&august, "2045-08-01", "2049-01-01"), expected);
}

#[test]
fn invalid_recurrence_is_an_error_not_a_panic() {
    let bad = schedule(Frequency::Yearly, json!({"month": 13}));
    assert!(expand_schedule(&bad, date("2026-01-01"), date("2026-12-31")).is_err());
}
