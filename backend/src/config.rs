//! Settings come from environment variables first, then from settings files where they exist.
//! `/config/.env` is where a container deployment mounts its file; `.env` in the working
//! directory is for local development. `APP_ENV_FILE` names one file and replaces both.

use std::collections::HashMap;
use std::path::PathBuf;

pub const DEFAULT_ENV_FILES: [&str; 2] = [".env", "/config/.env"];

/// The built-in default and the example placeholder, which must never sign tokens in production.
const INSECURE_SECRET_KEYS: [&str; 2] = [
    "dev-secret-change-me-for-local-use-only",
    "replace-with-a-long-random-secret",
];

#[derive(Clone, Debug)]
pub struct Settings {
    pub app_env: String,
    pub app_secret_key: String,
    pub database_url: String,
    pub admin_email: String,
    pub admin_initial_password: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from_email: String,
    pub ollama_base_url: Option<String>,
    pub ollama_model: String,
    pub brave_search_api_key: String,
    pub brave_search_base_url: String,
    pub log_dir: String,
    pub cors_allowed_origins: Vec<String>,
    pub access_token_minutes: i64,
    pub password_reset_minutes: i64,
}

/// Return the settings files to read, failing loudly on a file that is named but unusable.
pub fn resolve_env_files(env: &HashMap<String, String>) -> Result<Vec<PathBuf>, String> {
    let explicit = env.get("APP_ENV_FILE").map(|v| v.trim()).filter(|v| !v.is_empty());
    let candidates: Vec<PathBuf> = match explicit {
        Some(path) => vec![PathBuf::from(path)],
        None => DEFAULT_ENV_FILES.iter().map(PathBuf::from).collect(),
    };
    let mut usable = Vec::new();
    for path in candidates {
        let shown = path.display().to_string();
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(format!(
                    "Settings file {shown} cannot be reached by this user. Check the permissions of the file and of the folders above it."
                ));
            }
            Err(_) if explicit.is_some() => {
                return Err(format!("APP_ENV_FILE is set to {shown}, but no file exists there."));
            }
            Err(_) => continue,
            Ok(meta) if !meta.is_file() => {
                if explicit.is_some() {
                    return Err(format!("APP_ENV_FILE is set to {shown}, but that is not a file."));
                }
                continue;
            }
            Ok(_) => {}
        }
        if std::fs::File::open(&path).is_err() {
            return Err(format!(
                "Settings file {shown} exists but cannot be read by this user. Make it readable by the container user, e.g. chown it to that uid and chmod 600."
            ));
        }
        usable.push(path);
    }
    Ok(usable)
}

/// Expand `${NAME}` and `${NAME:-default}`. A bare `$NAME` is left alone, as passwords may contain `$`.
fn interpolate(value: &str, file: &HashMap<String, String>, env: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start + 2..].find('}') else { break };
        out.push_str(&rest[..start]);
        let inner = &rest[start + 2..start + 2 + len];
        let (name, default) = inner.split_once(":-").unwrap_or((inner, ""));
        let found = file
            .get(&name.to_ascii_uppercase())
            .or_else(|| env.get(&name.to_ascii_uppercase()));
        out.push_str(found.map(String::as_str).unwrap_or(default));
        rest = &rest[start + 3 + len..];
    }
    out.push_str(rest);
    out
}

/// Parse one `.env` file. Keys are upper-cased because setting names are case-insensitive.
pub fn parse_env_file(text: &str, env: &HashMap<String, String>) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let raw = raw.trim_start();
        let value = if let Some(body) = raw.strip_prefix('\'') {
            let end = body.find('\'').unwrap_or(body.len());
            interpolate(&body[..end], &values, env)
        } else if let Some(body) = raw.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = body.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some(other @ ('"' | '\\' | '\'')) => out.push(other),
                        Some(other) => {
                            out.push('\\');
                            out.push(other);
                        }
                        None => out.push('\\'),
                    },
                    other => out.push(other),
                }
            }
            interpolate(&out, &values, env)
        } else {
            let end = raw
                .char_indices()
                .find(|&(i, c)| c == '#' && raw[..i].ends_with(char::is_whitespace))
                .map(|(i, _)| i);
            interpolate(raw[..end.unwrap_or(raw.len())].trim_end(), &values, env)
        };
        values.insert(key.trim().to_ascii_uppercase(), value);
    }
    values
}

