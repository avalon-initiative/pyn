use std::sync::Arc;

use pyn_core::contract::{Access, Store, Webhooks};
use pyn_core::memory::{MemoryAccessStore, MemoryMetadataStore, MemoryWebhookStore};

fn memory() -> (Store, Access, Webhooks) {
    let access = MemoryAccessStore::new();
    let hooks = Arc::new(MemoryWebhookStore::new().with_watchers(&access));
    (
        Arc::new(MemoryMetadataStore::new().with_outbox(hooks.clone())),
        Arc::new(access.with_outbox(hooks.clone())),
        hooks,
    )
}

#[tokio::test]
async fn changes_queue_their_events_in_order() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::changes_queue_their_events_in_order(meta, access, hooks).await;
}

#[tokio::test]
async fn disabling_an_account_disables_the_webhooks_it_created() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::disabling_an_account_disables_the_webhooks_it_created(meta, access, hooks)
        .await;
}

#[tokio::test]
async fn repository_events_reach_only_their_repository_webhooks() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::repository_events_reach_only_their_repository_webhooks(meta, access, hooks)
        .await;
}

#[tokio::test]
async fn organization_events_reach_only_their_organization() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::organization_events_reach_only_their_organization(meta, access, hooks)
        .await;
}

#[tokio::test]
async fn a_webhook_created_meanwhile_counts_against_the_cap() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::a_webhook_created_meanwhile_counts_against_the_cap(meta, access, hooks)
        .await;
}

#[tokio::test]
async fn revisions_policy_and_membership_reach_the_repository_webhooks() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::revisions_policy_and_membership_reach_the_repository_webhooks(
        meta, access, hooks,
    )
    .await;
}

#[tokio::test]
async fn a_membership_event_is_written_with_its_change_or_not_at_all() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::a_membership_event_is_written_with_its_change_or_not_at_all(
        meta, access, hooks,
    )
    .await;
}

#[tokio::test]
async fn a_failing_event_leaves_branch_and_pull_changes_unwritten() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::a_failing_event_leaves_branch_and_pull_changes_unwritten(
        meta, access, hooks,
    )
    .await;
}

#[tokio::test]
async fn lock_changes_queue_their_events() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::lock_changes_queue_their_events(meta, access, hooks).await;
}

#[tokio::test]
async fn lock_events_read_back_by_repository_and_cursor() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::lock_events_read_back_by_repository_and_cursor(meta, access, hooks).await;
}

#[tokio::test]
async fn refused_changes_queue_no_event() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::refused_changes_queue_no_event(meta, access, hooks).await;
}

#[tokio::test]
async fn watchers_are_queued_the_events_their_level_asks_for() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::watchers_are_queued_the_events_their_level_asks_for(meta, access, hooks)
        .await;
}

#[tokio::test]
async fn revoked_access_stops_notifications() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::revoked_access_stops_notifications(meta, access, hooks).await;
}

#[tokio::test]
async fn an_expiring_lease_raises_one_event_across_servers() {
    let (meta, access, hooks) = memory();
    pyn_core::contract::an_expiring_lease_raises_one_event_across_servers(meta, access, hooks)
        .await;
}

#[tokio::test]
async fn a_key_rotation_changes_seeds_and_webhook_secrets_together() {
    let (_, access, hooks) = memory();
    pyn_core::contract::a_key_rotation_changes_seeds_and_webhook_secrets_together(access, hooks)
        .await;
}

#[tokio::test]
async fn only_unencrypted_rows_are_encrypted_and_once() {
    let (_, access, hooks) = memory();
    pyn_core::contract::only_unencrypted_rows_are_encrypted_and_once(access, hooks).await;
}
