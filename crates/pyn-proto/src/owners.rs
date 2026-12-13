//! What an owner name belongs to.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What a public owner name belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PublicOwnerKind {
    User,
    Organization,
}

/// A user or an organization, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PublicOwner {
    /// The canonical name.
    pub name: String,
    pub kind: PublicOwnerKind,
}
