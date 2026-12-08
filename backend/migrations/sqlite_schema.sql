CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    email VARCHAR(320) NOT NULL,
    first_name VARCHAR(100) NOT NULL,
    last_name VARCHAR(100) NOT NULL,
    password_hash VARCHAR(500) NOT NULL,
    role VARCHAR(5) NOT NULL,
    force_password_reset BOOLEAN NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS ix_users_email ON users (email);
CREATE TABLE IF NOT EXISTS children (
    id INTEGER PRIMARY KEY,
    owner_id INTEGER NOT NULL REFERENCES users (id),
    first_name VARCHAR(100) NOT NULL,
    college_start_date DATE NOT NULL,
    college_end_date DATE NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_children_owner_id ON children (owner_id);
CREATE TABLE IF NOT EXISTS college_accounts (
    id INTEGER PRIMARY KEY,
    child_id INTEGER NOT NULL REFERENCES children (id),
    initial_balance NUMERIC(12, 2) NOT NULL,
    expected_annual_return_rate NUMERIC(8, 5) NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS ix_college_accounts_child_id ON college_accounts (child_id);
CREATE TABLE IF NOT EXISTS deposit_schedules (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    start_date DATE NOT NULL,
    end_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    frequency VARCHAR(15) NOT NULL,
    recurrence JSON NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_deposit_schedules_account_id ON deposit_schedules (account_id);
CREATE TABLE IF NOT EXISTS expense_schedules (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    start_date DATE NOT NULL,
    end_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    frequency VARCHAR(15) NOT NULL,
    recurrence JSON NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_expense_schedules_account_id ON expense_schedules (account_id);
CREATE TABLE IF NOT EXISTS forecast_scenarios (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    yearly_college_cost NUMERIC(12, 2) NOT NULL,
    existing_savings NUMERIC(12, 2) NOT NULL,
    one_time_contributions JSON NOT NULL,
    yearly_contribution NUMERIC(12, 2) NOT NULL,
    expected_annual_return_rate NUMERIC(8, 5) NOT NULL,
    recommended_monthly_contribution NUMERIC(12, 2) NOT NULL,
    user_selected_monthly_contribution NUMERIC(12, 2) NOT NULL,
    projected_shortfall NUMERIC(12, 2) NOT NULL,
    commentary TEXT NOT NULL,
    citations JSON NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_forecast_scenarios_account_id ON forecast_scenarios (account_id);
CREATE TABLE IF NOT EXISTS password_reset_tokens (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id),
    token_hash VARCHAR(500) NOT NULL,
    expires_at DATETIME NOT NULL,
    used_at DATETIME,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_password_reset_tokens_user_id ON password_reset_tokens (user_id);
CREATE INDEX IF NOT EXISTS ix_password_reset_tokens_token_hash ON password_reset_tokens (token_hash);
CREATE TABLE IF NOT EXISTS balance_adjustments (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    adjustment_date DATE NOT NULL,
    balance NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_balance_adjustments_account_id ON balance_adjustments (account_id);
CREATE TABLE IF NOT EXISTS schedule_occurrence_overrides (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    schedule_kind VARCHAR(7) NOT NULL,
    schedule_id INTEGER NOT NULL,
    original_date DATE NOT NULL,
    override_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255),
    is_deleted BOOLEAN NOT NULL DEFAULT 0,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_schedule_occurrence_overrides_account_id ON schedule_occurrence_overrides (account_id);
CREATE INDEX IF NOT EXISTS ix_schedule_occurrence_overrides_schedule_kind ON schedule_occurrence_overrides (schedule_kind);
CREATE INDEX IF NOT EXISTS ix_schedule_occurrence_overrides_schedule_id ON schedule_occurrence_overrides (schedule_id);
CREATE INDEX IF NOT EXISTS ix_schedule_occurrence_overrides_original_date ON schedule_occurrence_overrides (original_date);
CREATE TABLE IF NOT EXISTS investment_income_overrides (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    income_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    is_deleted BOOLEAN DEFAULT 0 NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_investment_income_overrides_account_id ON investment_income_overrides (account_id);
CREATE INDEX IF NOT EXISTS ix_investment_income_overrides_income_date ON investment_income_overrides (income_date);
