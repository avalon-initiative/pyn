//! Pull request reviews: submit and dismiss reviews, line comment threads, review requests and the review rule.

use axum::extract::State;
use pyn_core::pull::PullRequest;
use pyn_core::repositories::OpenRepo;
use pyn_core::review::{Review, ReviewRequest, ReviewRule, ReviewState, Side, ThreadComment};
use pyn_core::service::{LineComment, ReviewBlock, SubmitReview, ThreadView};
use pyn_core::{PynError, RepoPath, ReviewerSearch, UserId};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{RepoCaller, RepoReader};
use crate::extract::{Path, Query};
use crate::json::Json;
use crate::pulls_api::{Idents, hex, idents, who};
use crate::self_service_api::public_identity;
use crate::{ApiResult, AppState, RepoAddress};

pub(crate) fn state_dto(s: ReviewState) -> api::PullReviewState {
    match s {
        ReviewState::Comment => api::PullReviewState::Comment,
        ReviewState::Approve => api::PullReviewState::Approve,
        ReviewState::RequestChanges => api::PullReviewState::RequestChanges,
    }
}

fn side_dto(s: Side) -> api::DiffSide {
    match s {
        Side::Left => api::DiffSide::Left,
        Side::Right => api::DiffSide::Right,
    }
}

fn side_of(s: api::DiffSide) -> Side {
    match s {
        api::DiffSide::Left => Side::Left,
        api::DiffSide::Right => Side::Right,
    }
}

fn rule_dto(r: ReviewRule) -> api::PullReviewRule {
    api::PullReviewRule {
        required_approvals: r.required_approvals,
        dismiss_stale_approvals: r.dismiss_stale_approvals,
        block_on_requested_changes: r.block_on_requested_changes,
    }
}

fn line_comment(c: api::PullLineComment) -> ApiResult<LineComment> {
    Ok(LineComment {
        path: RepoPath::new(&c.path)?,
        side: side_of(c.side),
        line: c.line,
        body: c.body,
    })
}

fn review_dto(r: &Review, head: Option<&str>, ids: &Idents) -> api::PullReview {
    let commit = r.commit.to_hex();
    api::PullReview {
        id: r.id,
        reviewer: who(ids, &r.reviewer),
        state: state_dto(r.state),
        body: r.body.clone(),
        stale: head != Some(commit.as_str()),
        commit,
        submitted_at: r.submitted_at,
        dismissed: r.dismissed.as_ref().map(|d| api::PullReviewDismissal {
            by: who(ids, &d.by),
            at: d.at,
            message: d.message.clone(),
        }),
    }
}

fn comment_dto(c: &ThreadComment, ids: &Idents) -> api::PullThreadComment {
    api::PullThreadComment {
        id: c.id,
        author: who(ids, &c.author),
        body: c.body.clone(),
        created_at: c.created_at,
        review: c.review,
    }
}

fn thread_dto(v: &ThreadView, ids: &Idents) -> api::PullThread {
    let t = &v.thread;
    api::PullThread {
        id: t.id,
        path: t.path.to_string(),
        side: side_dto(t.side),
        line: v.line,
        original_line: t.line,
        commit: t.commit.to_hex(),
        outdated: v.outdated,
        resolved: t.resolved.is_some(),
        resolved_by: t.resolved.as_ref().map(|(u, _)| who(ids, u)),
        resolved_at: t.resolved.as_ref().map(|(_, at)| *at),
        comments: t.comments.iter().map(|c| comment_dto(c, ids)).collect(),
    }
}

async fn threads_dto(s: &AppState, views: &[ThreadView]) -> ApiResult<Vec<api::PullThread>> {
    let users: Vec<UserId> = views
        .iter()
        .flat_map(|v| {
            v.thread
                .comments
                .iter()
                .map(|c| c.author.clone())
                .chain(v.thread.resolved.as_ref().map(|(u, _)| u.clone()))
        })
        .collect();
    let ids = idents(s, users).await?;
    Ok(views.iter().map(|v| thread_dto(v, &ids)).collect())
}

