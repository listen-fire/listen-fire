//! The numbers an operator sets for the tokens listen-fire makes from a key (a
//! `jwtBearer` credential), read once at start, as crate::request_gate reads its own.

use crate::segment::{DeploymentNumber, positive_whole_of};

/// How many answer fields a `jwtBearer` declaration may keep beside the token.
pub const MOST_KEPT_FIELDS_ENV: &str = "LF_TOKEN_MOST_KEPT_FIELDS";
/// Salesforce keeps one (`instance_url`); none of the vendors the design read keeps more than two.
pub const MOST_KEPT_FIELDS: u64 = 4;
/// One token call, whole: connection, TLS, headers and body. The OAuth refresh and code exchange too.
pub const CALL_TIMEOUT_ENV: &str = "LF_TOKEN_CALL_TIMEOUT_MS";
pub const CALL_TIMEOUT_MS: u64 = 10_000;
/// How long a minted token is kept, whatever the answer says.
pub const MOST_SECONDS_ENV: &str = "LF_TOKEN_MOST_SECONDS";
pub const MOST_SECONDS: u64 = 3_600;
/// The shortest lifetime accepted: twice the refresh window plus the backdate, so a token is not stale on arrival.
pub const SHORTEST_SECONDS_ENV: &str = "LF_TOKEN_SHORTEST_SECONDS";
pub const SHORTEST_SECONDS: u64 = 120;
/// The shortest time between two attempts for one entry, failed ones included.
pub const ATTEMPT_GAP_ENV: &str = "LF_TOKEN_ATTEMPT_GAP_MS";
pub const ATTEMPT_GAP_MS: u64 = 10_000;
/// How far back `iat` is set, for a vendor whose clock runs behind this one.
pub const BACKDATE_SECONDS_ENV: &str = "LF_TOKEN_BACKDATE_SECONDS";
pub const BACKDATE_SECONDS: u64 = 60;
/// The longest token kept.
pub const MOST_BYTES_ENV: &str = "LF_TOKEN_MOST_BYTES";
pub const MOST_BYTES: u64 = 16_384;
/// The longest value of each kept answer field.
pub const KEPT_FIELD_BYTES_ENV: &str = "LF_TOKEN_KEPT_FIELD_BYTES";
pub const KEPT_FIELD_BYTES: u64 = 2_048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub most_kept_fields: u64,
    pub call_timeout_ms: u64,
    pub most_seconds: u64,
    pub shortest_seconds: u64,
    pub attempt_gap_ms: u64,
    pub backdate_seconds: u64,
    pub most_bytes: u64,
    pub kept_field_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            most_kept_fields: MOST_KEPT_FIELDS,
            call_timeout_ms: CALL_TIMEOUT_MS,
            most_seconds: MOST_SECONDS,
            shortest_seconds: SHORTEST_SECONDS,
            attempt_gap_ms: ATTEMPT_GAP_MS,
            backdate_seconds: BACKDATE_SECONDS,
            most_bytes: MOST_BYTES,
            kept_field_bytes: KEPT_FIELD_BYTES,
        }
    }
}

static SETTINGS: std::sync::OnceLock<Settings> = std::sync::OnceLock::new();

/// Reads the numbers with `read` (the environment, at start). A value that is set and cannot be read
/// refuses the start by its variable's name; it is never taken as the default.
pub fn configure(read: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let settings = settings_of(read)?;
    // A process configures once; a second reading (the tests' own) keeps the first.
    let _ = SETTINGS.set(settings);
    Ok(())
}

/// The numbers as configured, or the defaults where nothing configured them.
pub fn settings() -> Settings {
    SETTINGS.get().copied().unwrap_or_default()
}

