//! Database rows and the JSON shapes returned for them.

use chrono::{NaiveDate, NaiveDateTime};
use rust_decimal::Decimal;
use serde::{Serialize, Serializer};
use serde_json::Value;
use sqlx::Row;
use sqlx::any::AnyRow;

use crate::money::scaled;

/// Enum values are stored by their upper-case name and sent over the API in lower case.
macro_rules! stored_enum {
    ($name:ident { $($variant:ident => $stored:literal / $api:literal),+ }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn stored(self) -> &'static str { match self { $(Self::$variant => $stored),+ } }
            pub fn api(self) -> &'static str { match self { $(Self::$variant => $api),+ } }
            pub fn from_api(value: &str) -> Option<Self> { match value { $($api => Some(Self::$variant),)+ _ => None } }
            pub fn from_stored(value: &str) -> Result<Self, sqlx::Error> {
                match value { $($stored => Ok(Self::$variant),)+ other => Err(bad_value(other)) }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.api())
            }
        }
    };
}

stored_enum!(UserRole { Admin => "ADMIN" / "admin", User => "USER" / "user" });
stored_enum!(Frequency {
    OneTime => "ONE_TIME" / "one_time",
    Monthly => "MONTHLY" / "monthly",
    EveryTwoWeeks => "EVERY_TWO_WEEKS" / "every_two_weeks",
    SemiMonthly => "SEMI_MONTHLY" / "semi_monthly",
    Quarterly => "QUARTERLY" / "quarterly",
    Yearly => "YEARLY" / "yearly",
    SemiYearly => "SEMI_YEARLY" / "semi_yearly"
});
stored_enum!(ScheduleKind { Deposit => "DEPOSIT" / "deposit", Expense => "EXPENSE" / "expense" });

impl ScheduleKind {
    pub fn table(self) -> &'static str {
        match self {
            Self::Deposit => "deposit_schedules",
            Self::Expense => "expense_schedules",
        }
    }
}

fn bad_value(value: &str) -> sqlx::Error {
    sqlx::Error::Decode(format!("unexpected database value: {value}").into())
}

fn text(row: &AnyRow, name: &str) -> Result<String, sqlx::Error> {
    row.try_get(name)
}

fn date(row: &AnyRow, name: &str) -> Result<NaiveDate, sqlx::Error> {
    let value = text(row, name)?;
    NaiveDate::parse_from_str(&value, "%Y-%m-%d").map_err(|_| bad_value(&value))
}

fn decimal(row: &AnyRow, name: &str, places: u32) -> Result<Decimal, sqlx::Error> {
    let value = text(row, name)?;
    let parsed = value.parse::<Decimal>().or_else(|_| Decimal::from_scientific(&value));
    parsed.map(|d| scaled(d, places)).map_err(|_| bad_value(&value))
}

fn flag(row: &AnyRow, name: &str) -> Result<bool, sqlx::Error> {
    Ok(row.try_get::<i64, _>(name)? != 0)
}

pub fn timestamp(value: &str) -> Result<NaiveDateTime, sqlx::Error> {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f").map_err(|_| bad_value(value))
}

pub const USER_COLUMNS: &str = "CAST(id AS BIGINT) AS id, CAST(email AS TEXT) AS email, \
    CAST(first_name AS TEXT) AS first_name, CAST(last_name AS TEXT) AS last_name, \
    CAST(password_hash AS TEXT) AS password_hash, CAST(role AS TEXT) AS role, \
    CAST(CASE WHEN force_password_reset THEN 1 ELSE 0 END AS BIGINT) AS force_password_reset";

#[derive(Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    #[serde(skip)]
    pub password_hash: String,
    pub role: UserRole,
    pub force_password_reset: bool,
}

impl User {
    pub fn from_row(row: &AnyRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            email: text(row, "email")?,
            first_name: text(row, "first_name")?,
            last_name: text(row, "last_name")?,
            password_hash: text(row, "password_hash")?,
            role: UserRole::from_stored(&text(row, "role")?)?,
            force_password_reset: flag(row, "force_password_reset")?,
        })
    }
}

/// A child joined with its college account.
pub const CHILD_COLUMNS: &str = "CAST(c.id AS BIGINT) AS id, CAST(c.first_name AS TEXT) AS first_name, \
    CAST(c.college_start_date AS TEXT) AS college_start_date, CAST(c.college_end_date AS TEXT) AS college_end_date, \
    CAST(a.id AS BIGINT) AS account_id, CAST(a.initial_balance AS TEXT) AS initial_balance, \
    CAST(a.expected_annual_return_rate AS TEXT) AS expected_annual_return_rate";

#[derive(Clone, Serialize)]
pub struct Account {
    pub id: i64,
    pub initial_balance: Decimal,
    pub expected_annual_return_rate: Decimal,
}

#[derive(Clone, Serialize)]
pub struct Child {
    pub id: i64,
    pub first_name: String,
    pub college_start_date: NaiveDate,
    pub college_end_date: NaiveDate,
    pub account: Account,
}

