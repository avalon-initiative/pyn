//! A repository `pyn init` starts with no server: the local store is the whole history, and nothing is sent or asked
//! anywhere until a server is connected.

use anyhow::Result;
use pyn_git::{Config, ConfigFile};

use crate::branch;
use crate::client::Api;
use crate::local_store::LocalStore;
use crate::transfer::DEFAULT_PART_SIZE;
use crate::transport::{Call, Method, Reply, Transport};
use crate::workspace::{Settings, Workspace};

const SECTION: &str = "pyn";
const KEY: &str = "standalone";

/// A command only a server can answer, in a repository that is not connected to one.
#[derive(Debug)]
pub struct NotConnected {
    command: String,
}

impl NotConnected {
    pub fn new(command: &str) -> Self {
        Self {
            command: command.to_string(),
        }
    }
}

impl std::fmt::Display for NotConnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`pyn {}` needs a pyn server, and this repository is not connected to one; connect it with \
             `pyn config set server <url>` and `pyn config set repo <owner/name>`",
            self.command
        )
    }
}

impl std::error::Error for NotConnected {}

/// Makes the new workspace a repository of its own: an empty store on an unborn default branch.
pub fn start(ws: &Workspace) -> Result<()> {
    Settings {
        local_store: Some("true".into()),
        ..ws.settings()
    }
    .save(&ws.config_path())?;
    branch::record(ws, branch::DEFAULT_BRANCH)?;
    let store = LocalStore::open_or_create(ws, branch::DEFAULT_BRANCH)?;
    let path = store.config_file();
    let mut config = ConfigFile::read(&path)?;
    config.set(SECTION, None, KEY, "true")?;
    Ok(config.write(&path)?)
}

/// Whether `config` is the store of a repository started with no server. Nothing else writes the mark, so a workspace
/// of a server never reads as one.
pub fn marked(config: &Config) -> bool {
    matches!(config.get_bool(&format!("{SECTION}.{KEY}")), Ok(Some(true)))
}

/// Whether the workspace has no server: started without one, and no repository named since.
pub fn is(ws: &Workspace) -> bool {
    LocalStore::open(ws).is_some_and(|s| s.standalone())
}

/// The connection of a repository with no server: no lock exists and no branch is on a server; anything else fails.
pub fn api() -> Api {
    Api {
        transport: Box::new(NoServer),
        base: String::new(),
        token: None,
        user: None,
        repo: Some("local/repository".into()),
        branch: None,
        follows_upstream: false,
        on_git: false,
        part_size: DEFAULT_PART_SIZE,
    }
}

struct NoServer;

impl Transport for NoServer {
    fn send(&self, call: Call) -> Result<Reply> {
        let reading = call.method == Method::GET;
        let (status, body) = if reading && call.path.ends_with("/locks") {
            (200, r#"{"locks":[],"next_after":null}"#)
        } else if reading && call.path.contains("/branches/") {
            (404, r#"{"code":"branch_not_found","message":"no server"}"#)
        } else {
            let command = crate::first_subcommand().unwrap_or_default();
            return Err(NotConnected::new(&command).into());
        };
        Ok(Reply::new(
            status,
            vec![("content-type".into(), "application/json".into())],
            Box::new(body.as_bytes()),
        ))
    }
}
