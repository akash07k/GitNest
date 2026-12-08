use wxdragon::prelude::*;

use super::footer;

const DOWNLOAD_UPDATE_LABEL: &str = "&Download && restart";
const LATER_UPDATE_LABEL: &str = "&Later";

pub(crate) fn confirm_update(parent: &impl WxWidget, version: &str, release_notes: &str) -> bool {
    let dialog = Dialog::builder(parent, "Update GitNest")
        .with_size(640, 480)
        .build();
    let layout = BoxSizer::builder(Orientation::Vertical).build();
    let summary = StaticText::builder(&dialog)
        .with_label(&format!(
            "GitNest {version} is available. Download it and restart now?"
        ))
        .build();
    layout.add(&summary, 0, SizerFlag::All, 8);
    let label = StaticText::builder(&dialog)
        .with_label("What's new")
        .build();
    layout.add(&label, 0, SizerFlag::All, 8);
    let notes = TextCtrl::builder(&dialog)
        .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
        .with_value(release_notes)
        .build();
    notes.set_accessibility_label("GitNest release notes");
    layout.add(
        &notes,
        1,
        SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
        8,
    );
    let (download, later) = footer(dialog, layout, DOWNLOAD_UPDATE_LABEL);
    download.set_accessibility_label("Download and restart");
    later.set_label(LATER_UPDATE_LABEL);
    later.set_accessibility_label("Later");
    dialog.set_sizer(layout, true);
    dialog.centre();
    let confirmed = dialog.show_modal() == ID_OK;
    dialog.destroy();
    confirmed
}

#[cfg(test)]
mod tests {
    use super::{DOWNLOAD_UPDATE_LABEL, LATER_UPDATE_LABEL};

    #[test]
    fn update_dialog_buttons_have_mnemonics() {
        assert!(DOWNLOAD_UPDATE_LABEL.starts_with('&'));
        assert!(DOWNLOAD_UPDATE_LABEL.contains("&&"));
        assert!(LATER_UPDATE_LABEL.starts_with('&'));
    }
}
