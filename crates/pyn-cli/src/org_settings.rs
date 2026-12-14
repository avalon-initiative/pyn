//! `pyn org settings`: an organization's repository defaults.

use anyhow::Result;
use clap::{Subcommand, ValueEnum};
use pyn_proto as api;
use reqwest::Method;

use crate::client::Api;
use crate::route::route;

#[derive(Clone, Copy, ValueEnum)]
pub enum Switch {
    On,
    Off,
    Unset,
}

#[derive(Subcommand)]
pub enum OrgSettingsCommand {
    /// Show the settings.
    Show { org: String },
    /// Change the settings named; the others keep their value.
    Set {
        org: String,
        /// Whether exclusive files are read-only until their lock is held, for repositories whose `.pyn/pyn.toml` does
        /// not say. `unset` clears it to the built-in default (on).
        #[arg(long, value_enum)]
        exclusive_read_only: Option<Switch>,
        /// The base role new repositories start with: `reader`, `writer`, `maintainer` or `admin`; `none` for none.
        /// Existing repositories keep theirs.
        #[arg(long)]
        base_role: Option<String>,
        /// Whether agent tokens may reach the organization's repositories. `off` also releases the locks agents hold
        /// there. `unset` is the same as `on`.
        #[arg(long, value_enum)]
        agent_tokens: Option<Switch>,
    },
}

fn show(org: &str, settings: &api::OrgSettingsInfo) {
    let word = match settings.exclusive_read_only {
        Some(true) => "on",
        Some(false) => "off",
        None => "unset (on)",
    };
    let role = settings.base_role.as_deref().unwrap_or("none");
    println!(
        "{org}: {:<40}{word}",
        "exclusive files read-only until locked"
    );
    println!("{org}: {:<40}{role}", "base role of new repositories");
    let agents = if settings.agent_tokens { "on" } else { "off" };
    println!("{org}: {:<40}{agents}", "agent tokens");
}

pub fn run(api: &Api, cmd: OrgSettingsCommand) -> Result<()> {
    match cmd {
        OrgSettingsCommand::Show { org } => {
            let settings: api::OrgSettingsInfo = api
                .send(api.get(route("/v1/orgs/{owner}/settings", &[&org])))?
                .json()?;
            show(&org, &settings);
        }
        OrgSettingsCommand::Set {
            org,
            exclusive_read_only,
            base_role,
            agent_tokens,
        } => {
            let current: api::OrgSettingsInfo = api
                .send(api.get(route("/v1/orgs/{owner}/settings", &[&org])))?
                .json()?;
            if exclusive_read_only.is_none() && base_role.is_none() && agent_tokens.is_none() {
                show(&org, &current);
                return Ok(());
            }
            // The API replaces every setting at once, so what is not named is written back as read.
            let body = api::SetOrgSettingsRequest {
                exclusive_read_only: match exclusive_read_only {
                    Some(Switch::On) => Some(true),
                    Some(Switch::Off) => Some(false),
                    Some(Switch::Unset) => None,
                    None => current.exclusive_read_only,
                },
                base_role: match base_role {
                    Some(role) => Some(role).filter(|r| r != "none"),
                    None => current.base_role,
                },
                agent_tokens: match agent_tokens {
                    Some(Switch::Off) => Some(false),
                    Some(Switch::On | Switch::Unset) => Some(true),
                    None => None,
                },
            };
            let set: api::OrgSettingsInfo = api
                .send(
                    api.request(Method::PUT, route("/v1/orgs/{owner}/settings", &[&org]))
                        .json(&body),
                )?
                .json()?;
            show(&org, &set);
        }
    }
    Ok(())
}
