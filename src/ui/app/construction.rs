use super::{
    ABOUT, ADD, Announcer, Application, ArtClient, ArtId, ArtProvider, BTreeMap, BoxSizer, Button,
    CHECK_UPDATES, COPY_DIAGNOSTICS, COPY_PATH, COPY_ROWS, Cell, Choice, Command, Config, Context,
    EXIT, EXPORT_REPOSITORIES, FIND_REPOSITORIES, Frame, HIDE, HISTORY, HWND, Hotkey,
    IMPORT_REPOSITORIES, LOGS, LaunchMode, ListColumnFormat, ListCtrl, ListCtrlStyle, Menu,
    MenuBar, OPEN_FOLDER, Orientation, PAUSE, PREFERENCES, PROPERTIES, Panel, PathBuf, PendingExit,
    PendingSearch, REMOVE, RESTORE, RETRY_SELECTED, Rc, RefCell, Result, Runtime, SYNC_ALL,
    SYNC_GROUP, SYNC_SELECTED, Size, SizerFlag, StartupPreference, StaticText, TRAY_SUMMARY,
    TaskBarIcon, TextCtrl, TextCtrlStyle, WxWidget, startup_mode, windows,
};

fn menu() -> MenuBar {
    MenuBar::builder()
        .append(
            Menu::builder()
                .append_item(
                    ADD,
                    "&Add Repository...\tCtrl+N",
                    "Add or clone a repository",
                )
                .append_item(
                    FIND_REPOSITORIES,
                    "&Find Repositories...",
                    "Find existing repositories in a folder",
                )
                .append_item(
                    IMPORT_REPOSITORIES,
                    "&Import Repository List...",
                    "Add repositories from a TOML list",
                )
                .append_item(
                    EXPORT_REPOSITORIES,
                    "&Export Repository List...",
                    "Save repository settings as TOML",
                )
                .append_item(
                    HIDE,
                    "&Hide to Tray",
                    "Keep synchronizing in the background",
                )
                .append_separator()
                .append_item(EXIT, "E&xit\tCtrl+Alt+X", "Stop GitNest")
                .build(),
            "&File",
        )
        .append(
            Menu::builder()
                .append_item(COPY_ROWS, "&Copy", "Copy selected repository rows")
                .append_item(COPY_PATH, "&Copy Path", "Copy selected repository paths")
                .append_item(
                    REMOVE,
                    "&Remove from GitNest...",
                    "Keep local files and Git history",
                )
                .append_separator()
                .append_item(PREFERENCES, "&Preferences...\tCtrl+,", "Global settings")
                .build(),
            "&Edit",
        )
        .append(
            Menu::builder()
                .append_item(
                    SYNC_SELECTED,
                    "Sync &Selected\tCtrl+R",
                    "Synchronize selected repositories",
                )
                .append_item(
                    RETRY_SELECTED,
                    "Retry &Needs Attention",
                    "Retry selected repositories with failed or skipped results",
                )
                .append_item(
                    SYNC_ALL,
                    "Sync &All Repositories\tCtrl+Shift+R",
                    "Synchronize all registered repositories",
                )
                .append_item(
                    SYNC_GROUP,
                    "Sync Current &Group",
                    "Synchronize repositories in the selected group",
                )
                .append_separator()
                .append_item(
                    PROPERTIES,
                    "&Properties...\tAlt+Enter",
                    "Edit repository settings",
                )
                .append_item(OPEN_FOLDER, "&Open Folder", "Open repository in Explorer")
                .build(),
            "&Repository",
        )
        .append(
            Menu::builder()
                .append_item(LOGS, "Open &Logs", "Open portable log folder")
                .append_item(
                    HISTORY,
                    "Synchronization &History...",
                    "View recent synchronization history",
                )
                .append_item(
                    COPY_DIAGNOSTICS,
                    "Copy &Diagnostics",
                    "Copy selected synchronization diagnostics",
                )
                .append_item(
                    CHECK_UPDATES,
                    "Check for &Updates...",
                    "Check GitHub Releases for a new GitNest version",
                )
                .append_item(ABOUT, "&About", "About GitNest")
                .build(),
            "&Help",
        )
        .build()
}

