use wxdragon::prelude::*;

use super::footer;
use crate::runtime::PreviewItem;

pub(crate) fn confirm_sync_preview(
    parent: &impl WxWidget,
    previews: &[PreviewItem],
    on_open: impl FnOnce(Dialog, TextCtrl, Button, Button),
) -> bool {
    let dialog = Dialog::builder(parent, "Preview synchronization")
        .with_size(820, 600)
        .build();
    let layout = BoxSizer::builder(Orientation::Vertical).build();
    let list = ListCtrl::builder(&dialog)
        .with_style(ListCtrlStyle::Report)
        .build();
    list.set_accessibility_label("Sync preview repositories");
    for (column, (label, width)) in [
        ("Repository", 180),
        ("Policy", 100),
        ("Incoming", 90),
        ("Outgoing", 90),
        ("Pull", 70),
        ("Push", 70),
        ("State", 220),
    ]
    .into_iter()
    .enumerate()
    {
        list.insert_column(
            i64::try_from(column).expect("preview column index fits i64"),
            label,
            ListColumnFormat::Left,
            dialog.from_dip_int(width),
        );
    }
    let mut details = Vec::new();
    for (row, item) in previews.iter().enumerate() {
        let preview = &item.preview;
        let state = preview.blocker.as_deref().unwrap_or_else(|| {
            preview.warning.as_deref().unwrap_or(if preview.dirty {
                "Dirty worktree"
            } else {
                "Ready"
            })
        });
        let row = i64::try_from(row).expect("preview row index fits i64");
        let values = [
            item.name.clone(),
            preview.mode.label().into(),
            preview.incoming_commits.to_string(),
            preview.outgoing_commits.to_string(),
            if preview.planned_pull { "Yes" } else { "No" }.into(),
            if preview.planned_push { "Yes" } else { "No" }.into(),
            state.to_owned(),
        ];
        list.insert_item(row, &values[0], None);
        for (column, value) in values.iter().enumerate().skip(1) {
            list.set_item_text_by_column(
                row,
                i32::try_from(column).expect("preview column index fits i32"),
                value,
            );
        }
        let branch = preview.branch.as_deref().unwrap_or("Not checked");
        let upstream = preview.upstream.as_deref().unwrap_or("Not checked");
        let push_target = preview.push_target.as_deref().unwrap_or("No push target");
        details.push(format!(
            "{}\r\nPolicy: {}\r\nBranch: {}\r\nUpstream: {}\r\nPush target: {}\r\nIncoming: {} commit(s)\r\nOutgoing: {} commit(s)\r\nDirty worktree: {}\r\nState: {}",
            item.name,
            preview.mode.label(),
            branch,
            upstream,
            push_target,
            preview.incoming_commits,
            preview.outgoing_commits,
            if preview.dirty { "Yes" } else { "No" },
            state,
        ));
    }
    layout.add(&list, 1, SizerFlag::Expand | SizerFlag::All, 8);
    let details = TextCtrl::builder(&dialog)
        .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
        .with_value(&details.join("\r\n\r\n"))
        .with_size(Size::new(-1, dialog.from_dip_int(160)))
        .build();
    details.set_accessibility_label("Sync preview details");
    layout.add(&details, 0, SizerFlag::Expand | SizerFlag::All, 8);

    let (sync, cancel) = footer(dialog, layout, "&Sync");
    sync.set_accessibility_label("Sync previewed repositories");
    cancel.set_label("&Cancel");
    cancel.set_accessibility_label("Cancel sync preview");
    cancel.set_default();
    let blocked = previews.is_empty() || previews.iter().any(|item| item.preview.blocker.is_some());
    sync.enable(!blocked);
    on_open(dialog, details, sync, cancel);
    dialog.set_sizer(layout, true);
    dialog.centre();
    let confirmed = dialog.show_modal() == ID_OK;
    dialog.destroy();
    confirmed
}
