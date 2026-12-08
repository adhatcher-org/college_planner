//! Request validation with the same rules and `422` error shape as the previous API.

use axum::body::Bytes;
use axum::http::{HeaderMap, header};
use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde_json::{Map, Value, json};

use crate::error::{ApiError, ApiResult};
use crate::models::{Frequency, ScheduleKind};

type Parsed<T> = Result<T, (&'static str, String)>;

fn fail<T>(kind: &'static str, msg: impl Into<String>) -> Parsed<T> {
    Err((kind, msg.into()))
}

pub struct Form {
    fields: Map<String, Value>,
    errors: Vec<Value>,
}

impl Form {
    pub fn parse(headers: &HeaderMap, body: &Bytes) -> ApiResult<Self> {
        let content_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
        let is_json = content_type.is_none_or(|v| {
            let mime = v.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            mime == "application/json" || (mime.starts_with("application/") && mime.ends_with("+json"))
        });
        if body.is_empty() {
            return Err(ApiError::invalid(&["body"], "missing", "Field required"));
        }
        match serde_json::from_slice::<Value>(body) {
            Ok(Value::Object(fields)) if is_json => Ok(Self {
                fields,
                errors: Vec::new(),
            }),
            Ok(_) => Err(ApiError::invalid(
                &["body"],
                "model_attributes_type",
                "Input should be a valid object",
            )),
            Err(_) => Err(ApiError::invalid(&["body"], "json_invalid", "JSON decode error")),
        }
    }

    fn record(&mut self, name: &str, (kind, msg): (&str, String)) {
        self.errors
            .push(json!({"type": kind, "loc": ["body", name], "msg": msg}));
    }

    /// A required field. Returns `None` after recording why it is unusable.
    pub fn required<T>(&mut self, name: &str, parse: impl Fn(&Value) -> Parsed<T>) -> Option<T> {
        let result = match self.fields.get(name) {
            None => fail("missing", "Field required"),
            Some(value) => parse(value),
        };
        result.map_err(|e| self.record(name, e)).ok()
    }

    /// A field with a default, used only when the field is absent. An explicit `null` is invalid.
    pub fn defaulted<T>(&mut self, name: &str, default: T, parse: impl Fn(&Value) -> Parsed<T>) -> Option<T> {
        if self.fields.contains_key(name) {
            self.required(name, parse)
        } else {
            Some(default)
        }
    }

    /// A nullable field; absent and `null` both give `None`.
    pub fn optional<T>(&mut self, name: &str, parse: impl Fn(&Value) -> Parsed<T>) -> Option<T> {
        match self.fields.get(name) {
            None | Some(Value::Null) => None,
            Some(_) => self.required(name, parse),
        }
    }

    pub fn is_null(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(Value::is_null)
    }

    pub fn error(&mut self) -> ApiError {
        ApiError::Validation(std::mem::take(&mut self.errors))
    }

    pub fn finish(&mut self) -> ApiResult<()> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(self.error())
        }
    }
}

pub fn string(value: &Value) -> Parsed<String> {
    match value {
        Value::String(s) => Ok(s.clone()),
        _ => fail("string_type", "Input should be a valid string"),
    }
}

pub fn length(min: usize, max: usize) -> impl Fn(&Value) -> Parsed<String> {
    move |value| {
        let text = string(value)?;
        let count = text.chars().count();
        if count < min {
            fail(
                "string_too_short",
                format!("String should have at least {min} characters"),
            )
        } else if count > max {
            fail(
                "string_too_long",
                format!("String should have at most {max} characters"),
            )
        } else {
            Ok(text)
        }
    }
}

pub fn email(value: &Value) -> Parsed<String> {
    let text = string(value)?;
    let text = text.trim();
    let invalid = || fail("value_error", "value is not a valid email address");
    let Some((local, domain)) = text.rsplit_once('@') else {
        return invalid();
    };
    let atext = |c: char| c.is_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && local.chars().all(atext)
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..");
    let labels: Vec<&str> = domain.split('.').collect();
    let domain_ok = labels.len() > 1
        && domain.len() <= 253
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        });
    let reserved = ["arpa", "invalid", "local", "localhost", "onion", "test"];
    let special = labels
        .last()
        .is_some_and(|tld| reserved.contains(&tld.to_ascii_lowercase().as_str()));
    if !local_ok || !domain_ok || special || text.len() > 254 {
        return invalid();
    }
    Ok(format!("{local}@{}", domain.to_lowercase()))
}

