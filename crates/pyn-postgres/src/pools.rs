//! The serving pool and the one background work has to itself, chosen by `pyn_core::workload` at each use.

use std::ops::Deref;

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use sqlx::postgres::{PgQueryResult, PgRow, PgStatement, PgTypeInfo};
use sqlx::{Either, Error, Execute, Executor, PgPool, Postgres, SqlStr};

#[derive(Debug, Clone)]
pub(crate) struct Pools {
    pub(crate) serving: PgPool,
    /// `None` when background work shares the serving pool.
    pub(crate) background: Option<PgPool>,
}

impl Deref for Pools {
    type Target = PgPool;

    fn deref(&self) -> &PgPool {
        match &self.background {
            Some(pool) if pyn_core::workload::is_background() => pool,
            _ => &self.serving,
        }
    }
}

impl<'p> Executor<'p> for &'p Pools {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(
        self,
        query: E,
    ) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        (**self).fetch_many(query)
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<PgRow>, Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        (**self).fetch_optional(query)
    }

    fn prepare_with<'e>(
        self,
        sql: SqlStr,
        parameters: &'e [PgTypeInfo],
    ) -> BoxFuture<'e, Result<PgStatement, Error>>
    where
        'p: 'e,
    {
        (**self).prepare_with(sql, parameters)
    }

    // Part of the trait while `sqlx-core/offline` is on, which the `macros` feature turns on.
    #[doc(hidden)]
    fn describe<'e>(self, sql: SqlStr) -> BoxFuture<'e, Result<sqlx::Describe<Postgres>, Error>>
    where
        'p: 'e,
    {
        (**self).describe(sql)
    }
}
