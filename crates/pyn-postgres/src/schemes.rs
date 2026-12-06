//! Reads of the scheme columns (migration 0102): an unknown name is an error, never a guess.

use pyn_core::{HashScheme, Result, SealScheme, TotpAlgorithm};
use sqlx::Row;
use sqlx::postgres::PgRow;

/// How a row's secret was encrypted. A null on an encrypted row is one an earlier release wrote: the current scheme.
pub(crate) fn seal_scheme(row: &PgRow, encrypted: bool) -> Result<Option<SealScheme>> {
    match row.get::<Option<String>, _>("seal_scheme") {
        Some(name) => SealScheme::parse(&name).map(Some),
        None => Ok(encrypted.then_some(SealScheme::CURRENT)),
    }
}

pub(crate) fn totp_algorithm(row: &PgRow) -> Result<TotpAlgorithm> {
    TotpAlgorithm::parse(row.get("algorithm"))
}

/// Refuses a row whose digest scheme this release does not know.
pub(crate) fn check_hash_scheme(row: &PgRow) -> Result<()> {
    HashScheme::parse(row.get("hash_scheme")).map(|_| ())
}