fn request_dto(r: &ReviewRequest, ids: &Idents) -> api::PullReviewRequest {
    api::PullReviewRequest {
        reviewer: who(ids, &r.reviewer),
        requested_by: who(ids, &r.requested_by),
        requested_at: r.requested_at,
    }
}

async fn requests_dto(
    s: &AppState,
    requests: &[ReviewRequest],
) -> ApiResult<Vec<api::PullReviewRequest>> {
    let users = requests
        .iter()
        .flat_map(|r| [r.reviewer.clone(), r.requested_by.clone()])
        .collect();
    let ids = idents(s, users).await?;
    Ok(requests.iter().map(|r| request_dto(r, &ids)).collect())
}

/// The merge box's review data for a pull request.
pub(crate) async fn review_status_dto(
    s: &AppState,
    repo: &OpenRepo,
    p: &PullRequest,
) -> ApiResult<api::PullReviewStatus> {
    let st = repo.service.review_status(p).await?;
    let mut users: Vec<UserId> = st.verdicts.iter().map(|v| v.reviewer.clone()).collect();
    users.extend(
        st.requested
            .iter()
            .flat_map(|r| [r.reviewer.clone(), r.requested_by.clone()]),
    );
    let ids = idents(s, users).await?;
    Ok(api::PullReviewStatus {
        rule: rule_dto(st.rule),
        approvals: st.approvals,
        stale_approvals: st.stale_approvals,
        changes_requested_by: st.changes_requested.iter().map(|u| who(&ids, u)).collect(),
        reviewers: st
            .verdicts
            .iter()
            .map(|v| api::PullReviewer {
                reviewer: who(&ids, &v.reviewer),
                state: state_dto(v.state),
                review: v.review,
                commit: v.commit.to_hex(),
                submitted_at: v.at,
                stale: v.stale,
            })
            .collect(),
        requested_reviewers: st.requested.iter().map(|r| request_dto(r, &ids)).collect(),
        unresolved_threads: st.unresolved_threads,
        blocked_by: st.blocked.map(|b| match b {
            ReviewBlock::ApprovalsRequired { .. } => api::PullReviewBlock::ApprovalsRequired,
            ReviewBlock::ChangesRequested(_) => api::PullReviewBlock::ChangesRequested,
        }),
    })
}

async fn reviews_dto(
    s: &AppState,
    repo: &OpenRepo,
    number: u64,
    reviews: &[Review],
) -> ApiResult<Vec<api::PullReview>> {
    let p = repo.service.get_pull(number).await?;
    let head = repo
        .service
        .pull_head(&p)
        .await
        .ok()
        .flatten()
        .map(|c| c.to_hex());
    let users = reviews
        .iter()
        .flat_map(|r| {
            std::iter::once(r.reviewer.clone()).chain(r.dismissed.as_ref().map(|d| d.by.clone()))
        })
        .collect();
    let ids = idents(s, users).await?;
    Ok(reviews
        .iter()
        .map(|r| review_dto(r, head.as_deref(), &ids))
        .collect())
}

#[utoipa::path(get, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/reviews",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number")),
    responses((status = 200, body = Vec<api::PullReview>, description = "every review, oldest first, dismissed ones included"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found")))]
/// The reviews of a pull request
pub(crate) async fn list_reviews(
    State(s): State<AppState>,
    RepoReader { repo, .. }: RepoReader,
    Path((_, _, number)): Path<(String, String, u64)>,
) -> ApiResult<Json<Vec<api::PullReview>>> {
    let reviews = repo.service.pull_reviews(number).await?;
    Ok(Json(reviews_dto(&s, &repo, number, &reviews).await?))
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/reviews",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number")),
    request_body = api::SubmitPullReview,
    responses((status = 200, body = api::PullReview),
              (status = 400, body = api::ErrorBody, description = "invalid_request: a missing body, the author approving or requesting changes, a line that is not in the diff"),
              (status = 403, body = api::ErrorBody, description = "approve and request_changes need the checkin permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found"),
              (status = 409, body = api::ErrorBody, description = "pull_request_not_open, or pull_head_moved when `commit` is not the head")))]