impl Child {
    pub fn from_row(row: &AnyRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            first_name: text(row, "first_name")?,
            college_start_date: date(row, "college_start_date")?,
            college_end_date: date(row, "college_end_date")?,
            account: Account {
                id: row.try_get("account_id")?,
                initial_balance: decimal(row, "initial_balance", 2)?,
                expected_annual_return_rate: decimal(row, "expected_annual_return_rate", 5)?,
            },
        })
    }
}

pub const SCHEDULE_COLUMNS: &str = "CAST(id AS BIGINT) AS id, CAST(account_id AS BIGINT) AS account_id, \
    CAST(start_date AS TEXT) AS start_date, CAST(end_date AS TEXT) AS end_date, CAST(amount AS TEXT) AS amount, \
    CAST(description AS TEXT) AS description, CAST(frequency AS TEXT) AS frequency, CAST(recurrence AS TEXT) AS recurrence";

#[derive(Clone, Serialize)]
pub struct Schedule {
    pub id: i64,
    pub account_id: i64,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub amount: Decimal,
    pub description: String,
    pub frequency: Frequency,
    pub recurrence: Value,
}

impl Schedule {
    pub fn from_row(row: &AnyRow) -> Result<Self, sqlx::Error> {
        let recurrence = text(row, "recurrence")?;
        Ok(Self {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            start_date: date(row, "start_date")?,
            end_date: date(row, "end_date")?,
            amount: decimal(row, "amount", 2)?,
            description: text(row, "description")?,
            frequency: Frequency::from_stored(&text(row, "frequency")?)?,
            recurrence: serde_json::from_str(&recurrence).map_err(|_| bad_value(&recurrence))?,
        })
    }
}

pub const ADJUSTMENT_COLUMNS: &str = "CAST(id AS BIGINT) AS id, CAST(account_id AS BIGINT) AS account_id, \
    CAST(adjustment_date AS TEXT) AS adjustment_date, CAST(balance AS TEXT) AS balance, \
    CAST(description AS TEXT) AS description";

#[derive(Clone, Serialize)]
pub struct BalanceAdjustment {
    pub id: i64,
    pub account_id: i64,
    pub adjustment_date: NaiveDate,
    pub balance: Decimal,
    pub description: String,
}

impl BalanceAdjustment {
    pub fn from_row(row: &AnyRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            adjustment_date: date(row, "adjustment_date")?,
            balance: decimal(row, "balance", 2)?,
            description: text(row, "description")?,
        })
    }
}

pub const INCOME_COLUMNS: &str = "CAST(id AS BIGINT) AS id, CAST(account_id AS BIGINT) AS account_id, \
    CAST(income_date AS TEXT) AS income_date, CAST(amount AS TEXT) AS amount, CAST(description AS TEXT) AS description, \
    CAST(CASE WHEN is_deleted THEN 1 ELSE 0 END AS BIGINT) AS is_deleted";

#[derive(Clone, Serialize)]
pub struct IncomeOverride {
    pub id: i64,
    pub account_id: i64,
    pub income_date: NaiveDate,
    pub amount: Decimal,
    pub description: String,
    pub is_deleted: bool,
}

impl IncomeOverride {
    pub fn from_row(row: &AnyRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            income_date: date(row, "income_date")?,
            amount: decimal(row, "amount", 2)?,
            description: text(row, "description")?,
            is_deleted: flag(row, "is_deleted")?,
        })
    }
}

pub const OCCURRENCE_COLUMNS: &str = "CAST(id AS BIGINT) AS id, CAST(account_id AS BIGINT) AS account_id, \
    CAST(schedule_kind AS TEXT) AS schedule_kind, CAST(schedule_id AS BIGINT) AS schedule_id, \
    CAST(original_date AS TEXT) AS original_date, CAST(override_date AS TEXT) AS override_date, \
    CAST(amount AS TEXT) AS amount, CAST(description AS TEXT) AS description, \
    CAST(CASE WHEN is_deleted THEN 1 ELSE 0 END AS BIGINT) AS is_deleted";

#[derive(Clone, Serialize)]
pub struct OccurrenceOverride {
    pub id: i64,
    pub account_id: i64,
    pub schedule_kind: ScheduleKind,
    pub schedule_id: i64,
    pub original_date: NaiveDate,
    pub override_date: NaiveDate,
    pub amount: Decimal,
    pub description: Option<String>,
    pub is_deleted: bool,
}

impl OccurrenceOverride {
    pub fn from_row(row: &AnyRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            schedule_kind: ScheduleKind::from_stored(&text(row, "schedule_kind")?)?,
            schedule_id: row.try_get("schedule_id")?,
            original_date: date(row, "original_date")?,
            override_date: date(row, "override_date")?,
            amount: decimal(row, "amount", 2)?,
            description: row.try_get("description")?,
            is_deleted: flag(row, "is_deleted")?,
        })
    }
}
