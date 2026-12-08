use std::collections::HashMap;
use std::path::PathBuf;

use college_planner::config::{DEFAULT_ENV_FILES, Settings, parse_env_file, resolve_env_files};

const PRODUCTION: [(&str, &str); 4] = [
    ("APP_ENV", "production"),
    (
        "DATABASE_URL",
        "postgresql+psycopg://college_planner:pw@postgresql:5432/college_planner",
    ),
    ("APP_SECRET_KEY", "a-real-secret-from-the-operator"),
    ("ADMIN_INITIAL_PASSWORD", "a-real-admin-password"),
];

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cp-config-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, pairs: &[(&str, &str)]) -> PathBuf {
        let path = self.0.join("app.env");
        let text: String = pairs.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn default_env_files_include_the_config_mount() {
    assert!(DEFAULT_ENV_FILES.contains(&"/config/.env"));
}

#[test]
fn explicit_env_file_is_loaded_and_environment_wins() {
    let dir = TempDir::new();
    let mut pairs = PRODUCTION.to_vec();
    pairs.push(("SMTP_HOST", "\"smtp.example.com\""));
    let path = dir.file(&pairs);
    let named = env(&[("APP_ENV_FILE", path.to_str().unwrap())]);
    let files = resolve_env_files(&named).unwrap();
    let settings = Settings::from_sources(&named, &files).unwrap();
    assert_eq!(settings.app_env, "production");
    assert_eq!(settings.smtp_host, "smtp.example.com");

    let mut overridden = named.clone();
    overridden.insert("SMTP_HOST".into(), "from-environment".into());
    assert_eq!(
        Settings::from_sources(&overridden, &files).unwrap().smtp_host,
        "from-environment"
    );
}

#[test]
fn explicit_env_file_must_exist_and_be_a_file() {
    let dir = TempDir::new();
    let missing = dir.0.join("missing.env");
    let error = resolve_env_files(&env(&[("APP_ENV_FILE", missing.to_str().unwrap())])).unwrap_err();
    assert!(error.contains("missing.env"));
    let error = resolve_env_files(&env(&[("APP_ENV_FILE", dir.0.to_str().unwrap())])).unwrap_err();
    assert!(error.contains("not a file"));
}

#[test]
fn development_allows_defaults() {
    let settings = Settings::from_sources(&env(&[]), &[]).unwrap();
    assert_eq!(settings.app_env, "development");
    assert!(settings.database_url.starts_with("sqlite"));
}

#[test]
fn production_rejects_defaults_without_echoing_secrets() {
    assert!(Settings::from_sources(&env(&PRODUCTION), &[]).is_ok());
    for (key, value) in [
        ("DATABASE_URL", "sqlite:///./college_planner.db"),
        ("APP_SECRET_KEY", "dev-secret-change-me-for-local-use-only"),
        ("APP_SECRET_KEY", "replace-with-a-long-random-secret"),
    ] {
        let mut values = env(&PRODUCTION);
        values.insert(key.into(), value.into());
        assert!(Settings::from_sources(&values, &[]).unwrap_err().contains(key));
    }
    let bare = env(&[("APP_ENV", "production"), ("SMTP_PASSWORD", "smtp-secret-value")]);
    let error = Settings::from_sources(&bare, &[]).unwrap_err();
    for expected in ["DATABASE_URL", "APP_SECRET_KEY", "/config/.env"] {
        assert!(error.contains(expected));
    }
    assert!(!error.contains("smtp-secret-value"));
}

#[test]
fn cors_origins_from_file_and_environment() {
    let both = ["http://localhost:5173", "https://cp.example.com"];
    let cases: [(&str, &[&str]); 5] = [
        ("http://localhost:5173,https://cp.example.com", &both),
        (" http://localhost:5173 , https://cp.example.com ,", &both),
        ("[\"http://localhost:5173\",\"https://cp.example.com\"]", &both),
        ("https://cp.example.com", &["https://cp.example.com"]),
        ("", &[]),
    ];
    for (raw, expected) in cases {
        let from_env = Settings::from_sources(&env(&[("CORS_ALLOWED_ORIGINS", raw)]), &[]).unwrap();
        assert_eq!(from_env.cors_allowed_origins, expected, "environment: {raw}");
        let dir = TempDir::new();
        let path = dir.file(&[("CORS_ALLOWED_ORIGINS", raw)]);
        let from_file = Settings::from_sources(&env(&[]), &[path]).unwrap();
        assert_eq!(from_file.cors_allowed_origins, expected, "file: {raw}");
    }
    let broken = env(&[("CORS_ALLOWED_ORIGINS", "[\"http://localhost:5173\",")]);
    assert!(
        Settings::from_sources(&broken, &[])
            .unwrap_err()
            .contains("CORS_ALLOWED_ORIGINS")
    );
}

#[test]
fn env_file_values_keep_dollar_signs_and_hashes() {
    let text = "A=pa$word\nB='x # y'\nC=abc#def\nD=abc # comment\nexport E=${A}-${MISSING:-none}\n";
    let values = parse_env_file(text, &env(&[]));
    let read = |key: &str| values[key].as_str();
    assert_eq!(
        [read("A"), read("B"), read("C"), read("D"), read("E")],
        ["pa$word", "x # y", "abc#def", "abc", "pa$word-none"]
    );
}

#[test]
fn env_example_loads() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.env.example");
    let values = env(&[("APP_SECRET_KEY", "a-real-secret-from-the-operator")]);
    let settings = Settings::from_sources(&values, &[example]).unwrap();
    assert_eq!(
        settings.cors_allowed_origins,
        ["http://localhost:5173", "http://localhost:8000"]
    );
}