/// Review a pull request: comment, approve or request changes, with line comments
pub(crate) async fn submit_review(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Path((_, _, number)): Path<(String, String, u64)>,
    Json(req): Json<api::SubmitPullReview>,
) -> ApiResult<Json<api::PullReview>> {
    let request = SubmitReview {
        state: match req.state {
            api::PullReviewState::Comment => ReviewState::Comment,
            api::PullReviewState::Approve => ReviewState::Approve,
            api::PullReviewState::RequestChanges => ReviewState::RequestChanges,
        },
        body: req.body.unwrap_or_default(),
        commit: req
            .commit
            .as_deref()
            .map(|c| hex(repo.service.algorithm(), c, "commit"))
            .transpose()?,
        comments: req
            .comments
            .into_iter()
            .map(line_comment)
            .collect::<ApiResult<_>>()?,
    };
    let review = repo.service.submit_review(&who_, number, request).await?;
    let mut out = reviews_dto(&s, &repo, number, std::slice::from_ref(&review)).await?;
    out.pop()
        .map(Json)
        .ok_or_else(|| PynError::ReviewNotFound(review.id).into())
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/reviews/{review}/dismiss",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number"),
           ("review" = u64, Path, description = "the review's id")),
    request_body = api::DismissPullReview,
    responses((status = 200, body = api::PullReview),
              (status = 400, body = api::ErrorBody, description = "invalid_request: no message, a comment review, or one already dismissed"),
              (status = 403, body = api::ErrorBody, description = "needs the manage_roles permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found or review_not_found")))]
/// Dismiss an approval or a request for changes so it no longer counts
pub(crate) async fn dismiss_review(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Path((_, _, number, id)): Path<(String, String, u64, u64)>,
    Json(req): Json<api::DismissPullReview>,
) -> ApiResult<Json<api::PullReview>> {
    let review = repo
        .service
        .dismiss_review(&who_, number, id, &req.message)
        .await?;
    let mut out = reviews_dto(&s, &repo, number, std::slice::from_ref(&review)).await?;
    out.pop()
        .map(Json)
        .ok_or_else(|| PynError::ReviewNotFound(review.id).into())
}

#[utoipa::path(get, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/threads",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number")),
    responses((status = 200, body = Vec<api::PullThread>, description = "the line comment threads, oldest first, placed on the diff as it is now"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found")))]
/// The line comment threads of a pull request
pub(crate) async fn list_threads(
    State(s): State<AppState>,
    RepoReader { repo, .. }: RepoReader,
    Path((_, _, number)): Path<(String, String, u64)>,
) -> ApiResult<Json<Vec<api::PullThread>>> {
    let views = repo.service.pull_threads(number).await?;
    Ok(Json(threads_dto(&s, &views).await?))
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/threads",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number")),
    request_body = api::CreatePullThread,
    responses((status = 200, body = api::PullThread),
              (status = 400, body = api::ErrorBody, description = "invalid_request: an empty body, or a path or line that is not in the diff"),
              (status = 403, body = api::ErrorBody, description = "needs the read permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found"),
              (status = 409, body = api::ErrorBody, description = "pull_request_not_open, or pull_head_moved when `commit` is not the head")))]
/// Comment on a line of an open pull request's diff, starting a thread
pub(crate) async fn create_thread(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Path((_, _, number)): Path<(String, String, u64)>,
    Json(req): Json<api::CreatePullThread>,
) -> ApiResult<Json<api::PullThread>> {
    let commit = req
        .commit
        .as_deref()
        .map(|c| hex(repo.service.algorithm(), c, "commit"))
        .transpose()?;
    let view = repo
        .service
        .comment_line(&who_, number, line_comment(req.comment)?, commit)
        .await?;
    let mut out = threads_dto(&s, std::slice::from_ref(&view)).await?;
    out.pop()
        .map(Json)
        .ok_or_else(|| PynError::ReviewThreadNotFound(view.thread.id).into())
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/threads/{thread}/replies",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number"),
           ("thread" = u64, Path, description = "the thread's id")),
    request_body = api::ReplyPullThread,
    responses((status = 200, body = api::PullThreadComment),
              (status = 400, body = api::ErrorBody, description = "invalid_request for an empty or oversized reply"),
              (status = 403, body = api::ErrorBody, description = "needs the read permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found or review_thread_not_found")))]
