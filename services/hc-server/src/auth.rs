use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{StatusCode, header::AUTHORIZATION},
    middleware::Next,
    response::Response,
};
use subtle::ConstantTimeEq;

pub const MIN_TOKEN_LEN: usize = 32;
pub const MAX_FAILURES: u32 = 20;
const WINDOW: Duration = Duration::from_secs(60);

pub struct Auth {
    token: String,
    failures: Mutex<(Instant, u32)>,
}

impl Auth {
    pub fn new(token: &str) -> Result<Self, String> {
        if token.len() < MIN_TOKEN_LEN {
            return Err(format!(
                "HC_TOKEN must have at least {MIN_TOKEN_LEN} characters"
            ));
        }
        Ok(Self {
            token: token.to_owned(),
            failures: Mutex::new((Instant::now(), 0)),
        })
    }

    /// Behind frp every client has the same address, so failures are counted
    /// together. The right token always passes: strangers cannot lock the
    /// owner out.
    fn check(&self, given: &str) -> Result<(), StatusCode> {
        if bool::from(given.as_bytes().ct_eq(self.token.as_bytes())) {
            return Ok(());
        }
        let mut failures = self.failures.lock().expect("failures");
        if failures.0.elapsed() >= WINDOW {
            *failures = (Instant::now(), 0);
        }
        failures.1 = failures.1.saturating_add(1);
        if failures.1 > MAX_FAILURES {
            Err(StatusCode::TOO_MANY_REQUESTS)
        } else {
            Err(StatusCode::UNAUTHORIZED)
        }
    }
}

pub async fn require_token(
    State(auth): State<Arc<Auth>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let given = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    auth.check(given)?;
    Ok(next.run(request).await)
}
