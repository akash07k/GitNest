use gitnest::config::{NotificationPolicy, SyncMode};
use wxdragon::prelude::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum NotificationPolicyScope {
    Global,
    Repository,
}

pub(crate) fn notification_policy_choice(
    parent: &impl WxWidget,
    sizer: BoxSizer,
    scope: NotificationPolicyScope,
    current: Option<NotificationPolicy>,
) -> Choice {
    let label = StaticText::builder(parent)
        .with_label("&Automatic sync notifications:")
        .build();
    let choice = Choice::builder(parent).build();
    if scope == NotificationPolicyScope::Repository {
        choice.append("Use global policy");
    }
    choice.append("Attention only");
    choice.append("All results");
    choice.append("Off");
    let offset = usize::from(scope == NotificationPolicyScope::Repository);
    let index = match current {
        None if scope == NotificationPolicyScope::Repository => 0,
        Some(NotificationPolicy::Attention) | None => offset,
        Some(NotificationPolicy::All) => offset + 1,
        Some(NotificationPolicy::Off) => offset + 2,
    };
    choice.set_selection(u32::try_from(index).expect("notification policy index fits u32"));
    choice.set_accessibility_label("Automatic sync notifications");
    sizer.add(&label, 0, SizerFlag::All, 6);
    sizer.add(
        &choice,
        0,
        SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
        6,
    );
    choice
}

pub(crate) fn selected_notification_policy(
    choice: Choice,
    scope: NotificationPolicyScope,
) -> Option<NotificationPolicy> {
    let selected = choice.get_selection().unwrap_or_default();
    match (scope, selected) {
        (NotificationPolicyScope::Repository, 0) => None,
        (NotificationPolicyScope::Repository, 1) | (NotificationPolicyScope::Global, 0) => {
            Some(NotificationPolicy::Attention)
        }
        (NotificationPolicyScope::Repository, 2) | (NotificationPolicyScope::Global, 1) => {
            Some(NotificationPolicy::All)
        }
        _ => Some(NotificationPolicy::Off),
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum SyncModeScope {
    Global,
    Repository,
}

pub(crate) fn sync_mode_choice(
    parent: &impl WxWidget,
    sizer: BoxSizer,
    scope: SyncModeScope,
    current: Option<SyncMode>,
) -> Choice {
    let label = StaticText::builder(parent)
        .with_label("&Synchronization policy:")
        .build();
    let choice = Choice::builder(parent).build();
    if scope == SyncModeScope::Repository {
        choice.append("Use global policy");
    }
    choice.append(SyncMode::PullOnly.label());
    choice.append(SyncMode::PushOnly.label());
    choice.append(SyncMode::TwoWay.label());
    let index = match (scope, current) {
        (SyncModeScope::Repository, None) => 0,
        (_, Some(SyncMode::PullOnly)) => usize::from(scope == SyncModeScope::Repository),
        (_, Some(SyncMode::PushOnly)) => usize::from(scope == SyncModeScope::Repository) + 1,
        (_, Some(SyncMode::TwoWay)) => usize::from(scope == SyncModeScope::Repository) + 2,
        (SyncModeScope::Global, None) => 2,
    };
    choice.set_selection(u32::try_from(index).expect("sync mode choice index fits u32"));
    choice.set_accessibility_label("Synchronization policy");
    sizer.add(&label, 0, SizerFlag::All, 6);
    sizer.add(
        &choice,
        0,
        SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
        6,
    );
    choice
}

pub(crate) fn selected_sync_mode(choice: Choice, scope: SyncModeScope) -> Option<SyncMode> {
    let selected = choice.get_selection().unwrap_or_default();
    match (scope, selected) {
        (SyncModeScope::Repository, 0) => None,
        (SyncModeScope::Repository, 1) | (SyncModeScope::Global, 0) => Some(SyncMode::PullOnly),
        (SyncModeScope::Repository, 2) | (SyncModeScope::Global, 1) => Some(SyncMode::PushOnly),
        _ => Some(SyncMode::TwoWay),
    }
}