/// Reply to a line comment thread
pub(crate) async fn reply_thread(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Path((_, _, number, thread)): Path<(String, String, u64, u64)>,
    Json(req): Json<api::ReplyPullThread>,
) -> ApiResult<Json<api::PullThreadComment>> {
    let c = repo
        .service
        .reply_thread(&who_, number, thread, &req.body)
        .await?;
    let ids = idents(&s, vec![c.author.clone()]).await?;
    Ok(Json(comment_dto(&c, &ids)))
}

async fn set_resolved(
    s: &AppState,
    caller: RepoCaller,
    number: u64,
    thread: u64,
    resolved: bool,
) -> ApiResult<Json<api::PullThread>> {
    let view = caller
        .repo
        .service
        .resolve_thread(&caller.principal, number, thread, resolved)
        .await?;
    let mut out = threads_dto(s, std::slice::from_ref(&view)).await?;
    out.pop()
        .map(Json)
        .ok_or_else(|| PynError::ReviewThreadNotFound(view.thread.id).into())
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/threads/{thread}/resolve",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number"),
           ("thread" = u64, Path, description = "the thread's id")),
    responses((status = 200, body = api::PullThread),
              (status = 403, body = api::ErrorBody, description = "only the thread's author, the pull request's author, or someone with the checkin permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found or review_thread_not_found")))]
/// Mark a line comment thread resolved
pub(crate) async fn resolve_thread(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, number, thread)): Path<(String, String, u64, u64)>,
) -> ApiResult<Json<api::PullThread>> {
    set_resolved(&s, caller, number, thread, true).await
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/threads/{thread}/unresolve",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number"),
           ("thread" = u64, Path, description = "the thread's id")),
    responses((status = 200, body = api::PullThread),
              (status = 403, body = api::ErrorBody, description = "only the thread's author, the pull request's author, or someone with the checkin permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found or review_thread_not_found")))]
/// Reopen a resolved line comment thread
pub(crate) async fn unresolve_thread(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, number, thread)): Path<(String, String, u64, u64)>,
) -> ApiResult<Json<api::PullThread>> {
    set_resolved(&s, caller, number, thread, false).await
}

#[derive(Deserialize)]
pub(crate) struct CandidateQuery {
    q: Option<String>,
    team: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

#[utoipa::path(get, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/reviewer-candidates",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number"),
           ("q" = Option<String>, Query, description = "keeps accounts whose name or visible display name, and teams whose slug or name, contain this text, ignoring case; at most 64 characters"),
           ("team" = Option<String>, Query, description = "keeps the accounts in this team, one of `teams`"),
           ("after" = Option<String>, Query, description = "return accounts after this account name"),
           ("limit" = Option<usize>, Query, description = "page size, default 50, max 200")),
    responses((status = 200, body = api::PullReviewerCandidates, description = "active accounts other than the author whose role grants checkin, never with an email address, role or hidden field"),
              (status = 400, body = api::ErrorBody, description = "invalid_request for a search over 64 characters"),
              (status = 403, body = api::ErrorBody, description = "only the author while they have a role here, or someone with the checkin permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found, or team_not_found for a `team` that is not listed to the caller"),
              (status = 409, body = api::ErrorBody, description = "pull_request_not_open")))]
/// Who can be asked to review a pull request
pub(crate) async fn reviewer_candidates(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        identity,
    }: RepoCaller,
    Path((_, _, number)): Path<(String, String, u64)>,
    Query(q): Query<CandidateQuery>,
) -> ApiResult<Json<api::PullReviewerCandidates>> {
    let p = repo.service.reviewer_pull(&who_, number).await?;
    let found = s
        .access
        .reviewer_candidates(
            &identity,
            &repo.record.id,
            &p.author,
            ReviewerSearch {
                query: q.q.as_deref(),
                team: q.team.as_deref(),
                after: q.after.as_deref(),
                limit: crate::page_size(q.limit),
            },
        )
        .await?;
    Ok(Json(api::PullReviewerCandidates {
        reviewers: found
            .reviewers
            .into_iter()
            .map(|(user, profile)| public_identity(&user, profile))
            .collect(),
        teams: found
            .teams
            .into_iter()
            .map(|t| api::PullReviewerTeam {
                slug: t.slug,
                name: t.name,
            })
            .collect(),
        next_after: found.next_after,
    }))
}

