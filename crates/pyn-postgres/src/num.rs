//! Integer conversions between domain values and Postgres columns: a value that does not fit is an
//! error, never truncated or wrapped.

use std::fmt::Display;

use pyn_core::{PynError, Result};

/// A stored value as its domain type; one out of range means a corrupt row.
pub(crate) fn stored<S: Copy + Display, T: TryFrom<S>>(v: S, what: &str) -> Result<T> {
    T::try_from(v).map_err(|_| PynError::Storage(format!("stored {what} {v} is out of range")))
}

/// A domain value for a `bigint` column; one the column cannot hold is refused as a bad request.
pub(crate) fn column<S: Copy + Display>(v: S, what: &str) -> Result<i64>
where
    i64: TryFrom<S>,
{
    i64::try_from(v).map_err(|_| PynError::InvalidRequest(format!("{what} {v} is too large")))
}

/// A domain value for an `integer` column; one the column cannot hold is refused as a bad request.
pub(crate) fn column_i32<S: Copy + Display>(v: S, what: &str) -> Result<i32>
where
    i32: TryFrom<S>,
{
    i32::try_from(v).map_err(|_| PynError::InvalidRequest(format!("{what} {v} is too large")))
}

/// A positive id or number as a lookup key. One past `i64::MAX` was never stored, so it matches no row.
pub(crate) fn key(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(-1)
}

/// A row count for `LIMIT`; past `i64::MAX` is no limit at all.
pub(crate) fn row_limit(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_range_values_are_errors_not_wrapped() {
        assert!(stored::<i64, u64>(-1, "size").is_err());
        assert_eq!(stored::<i64, u64>(7, "size").unwrap(), 7);
        assert!(stored::<i32, u32>(-1, "hours").is_err());
        assert!(column(u64::MAX, "size").is_err());
        assert!(column_i32(u32::MAX, "hours").is_err());
        assert_eq!(key(u64::MAX), -1);
        assert_eq!(row_limit(usize::MAX), i64::MAX);
    }
}
