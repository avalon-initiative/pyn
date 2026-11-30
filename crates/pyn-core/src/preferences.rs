//! Account preferences: display choices kept on the server so they follow the account across devices.

use crate::error::{PynError, Result};

/// The order a pull request's conversation lists its comments in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CommentOrder {
    #[default]
    OldestFirst,
    NewestFirst,
}

impl CommentOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OldestFirst => "oldest_first",
            Self::NewestFirst => "newest_first",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "oldest_first" => Ok(Self::OldestFirst),
            "newest_first" => Ok(Self::NewestFirst),
            other => Err(PynError::InvalidRequest(format!(
                "unknown comment order {other:?}: expected oldest_first or newest_first"
            ))),
        }
    }
}

/// An account's preferences, with the default for each one it never set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Preferences {
    pub comment_order: CommentOrder,
}

/// A partial change: each `Some` replaces that preference, each `None` leaves it as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreferencesUpdate {
    pub comment_order: Option<CommentOrder>,
}

impl Preferences {
    pub fn merged(self, update: &PreferencesUpdate) -> Self {
        Self {
            comment_order: update.comment_order.unwrap_or(self.comment_order),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_order_round_trips_and_refuses_unknown_values() {
        for order in [CommentOrder::OldestFirst, CommentOrder::NewestFirst] {
            assert_eq!(CommentOrder::parse(order.as_str()).unwrap(), order);
        }
        assert!(CommentOrder::parse("sideways").is_err());
        assert_eq!(
            Preferences::default().comment_order,
            CommentOrder::OldestFirst
        );
    }

    #[test]
    fn an_update_changes_only_what_it_names() {
        let set = Preferences::default().merged(&PreferencesUpdate {
            comment_order: Some(CommentOrder::NewestFirst),
        });
        assert_eq!(set.comment_order, CommentOrder::NewestFirst);
        assert_eq!(set.merged(&PreferencesUpdate::default()), set);
    }
}
