CREATE TYPE schedulekind AS ENUM ('DEPOSIT', 'EXPENSE');
CREATE TABLE balance_adjustments (
    id SERIAL PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    adjustment_date DATE NOT NULL,
    balance NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255) NOT NULL,
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_balance_adjustments_account_id ON balance_adjustments (account_id);
CREATE TABLE schedule_occurrence_overrides (
    id SERIAL PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES college_accounts (id),
    schedule_kind schedulekind NOT NULL,
    schedule_id INTEGER NOT NULL,
    original_date DATE NOT NULL,
    override_date DATE NOT NULL,
    amount NUMERIC(12, 2) NOT NULL,
    description VARCHAR(255),
    created_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL,
    updated_at TIMESTAMP WITHOUT TIME ZONE DEFAULT now() NOT NULL
);
CREATE INDEX ix_schedule_occurrence_overrides_account_id ON schedule_occurrence_overrides (account_id);
CREATE INDEX ix_schedule_occurrence_overrides_schedule_kind ON schedule_occurrence_overrides (schedule_kind);
CREATE INDEX ix_schedule_occurrence_overrides_schedule_id ON schedule_occurrence_overrides (schedule_id);
CREATE INDEX ix_schedule_occurrence_overrides_original_date ON schedule_occurrence_overrides (original_date);
