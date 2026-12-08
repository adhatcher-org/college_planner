//! The ledger projection: scheduled deposits and expenses, balance adjustments and monthly income.

use std::cmp::Reverse;
use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde::Serialize;

use crate::db::Db;
use crate::error::ApiResult;
use crate::models::{
    ADJUSTMENT_COLUMNS, Account, BalanceAdjustment, INCOME_COLUMNS, IncomeOverride, OCCURRENCE_COLUMNS,
    OccurrenceOverride, SCHEDULE_COLUMNS, Schedule, ScheduleKind,
};
use crate::money::{add, money, monthly_rate, mul};
use crate::services::dates::{add_months, first_of_month, month_end};
use crate::services::recurrence::expand_schedule;

#[derive(Serialize)]
pub struct RegistryRow {
    pub ledger_sequence: i64,
    pub date: NaiveDate,
    pub description: String,
    #[serde(rename = "type")]
    pub row_type: &'static str,
    pub amount: Decimal,
    pub running_balance: Decimal,
    pub source_schedule_id: Option<i64>,
    pub source_schedule_kind: Option<ScheduleKind>,
    pub original_date: Option<NaiveDate>,
    pub override_id: Option<i64>,
}

#[derive(Serialize)]
pub struct RegistryGroup {
    pub period: String,
    pub is_partial_period: bool,
    pub total_deposits: Decimal,
    pub total_expenses: Decimal,
    pub total_investment_income: Decimal,
    pub ending_balance: Decimal,
}

#[derive(Serialize)]
pub struct RegistryResponse {
    pub rows: Vec<RegistryRow>,
    pub groups: Vec<RegistryGroup>,
    pub plan_status: &'static str,
}

pub struct RegistryParams {
    pub range_start: NaiveDate,
    pub range_end: NaiveDate,
    pub description: Option<String>,
    pub row_type: Option<String>,
    pub display_start_date: Option<NaiveDate>,
    pub grouping: String,
    pub sort: String,
}

/// A ledger entry before balances are applied.
struct Entry {
    date: NaiveDate,
    weight: u8,
    description: String,
    row_type: &'static str,
    amount: Decimal,
    source_schedule_id: Option<i64>,
    source_schedule_kind: Option<ScheduleKind>,
    original_date: Option<NaiveDate>,
    override_id: Option<i64>,
    target_balance: Option<Decimal>,
}

impl Entry {
    fn row(&self, ledger_sequence: i64, balance: Decimal) -> RegistryRow {
        RegistryRow {
            ledger_sequence,
            date: self.date,
            description: self.description.clone(),
            row_type: self.row_type,
            amount: self.amount,
            running_balance: money(balance),
            source_schedule_id: self.source_schedule_id,
            source_schedule_kind: self.source_schedule_kind,
            original_date: self.original_date,
            override_id: self.override_id,
        }
    }
}

