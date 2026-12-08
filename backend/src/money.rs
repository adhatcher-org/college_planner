//! Decimal helpers. Money is rounded half-up to cents and serialised as a string.

use rust_decimal::prelude::*;

use crate::error::{ApiError, ApiResult};

/// Round half-up to `places` decimals, keeping trailing zeros and never producing `-0`.
pub fn scaled(value: Decimal, places: u32) -> Decimal {
    let mut result = value.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
    result.rescale(places);
    if result.is_zero() {
        result.set_sign_positive(true);
    }
    result
}

pub fn money(value: Decimal) -> Decimal {
    scaled(value, 2)
}

pub fn monthly_rate(annual_rate: Decimal) -> ApiResult<Decimal> {
    let annual = annual_rate.to_f64().ok_or_else(overflow)?;
    Decimal::from_f64_retain((1.0 + annual).powf(1.0 / 12.0) - 1.0).ok_or_else(overflow)
}

pub fn add(a: Decimal, b: Decimal) -> ApiResult<Decimal> {
    a.checked_add(b).ok_or_else(overflow)
}

pub fn mul(a: Decimal, b: Decimal) -> ApiResult<Decimal> {
    a.checked_mul(b).ok_or_else(overflow)
}

fn overflow() -> ApiError {
    ApiError::Internal("number out of range".into())
}

/// Format like Python's `{:,.2f}`.
pub fn with_commas(value: Decimal) -> String {
    let mut rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointNearestEven);
    rounded.rescale(2);
    let text = rounded.abs().to_string();
    let (whole, cents) = text.split_once('.').unwrap_or((&text, "00"));
    let mut grouped = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let sign = if rounded.is_sign_negative() && !rounded.is_zero() {
        "-"
    } else {
        ""
    };
    format!("{sign}{grouped}.{cents}")
}
