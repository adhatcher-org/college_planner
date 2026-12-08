//! One connection pool for PostgreSQL (production) or SQLite (development and tests).
//!
//! SQL is written with PostgreSQL parameter casts (`$1::date`), which are removed for SQLite.
//! Reads cast every column to TEXT or BIGINT so that both drivers decode them the same way.
//! The schema and the `alembic_version` bookkeeping match the previous Alembic migrations, so an
//! existing database keeps working.

use std::time::Duration;

use sqlx::any::{Any, AnyArguments, AnyPoolOptions, AnyRow};
use sqlx::query::Query;
use sqlx::{AnyPool, AssertSqlSafe, Row};

#[derive(Clone)]
pub struct Db {
    pub pool: AnyPool,
    pub postgres: bool,
}

pub type SqlQuery = Query<'static, Any, AnyArguments>;

/// Translate a SQLAlchemy-style URL into the form sqlx accepts.
pub fn driver_url(url: &str) -> Result<(String, bool), String> {
    if let Some((scheme, rest)) = url.split_once("://") {
        if scheme == "postgresql" || scheme == "postgres" || scheme.starts_with("postgresql+") {
            return Ok((format!("postgres://{rest}"), true));
        }
        if scheme.starts_with("sqlite") {
            let path = rest.strip_prefix('/').unwrap_or(rest);
            if path.is_empty() || path == ":memory:" {
                return Ok(("sqlite::memory:".into(), false));
            }
            return Ok((format!("sqlite:{path}?mode=rwc"), false));
        }
    }
    Err("DATABASE_URL must be a postgresql:// or sqlite:/// URL".into())
}

fn without_casts(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ':' && chars.peek() == Some(&':') {
            chars.next();
            while chars.peek().is_some_and(|n| n.is_ascii_alphanumeric() || *n == '_') {
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl Db {
    pub async fn connect(database_url: &str) -> Result<Self, String> {
        sqlx::any::install_default_drivers();
        let (url, postgres) = driver_url(database_url)?;
        let mut options = AnyPoolOptions::new().max_connections(if postgres { 15 } else { 5 });
        if url == "sqlite::memory:" {
            // An in-memory database lives only as long as its single connection.
            options = options
                .max_connections(1)
                .min_connections(1)
                .idle_timeout(None::<Duration>)
                .max_lifetime(None::<Duration>);
        }
        let pool = options
            .connect(&url)
            .await
            .map_err(|e| format!("could not connect to the database: {e}"))?;
        Ok(Self { pool, postgres })
    }

    pub fn query(&self, sql: impl Into<String>) -> SqlQuery {
        let sql = sql.into();
        let sql = if self.postgres { sql } else { without_casts(&sql) };
        // Every statement is assembled from constants in this crate; user input is only ever bound.
        sqlx::query(AssertSqlSafe(sql))
    }

    pub async fn fetch_all(&self, query: SqlQuery) -> Result<Vec<AnyRow>, sqlx::Error> {
        query.fetch_all(&self.pool).await
    }

    pub async fn fetch_optional(&self, query: SqlQuery) -> Result<Option<AnyRow>, sqlx::Error> {
        query.fetch_optional(&self.pool).await
    }

    pub async fn execute(&self, query: SqlQuery) -> Result<(), sqlx::Error> {
        query.execute(&self.pool).await.map(|_| ())
    }

    /// Run an `INSERT ... RETURNING CAST(id AS BIGINT)` statement.
    pub async fn insert(&self, query: SqlQuery) -> Result<i64, sqlx::Error> {
        query.fetch_one(&self.pool).await?.try_get(0)
    }

    pub async fn migrate(&self) -> Result<(), String> {
        let result = if self.postgres {
            self.migrate_postgres().await
        } else {
            self.migrate_sqlite().await
        };
        result.map_err(|e| format!("database migration failed: {e}"))
    }

    async fn migrate_postgres(&self) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        // Serialise concurrent starts; the lock is released when the transaction ends.
        sqlx::raw_sql("SELECT CAST(pg_advisory_xact_lock(724011) AS TEXT)")
            .execute(&mut *tx)
            .await?;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS alembic_version (version_num VARCHAR(32) NOT NULL, \
             CONSTRAINT alembic_version_pkc PRIMARY KEY (version_num))",
        )
        .execute(&mut *tx)
        .await?;
        let current: Option<String> = sqlx::query("SELECT CAST(version_num AS TEXT) FROM alembic_version")
            .fetch_optional(&mut *tx)
            .await?
            .map(|row| row.try_get(0))
            .transpose()?;
        let applied = match current.as_deref() {
            None => 0,
            Some(version) => match MIGRATIONS.iter().position(|(name, _)| *name == version) {
                Some(index) => index + 1,
                None => return Err(sqlx::Error::Protocol(format!("unknown schema revision {version}"))),
            },
        };
        for (name, sql) in &MIGRATIONS[applied..] {
            sqlx::raw_sql(*sql).execute(&mut *tx).await?;
            sqlx::raw_sql("DELETE FROM alembic_version").execute(&mut *tx).await?;
            sqlx::query("INSERT INTO alembic_version (version_num) VALUES ($1)")
                .bind(*name)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await
    }

    async fn migrate_sqlite(&self) -> Result<(), sqlx::Error> {
        sqlx::raw_sql(SQLITE_SCHEMA).execute(&self.pool).await?;
        // Additive fixes for development databases created before these columns existed.
        for table in ["schedule_occurrence_overrides", "investment_income_overrides"] {
            let sql = format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = 'is_deleted'");
            let found: i64 = sqlx::query(AssertSqlSafe(sql))
                .fetch_one(&self.pool)
                .await?
                .try_get(0)?;
            if found == 0 {
                let sql = format!("ALTER TABLE {table} ADD COLUMN is_deleted BOOLEAN NOT NULL DEFAULT 0");
                sqlx::raw_sql(AssertSqlSafe(sql)).execute(&self.pool).await?;
            }
        }
        Ok(())
    }
}

const MIGRATIONS: [(&str, &str); 3] = [
    ("0001_initial", include_str!("../migrations/0001_initial.sql")),
    (
        "0002_bal_and_occ_overrides",
        include_str!("../migrations/0002_bal_and_occ_overrides.sql"),
    ),
    ("0003_inv_income", include_str!("../migrations/0003_inv_income.sql")),
];

const SQLITE_SCHEMA: &str = include_str!("../migrations/sqlite_schema.sql");
