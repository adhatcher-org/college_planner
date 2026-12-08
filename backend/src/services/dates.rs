use chrono::{Datelike, Months, NaiveDate};

use crate::error::{ApiError, ApiResult};

fn out_of_range() -> ApiError {
    ApiError::Internal("date out of range".into())
}

/// Add calendar months, clamping the day to the end of the target month.
pub fn add_months(value: NaiveDate, months: u32) -> ApiResult<NaiveDate> {
    value.checked_add_months(Months::new(months)).ok_or_else(out_of_range)
}

pub fn default_college_end_date(start: NaiveDate) -> ApiResult<NaiveDate> {
    add_months(start, 45)
}

pub fn first_of_month(value: NaiveDate) -> NaiveDate {
    value.with_day(1).expect("every month has a first day")
}

pub fn month_end(value: NaiveDate) -> ApiResult<NaiveDate> {
    add_months(first_of_month(value), 1)?
        .pred_opt()
        .ok_or_else(out_of_range)
}

/// Build a date, clamping a day past the end of the month.
pub fn clamped(year: i32, month: i64, day: i64) -> ApiResult<NaiveDate> {
    let month = u32::try_from(month)
        .ok()
        .filter(|m| (1..=12).contains(m))
        .ok_or_else(out_of_range)?;
    let day = u32::try_from(day).ok().filter(|d| *d >= 1).ok_or_else(out_of_range)?;
    let first = NaiveDate::from_ymd_opt(year, month, 1).ok_or_else(out_of_range)?;
    let last = month_end(first)?.day();
    first.with_day(day.min(last)).ok_or_else(out_of_range)
}

/// Months from `start` to `end` counted by calendar month, ignoring the day.
pub fn month_span(start: NaiveDate, end: NaiveDate) -> i64 {
    i64::from(end.year() - start.year()) * 12 + i64::from(end.month()) - i64::from(start.month())
}
