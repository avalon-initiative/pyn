//! What a read names: a branch, a tag or a commit, resolved to the commit whose content is read.

use pyn_object::ObjectId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Branch,
    Tag,
    Commit,
}

impl RefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Tag => "tag",
            Self::Commit => "commit",
        }
    }
}

/// A resolved read target. `name` is the branch or tag name, or the full commit id; `commit` is `None` only for the
/// default branch of a repository with no commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadAt {
    pub kind: RefKind,
    pub name: String,
    pub commit: Option<ObjectId>,
}

impl ReadAt {
    /// Locks and writes apply to branches only; a tag or a commit is read without them.
    pub fn is_branch(&self) -> bool {
        self.kind == RefKind::Branch
    }
}
