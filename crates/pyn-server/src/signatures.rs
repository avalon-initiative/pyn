//! The verified state of signed commits on commit and revision responses (#1427).

use std::collections::{BTreeSet, HashMap};

use pyn_core::{Commit, ObjectId, RepoService, UnverifiedReason, Verification};
use pyn_proto as api;

use crate::{ApiResult, AppState};

pub(crate) fn verification_dto(v: Verification) -> api::SignatureVerification {
    let (state, reason, key_fingerprint, signer) = match v {
        Verification::Unsigned => (api::VerificationState::Unsigned, None, None, None),
        Verification::Verified {
            signer,
            fingerprint,
        } => (
            api::VerificationState::Verified,
            None,
            Some(fingerprint),
            Some(signer.to_string()),
        ),
        Verification::Unverified {
            reason,
            fingerprint,
        } => (
            api::VerificationState::Unverified,
            Some(reason_dto(reason)),
            fingerprint,
            None,
        ),
    };
    api::SignatureVerification {
        state,
        reason,
        key_fingerprint,
        signer,
    }
}

fn reason_dto(r: UnverifiedReason) -> api::UnverifiedReason {
    match r {
        UnverifiedReason::UnsupportedFormat => api::UnverifiedReason::UnsupportedFormat,
        UnverifiedReason::BadSignature => api::UnverifiedReason::BadSignature,
        UnverifiedReason::UnknownKey => api::UnverifiedReason::UnknownKey,
        UnverifiedReason::EmailMismatch => api::UnverifiedReason::EmailMismatch,
    }
}

/// One verification per commit, in order.
pub(crate) async fn verify_commits(
    s: &AppState,
    commits: &[Commit],
) -> ApiResult<Vec<api::SignatureVerification>> {
    let refs: Vec<&Commit> = commits.iter().collect();
    let found = s.access.verify_signatures(&refs).await?;
    Ok(found.into_iter().map(verification_dto).collect())
}

pub(crate) async fn verify_commit(
    s: &AppState,
    commit: &Commit,
) -> ApiResult<api::SignatureVerification> {
    let found = s.access.verify_signatures(&[commit]).await?;
    let v = found.into_iter().next().unwrap_or(Verification::Unsigned);
    Ok(verification_dto(v))
}

/// Fills each revision's `verification` from its commit; the commits are read in one batch.
pub(crate) async fn annotate_revisions<'a>(
    s: &AppState,
    repo: &RepoService,
    revisions: impl IntoIterator<Item = &'a mut api::Revision>,
) -> ApiResult<()> {
    let mut revisions: Vec<_> = revisions.into_iter().collect();
    let ids: Vec<ObjectId> = revisions
        .iter()
        .map(|r| r.commit.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| ObjectId::from_hex(repo.algorithm(), id).ok())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let commits = repo.commits_by_id(&ids).await?;
    let checks = verify_commits(s, &commits).await?;
    let by_id: HashMap<String, api::SignatureVerification> =
        commits.iter().map(|c| c.id.to_hex()).zip(checks).collect();
    for r in revisions.iter_mut() {
        r.verification = by_id.get(&r.commit).cloned();
    }
    Ok(())
}
