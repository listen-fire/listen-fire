//! The numbers an operator sets for the tokens listen-fire makes from a key (a
//! `jwtBearer` credential), read once at start, as crate::request_gate reads its own.

use crate::segment::{DeploymentNumber, positive_whole_of};

/// How many answer fields a `jwtBearer` declaration may keep beside the token.
pub const MOST_KEPT_FIELDS_ENV: &str = "LF_TOKEN_MOST_KEPT_FIELDS";
/// Salesforce keeps one (`instance_url`); none of the vendors the design read keeps more than two.
pub const MOST_KEPT_FIELDS: u64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub most_kept_fields: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { most_kept_fields: MOST_KEPT_FIELDS }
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
    let number = |var: &str, what: &str, example: u64| positive_whole_of(DeploymentNumber { var, raw: read(var).as_deref(), what, example });
    let most_kept_fields = number(MOST_KEPT_FIELDS_ENV, "how many answer fields a jwtBearer credential may keep beside its token", MOST_KEPT_FIELDS)?.unwrap_or(MOST_KEPT_FIELDS);
    Ok(Settings { most_kept_fields })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_kept_fields_is_read_and_a_bad_value_stops_the_host() {
        let reading = |value: Option<&str>| settings_of(&|var| (var == MOST_KEPT_FIELDS_ENV).then(|| value.map(str::to_string)).flatten());
        assert_eq!(reading(None), Ok(Settings { most_kept_fields: 4 }));
        assert_eq!(reading(Some("2")), Ok(Settings { most_kept_fields: 2 }));
        for bad in ["0", "-1", "four", "1.5"] {
            let refused = reading(Some(bad)).unwrap_err();
            assert!(refused.starts_with(&format!("LF_TOKEN_MOST_KEPT_FIELDS=\"{bad}\" is not a positive whole number.")), "{refused}");
        }
    }
}
