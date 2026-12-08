CREATE TYPE userrole AS ENUM ('ADMIN', 'USER');
CREATE TYPE schedulefrequency AS ENUM ('MONTHLY', 'EVERY_TWO_WEEKS', 'SEMI_MONTHLY', 'QUARTERLY', 'YEARLY', 'SEMI_YEARLY');
CREATE TABLE users (
    id SERIAL PRIMARY KEY,
    email VARCHAR(320) NOT NULL,
    first_name VARCHAR(100) NOT NULL,
    last_name VARCHAR(100) NOT NULL,
    password_hash VARCHAR(500) NOT NULL,
    role userrole NOT NULL,
    force_password_reset BOOLEAN NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE UNIQUE INDEX ix_users_email ON users (email);
CREATE TABLE children (
    id SERIAL PRIMARY KEY,
    owner_id INTEGER NOT NULL REFERENCES users (id),
    first_name VARCHAR(100) NOT NULL,
    college_start_date DATE NOT NULL,
    college_end_date DATE NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_children_owner_id ON children (owner_id);
CREATE TABLE college_accounts (
    id SERIAL PRIMARY KEY,
    child_id INTEGER NOT NULL REFERENCES children (id),
    initial_balance NUMERIC(12, 2) NOT NULL,
    expected_annual_return_rate NUMERIC(8, 5) NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE UNIQUE INDEX ix_college_accounts_child_id ON college_accounts (child_id);
CREATE TABLE deposit_schedules (
    id SERIAL PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    start_date DATE NOT NULL,
    end_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    frequency schedulefrequency NOT NULL,
    recurrence JSON NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_deposit_schedules_account_id ON deposit_schedules (account_id);
CREATE TABLE expense_schedules (
    id SERIAL PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    start_date DATE NOT NULL,
    end_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    frequency schedulefrequency NOT NULL,
    recurrence JSON NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_expense_schedules_account_id ON expense_schedules (account_id);
CREATE TABLE forecast_scenarios (
    id SERIAL PRIMARY KEY,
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
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_forecast_scenarios_account_id ON forecast_scenarios (account_id);
CREATE TABLE password_reset_tokens (
    id SERIAL PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id),
    token_hash VARCHAR(500) NOT NULL,
    expires_at TIMESTAMP WITHOUT TIME ZONE NOT NULL,
    used_at TIMESTAMP WITHOUT TIME ZONE,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_password_reset_tokens_user_id ON password_reset_tokens (user_id);
CREATE INDEX ix_password_reset_tokens_token_hash ON password_reset_tokens (token_hash);
