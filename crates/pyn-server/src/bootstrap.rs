//! The bootstrap file named by `PYN_BOOTSTRAP_FILE`: a TOML list of the first administrator, the setup choices and
//! service credentials, read at start. Errors name a line and a field, never a value.

use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use pyn_core::{
    AccessMode, Bootstrap, BootstrapAdministrator, BootstrapCredential, BootstrapServer,
    RegistrationMode, Sensitive, ServiceScope,
};
use serde::Deserialize;

const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_SECRET_FILE_BYTES: u64 = 4 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    server: Option<RawServer>,
    administrator: Option<RawAdministrator>,
    #[serde(default)]
    service_credentials: Vec<RawCredential>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawServer {
    name: Option<String>,
    public_url: Option<String>,
    registration: Option<String>,
    access: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAdministrator {
    username: String,
    email: Option<String>,
    password: Option<String>,
    password_file: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCredential {
    name: String,
    scopes: Vec<String>,
    secret: Option<String>,
    secret_file: Option<String>,
    expires_at: Option<toml::value::Datetime>,
    #[serde(default)]
    allowed_sources: Vec<String>,
    rate_limit_per_minute: Option<u32>,
}

/// Reads and validates the file; relative `secret_file` and `password_file` paths resolve against its directory.
pub fn load(path: &Path) -> Result<Bootstrap, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(format!(
            "{} is larger than {MAX_FILE_BYTES} bytes",
            path.display()
        ));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?;
    parse(&text, path.parent().unwrap_or_else(|| Path::new(".")))
}

pub fn parse(text: &str, dir: &Path) -> Result<Bootstrap, String> {
    let raw: RawFile = toml::from_str(text).map_err(|e| describe(&e, text))?;
    let server = raw
        .server
        .map_or_else(|| Ok(BootstrapServer::default()), server)?;
    let administrator = raw
        .administrator
        .map(|a| administrator(a, dir))
        .transpose()?;
    let credentials = raw
        .service_credentials
        .into_iter()
        .map(|c| credential(c, dir))
        .collect::<Result<Vec<_>, _>>()?;
    let bootstrap = Bootstrap {
        administrator,
        server,
        credentials,
    };
    bootstrap.validate().map_err(|e| e.to_string())?;
    Ok(bootstrap)
}

/// A parse error as its line and a message that cannot quote a value from the file.
fn describe(e: &toml::de::Error, text: &str) -> String {
    let line = e.span().map(|s| {
        text.get(..s.start)
            .map_or(1, |p| p.matches('\n').count() + 1)
    });
    let message = e.message();
    let message = if message.contains('"') {
        "a value of the wrong type or form"
    } else {
        message
    };
    match line {
        Some(line) => format!("the bootstrap file is malformed at line {line}: {message}"),
        None => format!("the bootstrap file is malformed: {message}"),
    }
}

fn server(raw: RawServer) -> Result<BootstrapServer, String> {
    Ok(BootstrapServer {
        name: raw.name,
        public_url: raw.public_url,
        registration: raw
            .registration
            .as_deref()
            .map(RegistrationMode::from_str)
            .transpose()
            .map_err(|e| format!("[server] registration: {e}"))?,
        access: raw
            .access
            .as_deref()
            .map(AccessMode::from_str)
            .transpose()
            .map_err(|e| format!("[server] access: {e}"))?,
    })
}

fn administrator(raw: RawAdministrator, dir: &Path) -> Result<BootstrapAdministrator, String> {
    let password = value_or_file(
        raw.password,
        raw.password_file,
        dir,
        "[administrator]",
        "password",
    )?;
    Ok(BootstrapAdministrator {
        username: raw.username,
        email: raw.email,
        password,
    })
}

fn credential(raw: RawCredential, dir: &Path) -> Result<BootstrapCredential, String> {
    let at = format!("service credential {}", raw.name);
    let secret = value_or_file(raw.secret, raw.secret_file, dir, &at, "secret")?;
    let scopes = raw
        .scopes
        .iter()
        .map(|s| ServiceScope::from_str(s))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{at}: {e}"))?;
    let expires_at = raw
        .expires_at
        .map(|t| {
            DateTime::parse_from_rfc3339(&t.to_string())
                .map(|t| t.with_timezone(&Utc))
                .map_err(|_| format!("{at}: expires_at needs a date and time with a zone, like 2027-01-31T00:00:00Z"))
        })
        .transpose()?;
    Ok(BootstrapCredential {
        name: raw.name,
        secret,
        scopes,
        expires_at,
        allowed_sources: raw.allowed_sources,
        rate_limit_per_minute: raw.rate_limit_per_minute,
    })
}

/// Exactly one of `field` and `field_file`; a file's value is trimmed of surrounding whitespace.
fn value_or_file(
    inline: Option<String>,
    file: Option<String>,
    dir: &Path,
    at: &str,
    field: &str,
) -> Result<Sensitive, String> {
    match (inline, file) {
        (Some(_), Some(_)) => Err(format!("{at}: give {field} or {field}_file, not both")),
        (None, None) => Err(format!("{at}: {field} or {field}_file is needed")),
        (Some(value), None) => Ok(Sensitive::new(value)),
        (None, Some(file)) => {
            let path = dir.join(&file);
            let read = || -> std::io::Result<String> {
                if std::fs::metadata(&path)?.len() > MAX_SECRET_FILE_BYTES {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                std::fs::read_to_string(&path)
            };
            read()
                .map(|v| Sensitive::new(v.trim()))
                .map_err(|e| format!("{at}: cannot read {field}_file {file}: {}", e.kind()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(c: char) -> String {
        format!("pyns_0123456789ab_{}", c.to_string().repeat(64))
    }

    #[test]
    fn a_full_file_parses_and_nothing_prints_a_secret() {
        let secret =
            "pyns_0123456789ab_00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let text = format!(
            "[server]\npublic_url = \"https://pyn.example.com\"\nregistration = \"invite\"\n\n\
             [administrator]\nusername = \"root\"\npassword = \"correct horse battery\"\n\n\
             [[service_credentials]]\nname = \"provisioner\"\nscopes = [\"manage_accounts\"]\n\
             secret = \"{secret}\"\nexpires_at = 2099-01-01T00:00:00Z\nallowed_sources = [\"10.0.0.0/8\"]\nrate_limit_per_minute = 600\n"
        );
        let parsed = parse(&text, Path::new(".")).unwrap();
        assert_eq!(parsed.credentials.len(), 1);
        assert_eq!(parsed.credentials[0].rate_limit_per_minute, Some(600));
        let shown = format!("{parsed:?}");
        assert!(!shown.contains("00112233") && !shown.contains("correct horse"));
    }

    #[test]
    fn a_malformed_file_names_a_line_and_leaks_no_value() {
        let leaky =
            "[[service_credentials]]\nname = \"a\"\nscopes = \"hunter2hunter2\"\nsecret = \"x\"\n";
        let err = parse(leaky, Path::new(".")).unwrap_err();
        assert!(err.contains("line 3"), "{err}");
        assert!(!err.contains("hunter2"), "{err}");
        let err = parse("[nope]\n", Path::new(".")).unwrap_err();
        assert!(err.contains("nope") && err.contains("line 1"), "{err}");
        assert!(parse("not toml at all", Path::new(".")).is_err());
    }

    #[test]
    fn a_weak_or_misshapen_secret_is_refused_without_echoing_it() {
        for weak in [
            secret('a'),
            "pyns_short".to_string(),
            "hunter2hunter2".to_string(),
        ] {
            let text = format!(
                "[[service_credentials]]\nname = \"a\"\nscopes = [\"manage_accounts\"]\nsecret = \"{weak}\"\n"
            );
            let err = parse(&text, Path::new(".")).unwrap_err();
            assert!(err.contains("service credential a"), "{err}");
            assert!(!err.contains(&weak), "{err}");
        }
    }

    #[test]
    fn a_value_is_inline_or_from_a_file_never_both_or_neither() {
        let both =
            "[administrator]\nusername = \"root\"\npassword = \"x\"\npassword_file = \"p\"\n";
        assert!(
            parse(both, Path::new("."))
                .unwrap_err()
                .contains("not both")
        );
        let neither = "[administrator]\nusername = \"root\"\n";
        assert!(
            parse(neither, Path::new("."))
                .unwrap_err()
                .contains("password")
        );
    }

    #[test]
    fn server_settings_without_an_administrator_are_refused() {
        let err = parse("[server]\nregistration = \"open\"\n", Path::new(".")).unwrap_err();
        assert!(err.contains("[administrator]"), "{err}");
    }

    #[test]
    fn files_resolve_against_the_bootstrap_directory_and_are_trimmed() {
        let dir = std::env::temp_dir().join(format!("pyn-bootstrap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pw"), "correct horse battery\n").unwrap();
        let text = "[administrator]\nusername = \"root\"\npassword_file = \"pw\"\n";
        let parsed = parse(text, &dir).unwrap();
        let admin = parsed.administrator.unwrap();
        assert_eq!(admin.password.expose(), "correct horse battery");
        let missing = "[administrator]\nusername = \"root\"\npassword_file = \"nope\"\n";
        assert!(parse(missing, &dir).unwrap_err().contains("password_file"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
