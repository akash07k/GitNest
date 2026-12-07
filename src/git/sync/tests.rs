use super::*;

#[test]
fn failures_preserve_unknown_remote_outcome_and_action() {
    let failure = Git::failure_detail(
        Status::Failed,
        "push outcome may be unknown",
        Some(FailureCategory::UnknownRemoteOutcome),
    )
    .expect("failed sync has failure detail");
    assert_eq!(failure.category, FailureCategory::UnknownRemoteOutcome);
    assert!(failure.action.contains("Check the remote"));
}

#[test]
fn skipped_failures_have_stable_categories() {
    let failure = Git::failure_detail(
        Status::Skipped,
        "local and upstream histories diverged",
        None,
    )
    .expect("skipped sync has failure detail");
    assert_eq!(failure.category, FailureCategory::Divergence);
    assert_ne!(failure.action, "");
}

#[test]
fn push_lease_pins_the_destination_branch_and_its_observed_oid() {
    assert_eq!(
        push_lease_argument("refs/heads/main", "0123456789abcdef"),
        "--force-with-lease=refs/heads/main:0123456789abcdef"
    );
}
