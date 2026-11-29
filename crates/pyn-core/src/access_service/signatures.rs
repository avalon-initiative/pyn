//! Verified state of signed commits (#1427), computed on read so adding or removing a key changes it.

use std::collections::HashMap;

use super::*;
use crate::signing::{SignatureCheck, UnverifiedReason, Verification, check_signature};
use crate::types::Commit;

impl AccessService {
    /// One verification per commit, in order. Each distinct key and committer email is looked up once.
    pub async fn verify_signatures(&self, commits: &[&Commit]) -> Result<Vec<Verification>> {
        let mut keys: HashMap<String, Option<UserId>> = HashMap::new();
        let mut emails: HashMap<String, Option<UserId>> = HashMap::new();
        let mut out = Vec::with_capacity(commits.len());
        for commit in commits {
            let fingerprint = match check_signature(commit) {
                SignatureCheck::Unsigned => {
                    out.push(Verification::Unsigned);
                    continue;
                }
                SignatureCheck::Failed(v) => {
                    out.push(v);
                    continue;
                }
                SignatureCheck::Good { fingerprint } => fingerprint,
            };
            let owner = match keys.get(&fingerprint) {
                Some(o) => o.clone(),
                None => {
                    let o = self.store.find_ssh_key(&fingerprint).await?.map(|k| k.user);
                    keys.insert(fingerprint.clone(), o.clone());
                    o
                }
            };
            let unverified = |reason| Verification::Unverified {
                reason,
                fingerprint: Some(fingerprint.clone()),
            };
            let Some(owner) = owner else {
                out.push(unverified(UnverifiedReason::UnknownKey));
                continue;
            };
            let email = commit.committer.email.trim().to_lowercase();
            let holder = match emails.get(&email) {
                Some(h) => h.clone(),
                None => {
                    let h = self.store.verified_email_owner(&email).await?;
                    emails.insert(email, h.clone());
                    h
                }
            };
            out.push(if holder.as_ref() == Some(&owner) {
                Verification::Verified {
                    signer: owner,
                    fingerprint,
                }
            } else {
                unverified(UnverifiedReason::EmailMismatch)
            });
        }
        Ok(out)
    }
}
