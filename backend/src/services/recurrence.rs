//! Expand a schedule into the dates on which it occurs.

use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate};
use serde_json::Value;

use crate::error::{ApiError, ApiResult};
use crate::models::{Frequency, Schedule};
use crate::services::dates::{add_months, clamped, first_of_month};

fn int(value: &Value) -> ApiResult<i64> {
    let parsed = match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    };
    parsed.ok_or_else(|| ApiError::Internal("schedule recurrence is not a whole number".into()))
}

fn int_or(recurrence: &Value, key: &str, default: u32) -> ApiResult<i64> {
    recurrence.get(key).map_or(Ok(i64::from(default)), int)
}

/// A sorted, de-duplicated list of numbers; a missing or empty list gives the default.
fn int_set(recurrence: &Value, key: &str, default: [i64; 2]) -> ApiResult<BTreeSet<i64>> {
    match recurrence
        .get(key)
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    {
        Some(items) => items.iter().map(int).collect(),
        None => Ok(default.into()),
    }
}

pub fn expand_schedule(schedule: &Schedule, range_start: NaiveDate, range_end: NaiveDate) -> ApiResult<Vec<NaiveDate>> {
    let first = schedule.start_date;
    let start = first.max(range_start);
    let end = schedule.end_date.min(range_end);
    if start > end {
        return Ok(Vec::new());
    }

    let recurrence = &schedule.recurrence;
    let mut dates = BTreeSet::new();
    let mut add = |on: NaiveDate| {
        if first <= on && on <= schedule.end_date && range_start <= on && on <= range_end {
            dates.insert(on);
        }
    };

    match schedule.frequency {
        Frequency::OneTime => add(first),
        Frequency::Monthly => {
            let day = int_or(recurrence, "day", first.day())?;
            let mut month = first_of_month(first);
            while month <= first_of_month(end) {
                add(clamped(month.year(), month.month().into(), day)?);
                month = add_months(month, 1)?;
            }
        }
        Frequency::EveryTwoWeeks => {
            let step = Duration::days(14);
            let mut current = first;
            while current < range_start {
                current += step;
            }
            while current <= end {
                add(current);
                current += step;
            }
        }
        Frequency::SemiMonthly => {
            let days = int_set(recurrence, "days", [1, 15])?;
            let mut month = first_of_month(first);
            while month <= first_of_month(end) {
                for day in &days {
                    add(clamped(month.year(), month.month().into(), *day)?);
                }
                month = add_months(month, 1)?;
            }
        }
        Frequency::Quarterly => {
            let day = int_or(recurrence, "day", first.day())?;
            let mut current = first;
            while current <= end {
                add(clamped(current.year(), current.month().into(), day)?);
                current = add_months(current, 3)?;
            }
        }
        Frequency::Yearly => {
            let month = int_or(recurrence, "month", first.month())?;
            let day = int_or(recurrence, "day", first.day())?;
            for year in first.year()..=end.year() {
                add(clamped(year, month, day)?);
            }
        }
        Frequency::SemiYearly => {
            let months = int_set(
                recurrence,
                "months",
                [first.month().into(), add_months(first, 6)?.month().into()],
            )?;
            let day = int_or(recurrence, "day", first.day())?;
            if months.contains(&first.month().into()) && i64::from(first.day()) == day {
                add(first);
            }
            for year in first.year()..=end.year() {
                for month in &months {
                    add(clamped(year, *month, day)?);
                }
            }
        }
    }

    Ok(dates.into_iter().collect())
}