impl Application {
    pub(crate) fn create(
        root: PathBuf,
        config: Config,
        restore_signal: windows::RestoreSignal,
        exit_signal: windows::ExitSignal,
    ) -> Result<Rc<Self>> {
        let icon = ArtProvider::get_bitmap(
            ArtId::Information,
            ArtClient::Other,
            Some(Size::new(32, 32)),
        );
        let frame = Frame::builder()
            .with_title("GitNest")
            .with_size(Size::new(1100, 700))
            .build();
        wxdragon::app::set_top_window(&frame);
        let panel = Panel::builder(&frame).build();
        let layout = BoxSizer::builder(Orientation::Vertical).build();
        let filters = BoxSizer::builder(Orientation::Horizontal).build();
        let search_label = StaticText::builder(&panel).with_label("&Search:").build();
        let search = TextCtrl::builder(&panel).build();
        search.set_accessibility_label("Search repositories");
        let status_label = StaticText::builder(&panel).with_label("&Status:").build();
        let filter = Choice::builder(&panel).build();
        for choice in [
            "All",
            "Needs attention",
            "In progress",
            "Automatic sync off",
        ] {
            filter.append(choice);
        }
        filter.set_selection(0);
        filter.set_accessibility_label("Status filter");
        let group_label = StaticText::builder(&panel).with_label("&Group:").build();
        let group_filter = Choice::builder(&panel).build();
        group_filter.append("All groups");
        group_filter.set_selection(0);
        group_filter.set_accessibility_label("Repository group filter");
        filters.add(
            &search_label,
            0,
            SizerFlag::All | SizerFlag::AlignCenterVertical,
            6,
        );
        filters.add(&search, 1, SizerFlag::All, 6);
        filters.add(
            &status_label,
            0,
            SizerFlag::All | SizerFlag::AlignCenterVertical,
            6,
        );
        filters.add(&filter, 0, SizerFlag::All, 6);
        filters.add(
            &group_label,
            0,
            SizerFlag::All | SizerFlag::AlignCenterVertical,
            6,
        );
        filters.add(&group_filter, 0, SizerFlag::All, 6);
        layout.add_sizer(&filters, 0, SizerFlag::Expand, 0);
        let list = ListCtrl::builder(&panel)
            .with_style(ListCtrlStyle::Report)
            .build();
        list.set_accessibility_label("Repositories");
        for (column, (label, width)) in [
            ("Repository", 180),
            ("Group", 100),
            ("Status", 150),
            ("Branch", 100),
            ("Schedule", 160),
            ("Last Success", 180),
            ("Path", 330),
        ]
        .into_iter()
        .enumerate()
        {
            // The fixed seven-column layout is bounded by wxDragon's i64 index API.
            let column = i64::try_from(column).expect("fixed UI column index fits i64");
            list.insert_column(
                column,
                label,
                ListColumnFormat::Left,
                frame.from_dip_int(width),
            );
        }
        layout.add(&list, 1, SizerFlag::Expand | SizerFlag::All, 8);
        let details_label = StaticText::builder(&panel)
            .with_label("Repository &details:")
            .build();
        let announcer = match Announcer::new(HWND(details_label.get_handle())) {
            Ok(announcer) => Some(announcer),
            Err(error) => {
                log::error!("UIA announcements unavailable: {error:#}");
                None
            }
        };
        let details = TextCtrl::builder(&panel)
            .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
            .with_size(Size::new(-1, frame.from_dip_int(140)))
            .build();
        details.set_accessibility_label("Repository details");
        layout.add(&details_label, 0, SizerFlag::All, 6);
        layout.add(&details, 0, SizerFlag::Expand | SizerFlag::All, 8);
        let actions = BoxSizer::builder(Orientation::Horizontal).build();
        let add = Button::builder(&panel)
            .with_label("&Add Repository...")
            .build();
        let sync_all = Button::builder(&panel)
            .with_label("Sync &All Repositories")
            .build();
        let sync_group = Button::builder(&panel)
            .with_label("Sync &Current Group")
            .build();
        let retry_selected = Button::builder(&panel)
            .with_label("&Retry Needs Attention")
            .build();
        actions.add(&add, 0, SizerFlag::All, 8);
        actions.add_stretch_spacer(1);
        actions.add(&retry_selected, 0, SizerFlag::All, 8);
        actions.add(&sync_group, 0, SizerFlag::All, 8);
        actions.add(&sync_all, 0, SizerFlag::All, 8);
        layout.add_sizer(&actions, 0, SizerFlag::Expand, 0);
        panel.set_sizer(layout, true);
        let outer = BoxSizer::builder(Orientation::Vertical).build();
        outer.add(&panel, 1, SizerFlag::Expand, 0);
        frame.set_sizer(outer, true);
        frame.create_status_bar(1, 0, -1, "GitNest status");
        let menu = menu();
        frame.set_menu_bar(menu);
        let Some(menu) = frame.get_menu_bar() else {
            frame.destroy();
            anyhow::bail!("attaching the native menu bar failed");
        };
        let tray = icon.as_ref().and_then(|icon| {
            frame.set_icon(icon);
            let tray = TaskBarIcon::builder().build();
            if tray.set_icon(icon, "GitNest") {
                Some(tray)
            } else {
                tray.destroy();
                None
            }
        });
        menu.enable_item(HIDE, tray.is_some());
        let mut tray_menu_owner = None;
        if let Some(tray) = tray.as_ref() {
            let mut tray_menu = Menu::builder()
                .append_item(TRAY_SUMMARY, "GitNest is idle", "")
                .append_item(RESTORE, "&Open GitNest", "Open the main window")
                .append_item(
                    SYNC_ALL,
                    "Sync &All Repositories",
                    "Synchronize all repositories",
                )
                .append_item(
                    PAUSE,
                    "&Pause/Resume Automatic Sync",
                    "Toggle global automatic synchronization",
                )
                .append_separator()
                .append_item(EXIT, "E&xit", "Stop GitNest")
                .build();
            tray_menu.enable_item(TRAY_SUMMARY, false);
            tray.set_popup_menu(&mut tray_menu);
            tray_menu_owner = Some(tray_menu);
        }
        let runtime = match Runtime::start(root.clone(), config.clone()) {
            Ok(runtime) => runtime,
            Err(error) => {
                if let Some(tray) = tray.as_ref() {
                    tray.destroy();
                }
                frame.destroy();
                return Err(error);
            }
        };
        let tray_icon = if tray.is_some() { icon } else { None };
        let app = Rc::new(Self {
            frame,
            config: RefCell::new(config),
            root,
            runtime: RefCell::new(Some(runtime)),
            rows: RefCell::new(Vec::new()),
            statuses: RefCell::new(BTreeMap::new()),
            history: RefCell::new(Vec::new()),
            history_view: RefCell::new(None),
            list,
            search,
            filter,
            group_filter,
            details,
            add,
            sync_all,
            sync_group,
            retry_selected,
            menu,
            tray,
            tray_icon,
            tray_menu: RefCell::new(tray_menu_owner),
            hotkey: RefCell::new(None),
            timer: RefCell::new(None),
            dialog_timer: RefCell::new(None),
            modal: Cell::new(None),
            pending_save: RefCell::new(None),
            pending_registration: RefCell::new(None),
            bulk_view: RefCell::new(None),
            pending_branches: RefCell::new(None),
            pending_preview: RefCell::new(None),
            deferred_dialogs: RefCell::new(std::collections::VecDeque::new()),
            dispatching_dialog: Cell::new(false),
            native_modal: Cell::new(false),
            dialog_timer_failed: Cell::new(false),
            exit_after_dialog: Cell::new(false),
            last_focus: Cell::new(None),
            updating: Cell::new(false),
            busy: Cell::new(false),
            closing: Cell::new(false),
            pending_exit: PendingExit::default(),
            startup_registration: Cell::new(true),
            shutdown_complete: Cell::new(false),
            restore_signal,
            exit_signal,
            announcer,
            announcer_failure_reported: Cell::new(false),
            search_due: RefCell::new(PendingSearch::default()),
        });
        app.bind();
        app.refresh();
        Ok(app)
    }

