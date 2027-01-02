//! Organization boards: members read them; organization owners and the owning team's leads manage them.

use super::milestones::org_credential;
use super::*;
use crate::access::{GrantLevel, GrantNeed, Identity, TeamRecord, TokenResource};
use crate::audit::AuditScope;
use crate::board::{
    Board, BoardEdit, NewBoard, validate_board_description, validate_board_title,
    validate_status_name,
};
use crate::issue::{IssueHost, IssueWrite};
use crate::types::AccountId;

const BOARDS_READ: GrantNeed = GrantNeed::new(TokenResource::Issues, GrantLevel::Read);
const BOARDS_WRITE: GrantNeed = GrantNeed::new(TokenResource::Issues, GrantLevel::Write);

/// A board as one caller sees it.
#[derive(Debug, Clone)]
pub struct BoardView {
    pub board: Board,
    /// The slug of the owning team, while it exists.
    pub team: Option<String>,
    pub can_manage: bool,
}

/// A member reading an organization's boards.
pub(super) struct Member {
    pub(super) org: AccountId,
    frozen: bool,
    owner: bool,
    teams: Vec<TeamRecord>,
    /// The ids of the teams the caller leads.
    leads: Vec<crate::types::TeamId>,
}

impl Member {
    fn manages(&self, board: &Board) -> bool {
        self.owner || board.teams.iter().any(|t| self.leads.contains(t))
    }

    fn view(&self, who: &Identity, org: &UserId, board: Board) -> BoardView {
        let team = self.teams.iter().find(|t| board.teams.contains(&t.id));
        let can_manage =
            !self.frozen && org_credential(who, org, BOARDS_WRITE).is_ok() && self.manages(&board);
        BoardView {
            team: team.map(|t| t.slug.clone()),
            can_manage,
            board,
        }
    }
}

impl Repositories {
    /// `None` for a caller who is not a member, or whose credential may not read the organization's boards.
    pub(super) async fn board_member(
        &self,
        who: &Identity,
        org: &UserId,
    ) -> Result<Option<Member>> {
        let account = self.access.org(org).await?;
        if org_credential(who, org, BOARDS_READ).is_err() {
            return Ok(None);
        }
        let Some(role) = self.access.org_role(org, &who.user).await? else {
            return Ok(None);
        };
        let teams = self.access.team_records(org).await?;
        let mut leads = Vec::new();
        for team in &teams {
            if self.access.is_team_lead(org, &team.slug, &who.user).await? {
                leads.push(team.id.clone());
            }
        }
        Ok(Some(Member {
            frozen: account.is_frozen(),
            org: account.id,
            owner: role == OrgRole::Owner,
            teams,
            leads,
        }))
    }

    /// `board_member` for a write, where a member whose credential may not write is refused, not answered as an outsider.
    async fn board_writer(&self, who: &Identity, org: &UserId) -> Result<Option<Member>> {
        self.access.org(org).await?;
        if self.access.org_role(org, &who.user).await?.is_some() {
            org_credential(who, org, BOARDS_WRITE)?;
        }
        self.board_member(who, org).await
    }

    /// By number; `OrgNotFound` to anyone but a member.
    pub async fn list_boards(&self, who: &Identity, org: &UserId) -> Result<Vec<BoardView>> {
        let member = self
            .board_member(who, org)
            .await?
            .ok_or_else(|| PynError::OrgNotFound(org.to_string()))?;
        let found = self.meta.boards().boards(&member.org).await?;
        Ok(found
            .into_iter()
            .map(|b| member.view(who, org, b))
            .collect())
    }

    /// A member and the board; `BoardNotFound` to anyone else.
    pub(super) async fn readable_board(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
    ) -> Result<(Member, Board)> {
        let member = self
            .board_member(who, org)
            .await?
            .ok_or(PynError::BoardNotFound(number))?;
        let board = self.meta.boards().board(&member.org, number).await?;
        Ok((member, board))
    }

    pub async fn get_board(&self, who: &Identity, org: &UserId, number: u64) -> Result<BoardView> {
        let (member, board) = self.readable_board(who, org, number).await?;
        Ok(member.view(who, org, board))
    }

    /// What every board write asks of the organization, before any board is read.
    pub(super) async fn writable_boards(&self, org: &UserId) -> Result<()> {
        self.access.require_org_open(org).await?;
        self.access.ensure_owner_writable(org).await
    }

    /// Refuses a caller who does not manage the board, and counts the write of one who does.
    async fn allow_board_write(
        &self,
        who: &Identity,
        org: &UserId,
        manages: bool,
        host: &dyn IssueHost,
    ) -> Result<()> {
        if !manages {
            return Err(PynError::NotOrgOwner(org.to_string()));
        }
        host.count_issue_write(&who.user, IssueWrite::Change, true)
            .await
    }