#[utoipa::path(post, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/reviewers",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number")),
    request_body = api::RequestPullReviewers,
    responses((status = 200, body = Vec<api::PullReviewRequest>, description = "every open request, oldest first"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: no reviewers or too many, the author, or an account without the checkin permission here"),
              (status = 403, body = api::ErrorBody, description = "only the author, or someone with the checkin permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found"),
              (status = 409, body = api::ErrorBody, description = "pull_request_not_open")))]
/// Ask people to review a pull request
pub(crate) async fn request_reviewers(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Path((_, _, number)): Path<(String, String, u64)>,
    Json(req): Json<api::RequestPullReviewers>,
) -> ApiResult<Json<Vec<api::PullReviewRequest>>> {
    let mut reviewers = Vec::with_capacity(req.reviewers.len());
    for name in req
        .reviewers
        .iter()
        .take(pyn_core::review::REVIEW_REQUEST_MAX + 1)
    {
        reviewers.push(
            s.access
                .principal(&repo.record.id, &UserId::new(name))
                .await?,
        );
    }
    let requests = repo
        .service
        .request_reviews(&who_, number, &reviewers)
        .await?;
    Ok(Json(requests_dto(&s, &requests).await?))
}

#[utoipa::path(delete, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/pulls/{number}/reviewers/{reviewer}",
    params(RepoAddress, ("number" = u64, Path, description = "the pull request's number"),
           ("reviewer" = String, Path, description = "the requested account")),
    responses((status = 200, body = Vec<api::PullReviewRequest>, description = "the requests that remain; removing one that is not there changes nothing"),
              (status = 403, body = api::ErrorBody, description = "only the author, or someone with the checkin permission"),
              (status = 404, body = api::ErrorBody, description = "pull_request_not_found")))]
/// Withdraw a review request
pub(crate) async fn remove_reviewer(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Path((_, _, number, reviewer)): Path<(String, String, u64, String)>,
) -> ApiResult<Json<Vec<api::PullReviewRequest>>> {
    let requests = repo
        .service
        .remove_review_request(&who_, number, &UserId::new(&reviewer))
        .await?;
    Ok(Json(requests_dto(&s, &requests).await?))
}

#[utoipa::path(get, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/review-rule", params(RepoAddress),
    responses((status = 200, body = api::PullReviewRule, description = "the rule pull requests must meet to merge; all zero and false when none is set")))]
/// The repository's review rule
pub(crate) async fn get_review_rule(
    RepoReader { repo, .. }: RepoReader,
) -> ApiResult<Json<api::PullReviewRule>> {
    Ok(Json(rule_dto(repo.service.review_rule().await?)))
}

#[utoipa::path(put, tag = "Pull requests", path = "/v1/repos/{owner}/{name}/review-rule", params(RepoAddress),
    request_body = api::PullReviewRule,
    responses((status = 200, body = api::PullReviewRule),
              (status = 400, body = api::ErrorBody, description = "invalid_request for more than 10 required approvals"),
              (status = 403, body = api::ErrorBody, description = "needs the manage_roles permission")))]
/// Set the repository's review rule
pub(crate) async fn set_review_rule(
    RepoCaller {
        repo,
        principal: who_,
        ..
    }: RepoCaller,
    Json(req): Json<api::PullReviewRule>,
) -> ApiResult<Json<api::PullReviewRule>> {
    let rule = repo
        .service
        .set_review_rule(
            &who_,
            ReviewRule {
                required_approvals: req.required_approvals,
                dismiss_stale_approvals: req.dismiss_stale_approvals,
                block_on_requested_changes: req.block_on_requested_changes,
            },
        )
        .await?;
    Ok(Json(rule_dto(rule)))
}