    pub(crate) fn restore(&self) {
        let handle = HWND(self.frame.get_handle());
        let popup = windows::active_popup(handle);
        self.frame.iconize(false);
        self.frame.show(true);
        if let Err(error) = windows::foreground(handle) {
            log::warn!("{error:#}");
        }
        if let Some(popup) = popup {
            if let Err(error) = windows::foreground(popup) {
                log::warn!("{error:#}");
            }
            return;
        }
        self.frame.raise();
        if let Some(modal) = self.modal.get() {
            modal.dialog.raise();
            return;
        }
        if let Some(focus) = self.last_focus.get() {
            match windows::restore_focus(handle, focus) {
                Ok(true) => return,
                Ok(false) => self.last_focus.set(None),
                Err(error) => log::warn!("{error:#}"),
            }
        }
        self.list.set_focus();
    }

    pub(super) fn hide(&self) {
        if self.tray.is_none() {
            self.frame.show(true);
            return;
        }
        self.last_focus
            .set(windows::focused_child(HWND(self.frame.get_handle())));
        self.frame.show(false);
    }

    pub(crate) fn launch(&self, mode: LaunchMode) {
        self.startup_registration
            .set(!matches!(mode, LaunchMode::UiTest));
        let settings = self.config.borrow().settings.clone();
        let mut failed = self.tray.is_none();
        if failed {
            self.frame.show(true);
            self.report_error("Windows could not create the GitNest tray icon. The window will stay visible; closing it exits GitNest. Background operation is unavailable.");
        }
        match Hotkey::register(&settings.hotkey) {
            Ok(hotkey) => *self.hotkey.borrow_mut() = Some(hotkey),
            Err(error) => {
                failed = true;
                self.report_error(&format!("{error:#}"));
            }
        }
        if self.startup_registration.get() {
            let result = std::env::current_exe()
                .context("locating the executable for Windows startup")
                .and_then(|path| {
                    windows::set_startup(
                        &path,
                        startup_mode(if settings.startup {
                            StartupPreference::Enabled
                        } else {
                            StartupPreference::Disabled
                        }),
                    )
                });
            if let Err(error) = result {
                failed = true;
                self.report_error(&format!("{error:#}"));
            }
        }
        self.frame
            .show(failed || !matches!(mode, LaunchMode::Background));
        if failed || !matches!(mode, LaunchMode::Background) {
            self.restore();
        }
        if settings.automatic_updates && !matches!(mode, LaunchMode::UiTest) {
            self.send(Command::CheckUpdates { automatic: true });
        }
    }