pub async fn project_registry(db: &Db, account: &Account, params: &RegistryParams) -> ApiResult<RegistryResponse> {
    let (range_start, range_end) = (params.range_start, params.range_end);

    let sql =
        format!("SELECT {OCCURRENCE_COLUMNS} FROM schedule_occurrence_overrides WHERE account_id = $1 ORDER BY id");
    let mut overrides = HashMap::new();
    for row in db.fetch_all(db.query(sql).bind(account.id)).await? {
        let item = OccurrenceOverride::from_row(&row)?;
        overrides.insert(
            (item.schedule_kind.stored(), item.schedule_id, item.original_date),
            item,
        );
    }
    // Overrides can move an occurrence into the range from outside it.
    let expansion_start = overrides
        .values()
        .map(|o| o.original_date)
        .fold(range_start, NaiveDate::min);
    let expansion_end = overrides
        .values()
        .map(|o| o.original_date)
        .fold(range_end, NaiveDate::max);

    let mut entries = vec![Entry {
        date: range_start,
        weight: 0,
        description: "Opening balance".into(),
        row_type: "opening_balance",
        amount: Decimal::ZERO,
        source_schedule_id: None,
        source_schedule_kind: None,
        original_date: None,
        override_id: None,
        target_balance: None,
    }];

    for (kind, weight) in [(ScheduleKind::Deposit, 1), (ScheduleKind::Expense, 2)] {
        let sql = format!(
            "SELECT {SCHEDULE_COLUMNS} FROM {} WHERE account_id = $1 ORDER BY id",
            kind.table()
        );
        for row in db.fetch_all(db.query(sql).bind(account.id)).await? {
            let schedule = Schedule::from_row(&row)?;
            for occurrence in expand_schedule(&schedule, expansion_start, expansion_end)? {
                let item = overrides.get(&(kind.stored(), schedule.id, occurrence));
                if item.is_some_and(|o| o.is_deleted) {
                    continue;
                }
                let occurs_on = item.map_or(occurrence, |o| o.override_date);
                if occurs_on < range_start || occurs_on > range_end {
                    continue;
                }
                let amount = item.map_or(schedule.amount, |o| o.amount);
                let description = item.and_then(|o| o.description.clone()).filter(|d| !d.is_empty());
                entries.push(Entry {
                    date: occurs_on,
                    weight,
                    description: description.unwrap_or_else(|| schedule.description.clone()),
                    row_type: kind.api(),
                    // `ZERO - amount` rather than negation, so a zero amount is never shown as -0.00.
                    amount: if kind == ScheduleKind::Expense {
                        money(Decimal::ZERO - amount)
                    } else {
                        amount
                    },
                    source_schedule_id: Some(schedule.id),
                    source_schedule_kind: Some(kind),
                    original_date: Some(occurrence),
                    override_id: item.map(|o| o.id),
                    target_balance: None,
                });
            }
        }
    }

    let sql = format!(
        "SELECT {ADJUSTMENT_COLUMNS} FROM balance_adjustments \
         WHERE account_id = $1 AND adjustment_date >= $2::date AND adjustment_date <= $3::date ORDER BY id"
    );
    let query = db
        .query(sql)
        .bind(account.id)
        .bind(range_start.to_string())
        .bind(range_end.to_string());
    for row in db.fetch_all(query).await? {
        let adjustment = BalanceAdjustment::from_row(&row)?;
        entries.push(Entry {
            date: adjustment.adjustment_date,
            weight: 3,
            description: adjustment.description,
            row_type: "balance_adjustment",
            amount: Decimal::ZERO,
            source_schedule_id: None,
            source_schedule_kind: None,
            original_date: None,
            override_id: Some(adjustment.id),
            target_balance: Some(adjustment.balance),
        });
    }

    let sql = format!(
        "SELECT {INCOME_COLUMNS} FROM investment_income_overrides \
         WHERE account_id = $1 AND income_date >= $2::date AND income_date <= $3::date ORDER BY id"
    );
    let query = db
        .query(sql)
        .bind(account.id)
        .bind(range_start.to_string())
        .bind(range_end.to_string());
    let mut income_overrides = HashMap::new();
    for row in db.fetch_all(query).await? {
        let item = IncomeOverride::from_row(&row)?;
        income_overrides.insert(item.income_date, item);
    }

    // Stable, so entries that tie keep the order they were loaded in.
    entries.sort_by(|a, b| (a.date, a.weight, &a.description).cmp(&(b.date, b.weight, &b.description)));

    let mut balance = account.initial_balance;
    let rate = monthly_rate(account.expected_annual_return_rate)?;
    let mut rows: Vec<RegistryRow> = Vec::new();
    let mut sequence = 0;
    let mut next = 0;
    let mut current_month = first_of_month(range_start);

    while current_month <= first_of_month(range_end) {
        let period_end = month_end(current_month)?.min(range_end);
        while next < entries.len() && entries[next].date <= period_end {
            let entry = &entries[next];
            next += 1;
            if entry.date < current_month {
                continue;
            }
            balance = match entry.target_balance {
                Some(target) => target,
                None => add(balance, entry.amount)?,
            };
            sequence += 1;
            rows.push(entry.row(sequence, balance));
        }

        let income_override = income_overrides.get(&period_end);
        // Projected income is skipped for a partial first month unless one was entered by hand.
        let full_month = range_start.day() == 1 || current_month > first_of_month(range_start);
        let deleted = income_override.is_some_and(|o| o.is_deleted);
        if period_end >= range_start && (full_month || income_override.is_some()) && !deleted {
            let income = match income_override {
                Some(item) => money(item.amount),
                None => money(mul(balance.max(Decimal::ZERO), rate)?),
            };
            if !income.is_zero() || income_override.is_some() {
                balance = add(balance, income)?;
                sequence += 1;
                rows.push(RegistryRow {
                    ledger_sequence: sequence,
                    date: period_end,
                    description: income_override
                        .map_or_else(|| "Projected investment income".into(), |o| o.description.clone()),
                    row_type: "investment_income",
                    amount: income,
                    running_balance: money(balance),
                    source_schedule_id: None,
                    source_schedule_kind: None,
                    original_date: None,
                    override_id: income_override.map(|o| o.id),
                });
            }
        }
        current_month = add_months(current_month, 1)?;
    }

    // Plan status covers the whole projection, not just the rows being displayed.
    let plan_status = plan_status(&rows);
    if let Some(cutoff) = params.display_start_date {
        rows.retain(|row| row.date >= cutoff);
    }
    if let Some(needle) = params.description.as_deref().filter(|d| !d.is_empty()) {
        let needle = needle.to_lowercase();
        rows.retain(|row| row.description.to_lowercase().contains(&needle));
    }
    if let Some(row_type) = params.row_type.as_deref().filter(|t| !t.is_empty()) {
        rows.retain(|row| row.row_type == row_type);
    }
    if !params.grouping.is_empty() && params.grouping != "none" {
        let cutoff = params.display_start_date.filter(|d| *d >= range_start);
        let groups = group_rows(&rows, &params.grouping, cutoff)?;
        return Ok(RegistryResponse {
            rows: Vec::new(),
            groups,
            plan_status,
        });
    }

    sort_rows(&mut rows, &params.sort);
    Ok(RegistryResponse {
        rows,
        groups: Vec::new(),
        plan_status,
    })
}