pub fn parse_date(text: &str) -> Option<NaiveDate> {
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    (text.len() == 10 && (1..=9999).contains(&date.year())).then_some(date)
}

pub fn date(value: &Value) -> Parsed<NaiveDate> {
    value.as_str().and_then(parse_date).map_or_else(
        || {
            fail(
                "date_from_datetime_parsing",
                "Input should be a valid date in YYYY-MM-DD format",
            )
        },
        Ok,
    )
}

#[derive(Clone, Copy)]
pub enum Bound {
    Any,
    Positive,
    NotNegative,
}

/// Money (`whole_digits` = 10) fits `NUMERIC(12, 2)`; rates (3) fit `NUMERIC(8, 5)`.
fn bounded(bound: Bound, whole_digits: u32) -> impl Fn(&Value) -> Parsed<Decimal> {
    move |value| {
        let text = match value {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => return fail("decimal_type", "Decimal input should be a number or a string"),
        };
        let Ok(number) = text.parse::<Decimal>().or_else(|_| Decimal::from_scientific(&text)) else {
            return fail("decimal_parsing", "Input should be a valid decimal");
        };
        if number.abs() >= Decimal::from(10_i64.pow(whole_digits)) {
            return fail(
                "decimal_whole_digits",
                format!("Input should have no more than {whole_digits} digits before the decimal point"),
            );
        }
        match bound {
            Bound::Positive if number <= Decimal::ZERO => fail("greater_than", "Input should be greater than 0"),
            Bound::NotNegative if number < Decimal::ZERO => {
                fail("greater_than_equal", "Input should be greater than or equal to 0")
            }
            _ => Ok(number),
        }
    }
}

pub fn amount(bound: Bound) -> impl Fn(&Value) -> Parsed<Decimal> {
    bounded(bound, 10)
}

pub fn rate(value: &Value) -> Parsed<Decimal> {
    bounded(Bound::Any, 3)(value)
}

pub fn integer(value: &Value) -> Parsed<i64> {
    let number = match value {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    number.map_or_else(|| fail("int_type", "Input should be a valid integer"), Ok)
}

pub fn boolean(value: &Value) -> Parsed<bool> {
    let parsed = match value {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" | "t" | "y" => Some(true),
            "false" | "0" | "no" | "off" | "f" | "n" => Some(false),
            _ => None,
        },
        _ => None,
    };
    parsed.map_or_else(|| fail("bool_type", "Input should be a valid boolean"), Ok)
}

pub fn object(value: &Value) -> Parsed<Value> {
    if value.is_object() {
        Ok(value.clone())
    } else {
        fail("dict_type", "Input should be a valid dictionary")
    }
}

pub fn object_list(value: &Value) -> Parsed<Value> {
    match value {
        Value::Array(items) if items.iter().all(Value::is_object) => Ok(value.clone()),
        _ => fail("list_type", "Input should be a list of objects"),
    }
}

pub fn frequency(value: &Value) -> Parsed<Frequency> {
    value
        .as_str()
        .and_then(Frequency::from_api)
        .map_or_else(|| fail("enum", "Input should be a supported frequency"), Ok)
}

pub fn schedule_kind(value: &Value) -> Parsed<ScheduleKind> {
    value
        .as_str()
        .and_then(ScheduleKind::from_api)
        .map_or_else(|| fail("enum", "Input should be 'deposit' or 'expense'"), Ok)
}

/// Parse an integer path or query parameter.
pub fn id_param(location: &str, name: &str, value: Option<&str>) -> ApiResult<i64> {
    let Some(value) = value else {
        return Err(ApiError::invalid(&[location, name], "missing", "Field required"));
    };
    value
        .parse()
        .map_err(|_| ApiError::invalid(&[location, name], "int_parsing", "Input should be a valid integer"))
}