    pub(crate) fn shutdown(&self) -> Result<()> {
        if self.shutdown_complete.replace(true) {
            return Ok(());
        }
        self.closing.set(true);
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.stop();
        }
        if let Some(timer) = self.dialog_timer.borrow_mut().take() {
            timer.stop();
        }
        if let Some(announcer) = &self.announcer
            && let Err(error) = announcer.close()
        {
            log::error!("closing UIA announcements: {error:#}");
        }
        if let Some(tray) = self.tray.as_ref() {
            tray.destroy();
        }
        let hotkey = self
            .hotkey
            .borrow_mut()
            .take()
            .map(Hotkey::close)
            .transpose();
        let runtime = self
            .runtime
            .borrow_mut()
            .take()
            .map(Runtime::shutdown)
            .transpose();
        match (hotkey, runtime) {
            (Err(hotkey), Err(runtime)) => anyhow::bail!(
                "hotkey cleanup failed: {hotkey:#}; worker cleanup failed: {runtime:#}"
            ),
            (Err(error), _) | (_, Err(error)) => Err(error),
            _ => Ok(()),
        }
    }

    pub(super) fn exit_application(&self) {
        if self.dispatching_dialog.get() {
            self.exit_after_dialog.set(true);
            if let Some(modal) = self.modal.get() {
                modal.dialog.end_modal(wxdragon::prelude::ID_CANCEL);
            }
            return;
        }
        if !self
            .pending_exit
            .request(self.pending_save.borrow().as_ref())
        {
            return;
        }
        self.closing.set(true);
        if let Err(error) = self.shutdown() {
            log::error!("shutdown before UI exit failed: {error:#}");
        }
        if let Some(app) = wxdragon::app::get_app_instance() {
            app.exit_main_loop();
        }
    }
}