    /// The member and board of a caller allowed to change it.
    async fn managed_board(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<(Member, Board)> {
        let member = self
            .board_writer(who, org)
            .await?
            .ok_or(PynError::BoardNotFound(number))?;
        self.writable_boards(org).await?;
        let board = self.meta.boards().board(&member.org, number).await?;
        self.allow_board_write(who, org, member.manages(&board), host)
            .await?;
        Ok((member, board))
    }

    async fn audit_board(&self, who: &Identity, org: &UserId, detail: String) -> Result<()> {
        let entry = self.audit_entry(who.into(), AuditAction::BoardChanged, detail);
        self.audit
            .record(&AuditScope::Org(org.clone()), entry)
            .await
    }

    /// A board of the organization, or of the team named by `team`.
    pub async fn create_board(
        &self,
        who: &Identity,
        org: &UserId,
        title: &str,
        description: String,
        team: Option<&str>,
        host: &dyn IssueHost,
    ) -> Result<BoardView> {
        let title = validate_board_title(title)?;
        validate_board_description(&description)?;
        let member = self
            .board_writer(who, org)
            .await?
            .ok_or_else(|| PynError::OrgNotFound(org.to_string()))?;
        self.writable_boards(org).await?;
        let missing = |slug: &str| PynError::TeamNotFound {
            org: org.to_string(),
            team: slug.to_string(),
        };
        let team = match team {
            Some(slug) => {
                let found = member.teams.iter().find(|t| t.slug == slug);
                Some(found.ok_or_else(|| missing(slug))?)
            }
            None => None,
        };
        let manages = member.owner || team.is_some_and(|t| member.leads.contains(&t.id));
        self.allow_board_write(who, org, manages, host).await?;
        let new = NewBoard {
            title,
            description,
            team: team.map(|t| t.id.clone()),
            now: self.clock.now(),
        };
        let made = self
            .meta
            .boards()
            .create_board(&member.org, new, who.into())
            .await?;
        let Some(made) = made else {
            // Either the organization or the team was deleted meanwhile.
            self.access.org(org).await?;
            return Err(missing(team.map_or("", |t| &t.slug)));
        };
        let detail = format!("board {} created: {}", made.number, made.title);
        self.audit_board(who, org, detail).await?;
        Ok(member.view(who, org, made))
    }

    pub async fn edit_board(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        mut edit: BoardEdit,
        host: &dyn IssueHost,
    ) -> Result<BoardView> {
        if let Some(title) = edit.title.take() {
            edit.title = Some(validate_board_title(&title)?);
        }
        if let Some(text) = &edit.description {
            validate_board_description(text)?;
        }
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let (before, after) = self
            .meta
            .boards()
            .edit_board(&member.org, number, edit, who.into(), self.clock.now())
            .await?;
        if before != after {
            let detail = format!("board {number} edited: {}", after.title);
            self.audit_board(who, org, detail).await?;
        }
        Ok(member.view(who, org, after))
    }

    pub async fn delete_board(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let gone = self
            .meta
            .boards()
            .delete_board(&member.org, number, who.into(), self.clock.now())
            .await?;
        let detail = format!("board {number} deleted: {}", gone.title);
        self.audit_board(who, org, detail).await
    }

    pub async fn add_board_status(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        name: &str,
        host: &dyn IssueHost,
    ) -> Result<BoardView> {
        let name = validate_status_name(name)?;
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let after = self
            .meta
            .boards()
            .add_board_status(&member.org, number, &name, who.into(), self.clock.now())
            .await?;
        let detail = format!("board {number} status added: {name}");
        self.audit_board(who, org, detail).await?;
        Ok(member.view(who, org, after))
    }

    pub async fn rename_board_status(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        status: u64,
        name: &str,
        host: &dyn IssueHost,
    ) -> Result<BoardView> {
        let name = validate_status_name(name)?;
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let (old, after) = self
            .meta
            .boards()
            .rename_board_status(
                &member.org,
                number,
                status,
                &name,
                who.into(),
                self.clock.now(),
            )
            .await?;
        if old != name {
            let detail = format!("board {number} status renamed: {old} -> {name}");
            self.audit_board(who, org, detail).await?;
        }
        Ok(member.view(who, org, after))
    }

    /// Items of the status go to `move_to`, or to no status.
    pub async fn remove_board_status(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        status: u64,
        move_to: Option<u64>,
        host: &dyn IssueHost,
    ) -> Result<BoardView> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let (gone, after) = self
            .meta
            .boards()
            .remove_board_status(
                &member.org,
                number,
                status,
                move_to,
                who.into(),
                self.clock.now(),
            )
            .await?;
        let detail = format!("board {number} status removed: {}", gone.name);
        self.audit_board(who, org, detail).await?;
        Ok(member.view(who, org, after))
    }

    pub async fn reorder_board_statuses(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        order: &[u64],
        host: &dyn IssueHost,
    ) -> Result<BoardView> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let (changed, after) = self
            .meta
            .boards()
            .reorder_board_statuses(&member.org, number, order, who.into(), self.clock.now())
            .await?;
        if changed {
            let detail = format!("board {number} statuses reordered");
            self.audit_board(who, org, detail).await?;
        }
        Ok(member.view(who, org, after))
    }
}
