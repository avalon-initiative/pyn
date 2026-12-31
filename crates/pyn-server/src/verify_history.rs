//! `verify-history`: the tamper-evidence checks of `pyn verify` over the whole database, run on the server host.

use std::fmt::Write as _;
use std::sync::Arc;

use pyn_core::{
    AccessService, AccessStore, AuditStore, MemoryLimitEvents, MetadataStore, ObjectBackend,
    Problem, Repositories, Rules, SystemClock, VerifyReport,
};

/// What was checked, and one line for each break.
#[derive(Debug, Default)]
pub struct Report {
    pub repositories: u64,
    pub paths: u64,
    pub revisions: u64,
    pub commits: u64,
    pub audit_events: u64,
    pub broken: Vec<String>,
}

impl Report {
    fn add(&mut self, scope: &str, found: VerifyReport) {
        self.paths += found.paths;
        self.revisions += found.revisions;
        self.commits += found.commits;
        self.audit_events += found.audit_events.unwrap_or(0);
        self.broken
            .extend(found.problems.iter().map(|p| line(scope, p)));
    }

    pub fn summary(&self) -> String {
        format!(
            "checked: {} repositories, {} paths, {} revisions, {} commits, {} audit events\nbroken: {}\n",
            self.repositories,
            self.paths,
            self.revisions,
            self.commits,
            self.audit_events,
            self.broken.len()
        )
    }
}

fn line(scope: &str, p: &Problem) -> String {
    let mut out = format!("{scope}: {}", p.kind.as_str());
    if let Some(path) = &p.path {
        let _ = write!(out, " {path}");
    }
    if let Some(revision) = p.revision {
        let _ = write!(out, " r{}", revision.0);
    }
    if let Some(event) = p.event {
        let _ = write!(out, " event {event}");
    }
    if let Some(commit) = &p.commit {
        let _ = write!(out, " commit {}", commit.to_hex());
    }
    out
}

/// Checks every repository and every log. `objects` is only read, for policy files and trees.
pub async fn verify(
    meta: Arc<dyn MetadataStore>,
    accounts: Arc<dyn AccessStore>,
    audit: Arc<dyn AuditStore>,
    objects: Arc<dyn ObjectBackend>,
) -> pyn_core::Result<Report> {
    let clock = Arc::new(SystemClock);
    let access = Arc::new(
        AccessService::new(accounts, clock.clone(), Arc::new(MemoryLimitEvents::new()))
            .with_registry(meta.clone())
            .with_audit(audit.clone()),
    );
    let repos = Repositories::new(
        meta.clone(),
        objects,
        audit,
        access.clone(),
        clock,
        Rules::from_toml("")?,
    );
    let mut report = Report::default();
    for record in meta.list_repos(None).await? {
        let scope = format!("repository {}", record.address());
        report.repositories += 1;
        let found = match repos.open(record.owner.as_str(), &record.name).await {
            Ok(repo) => repo.service.verify(None, true).await,
            Err(e) => Err(e),
        };
        match found {
            Ok(found) => report.add(&scope, found),
            Err(e) => report.broken.push(format!("{scope}: not checked: {e}")),
        }
    }
    for (scope, found) in access.verify_logs_from_host().await? {
        report.add(&scope, found);
    }
    Ok(report)
}

pub async fn run() -> anyhow::Result<()> {
    // Never migrates, like check-objects: a restored dump stays usable by the release that wrote it.
    let url = crate::host_admin::database_url()?;
    let pool = pyn_postgres::PoolSettings {
        tls: crate::settings::database_tls().map_err(anyhow::Error::msg)?,
        ..Default::default()
    };
    let store = Arc::new(pyn_postgres::PgMetadataStore::connect_for_checking(&url, pool).await?);
    let (objects, _) = crate::backup_objects::open_live_to_read().await?;
    let report = verify(store.clone(), store.clone(), store, Arc::new(objects)).await?;
    for line in &report.broken {
        println!("{line}");
    }
    print!("{}", report.summary());
    anyhow::ensure!(report.broken.is_empty(), "history does not verify");
    Ok(())
}