fn settings_of(read: &dyn Fn(&str) -> Option<String>) -> Result<Settings, String> {
    let number = |var: &str, what: &str, default: u64| positive_whole_of(DeploymentNumber { var, raw: read(var).as_deref(), what, example: default }).map(|n| n.unwrap_or(default));
    let settings = Settings {
        most_kept_fields: number(MOST_KEPT_FIELDS_ENV, "how many answer fields a jwtBearer credential may keep beside its token", MOST_KEPT_FIELDS)?,
        call_timeout_ms: number(CALL_TIMEOUT_ENV, "how many milliseconds one token call may take, whole", CALL_TIMEOUT_MS)?,
        most_seconds: number(MOST_SECONDS_ENV, "how many seconds listen-fire keeps a token it made from a key", MOST_SECONDS)?,
        shortest_seconds: number(SHORTEST_SECONDS_ENV, "the fewest seconds a token made from a key may live", SHORTEST_SECONDS)?,
        attempt_gap_ms: number(ATTEMPT_GAP_ENV, "how many milliseconds pass between two attempts at a token for one credential", ATTEMPT_GAP_MS)?,
        backdate_seconds: number(BACKDATE_SECONDS_ENV, "how many seconds back a signed statement's iat is set", BACKDATE_SECONDS)?,
        most_bytes: number(MOST_BYTES_ENV, "the most bytes a token made from a key may hold", MOST_BYTES)?,
        kept_field_bytes: number(KEPT_FIELD_BYTES_ENV, "the most bytes each kept answer field may hold", KEPT_FIELD_BYTES)?,
    };
    // The lock's lease lapses after it, and a second process would then make a token at the same time.
    let lease_ms = crate::secrets_family::LEASE_TTL_MS;
    let under_the_lease = lease_ms - 5_000;
    if settings.call_timeout_ms >= under_the_lease {
        return Err(format!(
            "{CALL_TIMEOUT_ENV}=\"{}\" is {under_the_lease} or more. A token call must end well inside the credential lock's {} second lease, or a second listen-fire makes a token at the same time: set it under {under_the_lease}, or leave it unset for the default.",
            settings.call_timeout_ms,
            lease_ms / 1000
        ));
    }
    // A token is refreshed from the refresh window before its end; inside the gap no attempt is made, so a gap
    // that outlasts the shortest token's fresh part leaves an ended token to be sent.
    let window_seconds = crate::secrets_family::REFRESH_WINDOW_MS / 1000;
    let gap_under = settings.shortest_seconds.saturating_sub(u64::try_from(window_seconds).unwrap_or(0)).saturating_mul(1000);
    if settings.attempt_gap_ms >= gap_under {
        return Err(format!(
            "{ATTEMPT_GAP_ENV}=\"{}\" is {gap_under} or more: a token of the shortest lifetime listen-fire keeps ({SHORTEST_SECONDS_ENV}, {} seconds) is refreshed from {window_seconds} seconds before it ends, so it could end inside the gap and still be sent. Set it under {gap_under}, or leave it unset for the default.",
            settings.attempt_gap_ms, settings.shortest_seconds
        ));
    }
    if settings.shortest_seconds > settings.most_seconds {
        return Err(format!(
            "{SHORTEST_SECONDS_ENV}=\"{}\" is more than {MOST_SECONDS_ENV}=\"{}\", so no token could be kept: set the shortest at or under the most.",
            settings.shortest_seconds, settings.most_seconds
        ));
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(var: &'static str, value: Option<&str>) -> Result<Settings, String> {
        settings_of(&|asked| (asked == var).then(|| value.map(str::to_string)).flatten())
    }

    #[test]
    fn each_override_is_read_and_a_bad_value_stops_the_host() {
        assert_eq!(settings_of(&|_| None), Ok(Settings::default()));
        assert_eq!(
            Settings::default(),
            Settings { most_kept_fields: 4, call_timeout_ms: 10_000, most_seconds: 3_600, shortest_seconds: 120, attempt_gap_ms: 10_000, backdate_seconds: 60, most_bytes: 16_384, kept_field_bytes: 2_048 }
        );
        let each: [(&'static str, fn(&Settings) -> u64); 8] = [
            (MOST_KEPT_FIELDS_ENV, |s| s.most_kept_fields),
            (CALL_TIMEOUT_ENV, |s| s.call_timeout_ms),
            (MOST_SECONDS_ENV, |s| s.most_seconds),
            (SHORTEST_SECONDS_ENV, |s| s.shortest_seconds),
            (ATTEMPT_GAP_ENV, |s| s.attempt_gap_ms),
            (BACKDATE_SECONDS_ENV, |s| s.backdate_seconds),
            (MOST_BYTES_ENV, |s| s.most_bytes),
            (KEPT_FIELD_BYTES_ENV, |s| s.kept_field_bytes),
        ];
        for (var, read) in each {
            assert_eq!(reading(var, Some("200")).map(|s| read(&s)), Ok(200), "{var}");
            for bad in ["0", "-1", "four", "1.5"] {
                let refused = reading(var, Some(bad)).unwrap_err();
                assert!(refused.starts_with(&format!("{var}=\"{bad}\" is not a positive whole number.")), "{refused}");
            }
        }
    }

    #[test]
    fn a_timeout_at_or_over_the_lease_stops_the_host() {
        assert_eq!(reading(CALL_TIMEOUT_ENV, Some("24999")).map(|s| s.call_timeout_ms), Ok(24_999));
        for over in ["25000", "30000", "600000"] {
            assert_eq!(
                reading(CALL_TIMEOUT_ENV, Some(over)).unwrap_err(),
                format!("LF_TOKEN_CALL_TIMEOUT_MS=\"{over}\" is 25000 or more. A token call must end well inside the credential lock's 30 second lease, or a second listen-fire makes a token at the same time: set it under 25000, or leave it unset for the default.")
            );
        }
    }

    #[test]
    fn a_gap_between_attempts_a_token_could_end_inside_stops_the_host() {
        assert_eq!(reading(ATTEMPT_GAP_ENV, Some("89999")).map(|s| s.attempt_gap_ms), Ok(89_999));
        for over in ["90000", "120000"] {
            assert_eq!(
                reading(ATTEMPT_GAP_ENV, Some(over)).unwrap_err(),
                format!("LF_TOKEN_ATTEMPT_GAP_MS=\"{over}\" is 90000 or more: a token of the shortest lifetime listen-fire keeps (LF_TOKEN_SHORTEST_SECONDS, 120 seconds) is refreshed from 30 seconds before it ends, so it could end inside the gap and still be sent. Set it under 90000, or leave it unset for the default.")
            );
        }
    }

    #[test]
    fn a_shortest_lifetime_over_the_most_stops_the_host() {
        assert_eq!(
            reading(SHORTEST_SECONDS_ENV, Some("4000")).unwrap_err(),
            "LF_TOKEN_SHORTEST_SECONDS=\"4000\" is more than LF_TOKEN_MOST_SECONDS=\"3600\", so no token could be kept: set the shortest at or under the most."
        );
    }
}
