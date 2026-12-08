ALTER TYPE schedulefrequency ADD VALUE IF NOT EXISTS 'ONE_TIME';
ALTER TABLE schedule_occurrence_overrides ADD COLUMN is_deleted BOOLEAN DEFAULT false NOT NULL;
CREATE TABLE investment_income_overrides (
    id SERIAL PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    income_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    is_deleted BOOLEAN DEFAULT false NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_investment_income_overrides_account_id ON investment_income_overrides (account_id);
CREATE INDEX ix_investment_income_overrides_income_date ON investment_income_overrides (income_date);
