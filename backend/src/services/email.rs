use std::time::Duration;

use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};

use crate::config::Settings;
use crate::error::{ApiError, ApiResult};
use crate::logging;

pub async fn send_password_reset_email(settings: &Settings, to: &str, token: &str) -> ApiResult<()> {
    if settings.smtp_host.is_empty() {
        logging::log(
            "INFO",
            "college_planner.email",
            "password reset token created; smtp disabled",
            &[],
        );
        return Ok(());
    }

    let internal = |e: &dyn std::fmt::Display| ApiError::Internal(format!("email failed: {e}"));
    let message = Message::builder()
        .subject("College Planner password reset")
        .from(settings.smtp_from_email.parse().map_err(|e| internal(&e))?)
        .to(to.parse().map_err(|e| internal(&e))?)
        .body(format!("Use this password reset token: {token}"))
        .map_err(|e| internal(&e))?;

    let mut builder = SmtpTransport::starttls_relay(&settings.smtp_host)
        .map_err(|e| internal(&e))?
        .port(settings.smtp_port)
        .timeout(Some(Duration::from_secs(10)));
    if !settings.smtp_username.is_empty() {
        builder = builder.credentials(Credentials::new(
            settings.smtp_username.clone(),
            settings.smtp_password.clone(),
        ));
    }
    let mailer = builder.build();

    tokio::task::spawn_blocking(move || mailer.send(&message))
        .await
        .map_err(|e| internal(&e))?
        .map_err(|e| internal(&e))?;
    Ok(())
}
