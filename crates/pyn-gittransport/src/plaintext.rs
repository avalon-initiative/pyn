//! Plain `http` to another machine is refused unless git configuration or the environment opts out.

use pyn_git::Config;
use reqwest::Url;

use crate::env::Env;
use crate::url::{RemoteUrl, scoped_value};

const VARIABLE: &str = "PYN_ALLOW_PLAINTEXT";

#[derive(Clone)]
pub(crate) struct Plaintext {
    config: Config,
    env: Env,
}

impl Plaintext {
    pub(crate) fn new(config: &Config, env: &Env) -> Self {
        Self {
            config: config.clone(),
            env: env.clone(),
        }
    }

    /// Why `url` may not be used. `PYN_ALLOW_PLAINTEXT` beats `http.<url>.pynAllowPlaintext`.
    pub(crate) fn check(&self, url: &Url) -> Result<(), String> {
        if url.scheme() != "http" || url.host_str().is_some_and(pyn_tls::is_loopback_host) {
            return Ok(());
        }
        let allowed = match self.env.non_empty(VARIABLE) {
            Some("true") => true,
            Some("false") => false,
            Some(_) => return Err(format!("{VARIABLE} must be true or false")),
            None => scoped_value(&self.config, "http", "pynallowplaintext", url).is_some_and(|v| {
                matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1")
            }),
        };
        if allowed {
            return Ok(());
        }
        let host = url.host_str().unwrap_or_default();
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        Err(format!(
            "'{}' is http:// to another machine, which sends content and credentials unencrypted; use https:// or \
             ssh://, or allow it with `pyn config --global http.http://{host}{port}/.pynAllowPlaintext true` or \
             {VARIABLE}=true",
            RemoteUrl::Http(url.clone()).display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(config: &str, env: Env, url: &str) -> Result<(), String> {
        let config = Config::parse(config.as_bytes()).unwrap();
        Plaintext::new(&config, &env).check(&Url::parse(url).unwrap())
    }

    #[test]
    fn only_remote_plain_http_needs_the_opt_out() {
        for url in [
            "http://localhost:3000/r.git",
            "http://127.0.0.1/r.git",
            "http://[::1]:8/r.git",
            "https://git.example/r.git",
        ] {
            assert_eq!(check("", Env::default(), url), Ok(()), "{url}");
        }
        let err = check("", Env::default(), "http://u:secret@git.example:8080/r.git").unwrap_err();
        assert!(
            err.contains("http.http://git.example:8080/.pynAllowPlaintext true")
                && err.contains("PYN_ALLOW_PLAINTEXT=true")
                && !err.contains("secret"),
            "{err}"
        );
    }

    #[test]
    fn config_is_scoped_by_url_and_the_environment_beats_it() {
        let scoped = "[http \"http://git.example/\"]\n\tpynAllowPlaintext = true\n";
        let url = "http://git.example/r.git";
        let env = |v| Env::default().with(VARIABLE, v);
        assert!(check(scoped, Env::default(), url).is_ok());
        assert!(check(scoped, Env::default(), "http://other.example/r.git").is_err());
        assert!(check(scoped, env("false"), url).is_err());
        assert!(check("", env("true"), url).is_ok());
        assert!(check("[http]\n\tpynAllowPlaintext = maybe\n", Env::default(), url).is_err());
        assert!(
            check("", env("yes"), url)
                .unwrap_err()
                .contains("true or false")
        );
    }
}

#[cfg(test)]
mod transport_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use pyn_git::Config;
    use pyn_gitwire::{ProtocolVersion, Service, Transport};
    use reqwest::Url;

    use crate::credential::SystemPrompt;
    use crate::{Env, HttpTransport, lfs};

    const REMOTE: &str = "http://git-host.invalid/r.git";

    /// Answers one request with a redirect to `to`.
    fn redirecting(to: &'static str) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0u8; 4096]);
            let reply = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(reply.as_bytes());
        });
        Url::parse(&format!("http://{addr}/r.git")).unwrap()
    }

    fn git_error(url: Url) -> String {
        let (config, env) = (Config::default(), Env::default());
        let prompt = Box::new(SystemPrompt::new(&env, &config));
        let mut t = HttpTransport::new(url, &config, &env, prompt).unwrap();
        match t.open(Service::UploadPack, ProtocolVersion::V2) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    }

    fn lfs_error(url: Url) -> String {
        let (config, env) = (Config::default(), Env::default());
        let prompt = Box::new(SystemPrompt::new(&env, &config));
        let mut client = lfs::Client::new(url, &config, &env, prompt).unwrap();
        let object = lfs::Object {
            oid: "0".repeat(64),
            size: 1,
        };
        client
            .upload(&[object], &|_| Err(std::io::Error::other("unused")))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn git_and_lfs_refuse_a_remote_address_and_a_redirect_to_one() {
        let direct = Url::parse(REMOTE).unwrap();
        for err in [
            git_error(direct.clone()),
            git_error(redirecting(
                "http://git-host.invalid/r.git/info/refs?service=git-upload-pack",
            )),
            lfs_error(direct),
            lfs_error(redirecting(REMOTE)),
        ] {
            assert!(err.contains("pynAllowPlaintext"), "{err}");
        }
    }
}