fn plan_status(rows: &[RegistryRow]) -> &'static str {
    let negative = |row: &RegistryRow| row.running_balance < Decimal::ZERO;
    let Some(first) = rows.iter().position(|row| row.row_type == "expense") else {
        return if rows.iter().any(negative) {
            "Short Fall"
        } else {
            "Successful"
        };
    };
    let last = rows.iter().rposition(|row| row.row_type == "expense").unwrap_or(first);
    if rows[first].running_balance <= Decimal::ZERO {
        "Loans Required"
    } else if rows[first + 1..(last + 1).max(first + 1)].iter().any(negative) {
        "Short Fall"
    } else {
        "Successful"
    }
}

fn sort_rows(rows: &mut [RegistryRow], sort: &str) {
    let only = |row: &RegistryRow, kind: &str| {
        if row.row_type == kind {
            row.amount.abs()
        } else {
            Decimal::ZERO
        }
    };
    match sort {
        "date_asc" => rows.sort_by_key(|row| (row.date, row.ledger_sequence)),
        "deposit" => rows.sort_by_key(|row| Reverse(only(row, "deposit"))),
        "expense" => rows.sort_by_key(|row| Reverse(only(row, "expense"))),
        "description" => rows.sort_by_key(|row| row.description.to_lowercase()),
        _ => rows.sort_by_key(|row| Reverse((row.date, row.ledger_sequence))),
    }
}

fn period_key(value: NaiveDate, grouping: &str) -> String {
    match grouping {
        "year" => value.year().to_string(),
        "quarter" => format!("Q{} {}", value.month0() / 3 + 1, value.year()),
        _ => value.format("%b %Y").to_string(),
    }
}

fn period_bounds(value: NaiveDate, grouping: &str) -> ApiResult<(NaiveDate, NaiveDate)> {
    let first_month = match grouping {
        "year" => 1,
        "quarter" => value.month0() / 3 * 3 + 1,
        _ => value.month(),
    };
    let months = match grouping {
        "year" => 12,
        "quarter" => 3,
        _ => 1,
    };
    let start = crate::services::dates::clamped(value.year(), first_month.into(), 1)?;
    Ok((start, month_end(add_months(start, months - 1)?)?))
}

fn group_rows(rows: &[RegistryRow], grouping: &str, cutoff: Option<NaiveDate>) -> ApiResult<Vec<RegistryGroup>> {
    // Rows arrive in ledger order, so each period is one contiguous run.
    let mut groups = Vec::new();
    for period_rows in rows.chunk_by(|a, b| period_key(a.date, grouping) == period_key(b.date, grouping)) {
        let (start, end) = period_bounds(period_rows[0].date, grouping)?;
        let mut totals = [Decimal::ZERO; 3];
        for row in period_rows {
            let index = match row.row_type {
                "deposit" => 0,
                "expense" => 1,
                "investment_income" => 2,
                _ => continue,
            };
            let value = if index == 1 { row.amount.abs() } else { row.amount };
            totals[index] = add(totals[index], value)?;
        }
        groups.push(RegistryGroup {
            period: period_key(period_rows[0].date, grouping),
            is_partial_period: cutoff.is_some_and(|c| start < c && c <= end),
            total_deposits: money(totals[0]),
            total_expenses: money(totals[1]),
            total_investment_income: money(totals[2]),
            ending_balance: period_rows[period_rows.len() - 1].running_balance,
        });
    }
    Ok(groups)
}