/// Accept a comma-separated list or a JSON list of origins.
pub fn parse_origins(value: &str) -> Result<Vec<String>, String> {
    let text = value.trim();
    let items: Vec<String> = if text.starts_with('[') {
        serde_json::from_str(text)
            .map_err(|_| "CORS_ALLOWED_ORIGINS must be a valid JSON list of strings".to_string())?
    } else {
        text.split(',').map(str::to_string).collect()
    };
    Ok(items
        .iter()
        .map(|o| o.trim().to_string())
        .filter(|o| !o.is_empty())
        .collect())
}

impl Settings {
    /// Load from the process environment and the settings files.
    pub fn load() -> Result<Self, String> {
        let env: HashMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?.to_ascii_uppercase(), v.into_string().ok()?)))
            .collect();
        let files = resolve_env_files(&env)?;
        Self::from_sources(&env, &files)
    }

    /// Environment variables override files; later files override earlier ones.
    pub fn from_sources(env: &HashMap<String, String>, files: &[PathBuf]) -> Result<Self, String> {
        let mut values = HashMap::new();
        for path in files {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("Settings file {} could not be read: {e}", path.display()))?;
            values.extend(parse_env_file(&text, env));
        }
        values.extend(env.clone());

        let get = |key: &str, default: &str| values.get(key).cloned().unwrap_or_else(|| default.to_string());
        // Error messages name the setting and never echo its value, which may be a secret.
        let number = |key: &str, default: i64| -> Result<i64, String> {
            values.get(key).map_or(Ok(default), |v| {
                v.trim().parse().map_err(|_| format!("{key} must be a whole number"))
            })
        };
        let url = |key: &str, value: String| -> Result<String, String> {
            let lower = value.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                Ok(value)
            } else {
                Err(format!("{key} must be an http or https URL"))
            }
        };

        let ollama = get("OLLAMA_BASE_URL", "");
        let settings = Settings {
            app_env: get("APP_ENV", "development"),
            app_secret_key: get("APP_SECRET_KEY", INSECURE_SECRET_KEYS[0]),
            database_url: get("DATABASE_URL", "sqlite:///./college_planner.db"),
            admin_email: get("ADMIN_EMAIL", "admin@example.com"),
            admin_initial_password: get("ADMIN_INITIAL_PASSWORD", "ChangeM3!"),
            smtp_host: get("SMTP_HOST", ""),
            smtp_port: u16::try_from(number("SMTP_PORT", 587)?).map_err(|_| "SMTP_PORT is out of range".to_string())?,
            smtp_username: get("SMTP_USERNAME", ""),
            smtp_password: get("SMTP_PASSWORD", ""),
            smtp_from_email: get("SMTP_FROM_EMAIL", "college-planner@example.com"),
            ollama_base_url: if ollama.is_empty() {
                None
            } else {
                Some(url("OLLAMA_BASE_URL", ollama)?)
            },
            ollama_model: get("OLLAMA_MODEL", "llama3.1"),
            brave_search_api_key: get("BRAVE_SEARCH_API_KEY", ""),
            brave_search_base_url: url(
                "BRAVE_SEARCH_BASE_URL",
                get(
                    "BRAVE_SEARCH_BASE_URL",
                    "https://api.search.brave.com/res/v1/web/search",
                ),
            )?,
            log_dir: get("LOG_DIR", "/logs"),
            cors_allowed_origins: parse_origins(&get("CORS_ALLOWED_ORIGINS", "http://localhost:5173"))?,
            access_token_minutes: number("ACCESS_TOKEN_MINUTES", 60 * 24)?,
            password_reset_minutes: number("PASSWORD_RESET_MINUTES", 30)?,
        };
        settings.require_production_settings()?;
        Ok(settings)
    }

    /// Refuse to run in production on development defaults, e.g. when the settings file is missing.
    fn require_production_settings(&self) -> Result<(), String> {
        if !self.app_env.trim().eq_ignore_ascii_case("production") {
            return Ok(());
        }
        let mut problems = Vec::new();
        if self.database_url.starts_with("sqlite") {
            problems.push("DATABASE_URL points at SQLite; set it to the PostgreSQL URL");
        }
        if INSECURE_SECRET_KEYS.contains(&self.app_secret_key.as_str()) {
            problems.push("APP_SECRET_KEY is missing or still a placeholder");
        }
        if problems.is_empty() {
            return Ok(());
        }
        Err(format!(
            "APP_ENV=production, but {}. Check that the settings file is mounted (APP_ENV_FILE, or /config/.env in the container) or that these environment variables are set.",
            problems.join("; ")
        ))
    }
}
