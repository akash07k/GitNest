use super::{
    ADD, Application, ButtonEvents, COPY_ROWS, ContextList, EXIT, EventType, ListItemState,
    MenuEvents, PREFERENCES, PROPERTIES, REMOVE, RETRY_SELECTED, Rc, SYNC_ALL, SYNC_GROUP, Timer,
    WXK_DELETE, WXK_NUMPAD_DELETE, WxEvtHandler, WxWidget,
};

impl Application {
    pub(super) fn bind(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.frame.on_menu(move |event| {
            if let Some(app) = weak.upgrade() {
                app.command(event.get_id());
            }
        });
        if let Some(tray) = self.tray.as_ref() {
            let weak = Rc::downgrade(self);
            tray.on_menu(move |event| {
                if let Some(app) = weak.upgrade() {
                    app.command(event.get_id());
                }
            });
            let weak = Rc::downgrade(self);
            tray.on_left_double_click(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.restore();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.add.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.command(ADD);
            }
        });
        let weak = Rc::downgrade(self);
        self.sync_all.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.command(SYNC_ALL);
            }
        });
        let weak = Rc::downgrade(self);
        self.sync_group.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.command(SYNC_GROUP);
            }
        });
        let weak = Rc::downgrade(self);
        self.retry_selected.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.command(RETRY_SELECTED);
            }
        });
        let weak = Rc::downgrade(self);
        self.search.on_text_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh();
                app.schedule_search_announcement();
            }
        });
        let weak = Rc::downgrade(self);
        self.filter.on_selection_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh();
                app.schedule_search_announcement();
            }
        });
        let weak = Rc::downgrade(self);
        self.group_filter.on_selection_changed(move |_| {
            if let Some(app) = weak.upgrade()
                && !app.updating.get()
            {
                app.refresh();
                app.schedule_search_announcement();
            }
        });
        for event in [
            EventType::LIST_ITEM_SELECTED,
            EventType::LIST_ITEM_DESELECTED,
            EventType::LIST_ITEM_FOCUSED,
        ] {
            let weak = Rc::downgrade(self);
            self.list.bind_internal(event, move |_| {
                if let Some(app) = weak.upgrade()
                    && !app.updating.get()
                {
                    app.selection_changed();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.list.on_item_activated(move |_| {
            if let Some(app) = weak.upgrade() {
                app.command(PROPERTIES);
            }
        });
        let weak = Rc::downgrade(self);
        ContextList(self.list).on_context_menu(move |event| {
            if let Some(app) = weak.upgrade() {
                if let Some(screen) = event.get_context_position() {
                    let (index, _, _) = app.list.hit_test(app.list.screen_to_client(screen));
                    if index < 0 {
                        return;
                    }
                    if !app
                        .list
                        .get_item_state(i64::from(index), ListItemState::Selected)
                    {
                        app.list.set_item_state(
                            -1,
                            ListItemState::default(),
                            ListItemState::Selected,
                        );
                        app.select_row(index);
                    }
                }
                app.context_menu(event.get_context_position());
            }
        });
        let weak = Rc::downgrade(self);
        self.list.bind_internal(EventType::KEY_DOWN, move |event| {
            if let Some(app) = weak.upgrade() {
                match event.get_key_code() {
                    Some(WXK_DELETE | WXK_NUMPAD_DELETE) => {
                        app.command(REMOVE);
                        event.skip(false);
                    }
                    Some(code) if code == i32::from(b'A') && event.control_down() => {
                        app.list.set_item_state(
                            -1,
                            ListItemState::Selected,
                            ListItemState::Selected,
                        );
                        app.selection_changed();
                        event.skip(false);
                    }
                    Some(code)
                        if code == i32::from(b'C')
                            && event.control_down()
                            && !event.alt_down()
                            && !event.shift_down()
                            && !event.meta_down() =>
                    {
                        app.command(COPY_ROWS);
                        event.skip(false);
                    }
                    _ => event.skip(true),
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.frame
            .bind_internal(EventType::CHAR_HOOK, move |event| {
                if let Some(app) = weak.upgrade() {
                    let code = event.get_key_code();
                    if event.control_down() && !event.shift_down() && !event.meta_down() {
                        if !event.alt_down() && code == Some(i32::from(b'F')) {
                            app.search.set_focus();
                            event.skip(false);
                            return;
                        }
                        if !event.alt_down() && code == Some(i32::from(b',')) {
                            app.command(PREFERENCES);
                            event.skip(false);
                            return;
                        }
                        if event.alt_down() && code == Some(i32::from(b'X')) {
                            app.command(EXIT);
                            event.skip(false);
                            return;
                        }
                    }
                }
                event.skip(true);
            });
        let weak = Rc::downgrade(self);
        self.frame
            .bind_internal(EventType::CLOSE_WINDOW, move |event| {
                if let Some(app) = weak.upgrade() {
                    if !app.closing.get() && app.tray.is_some() && event.can_veto() {
                        event.veto();
                        app.hide();
                    } else {
                        if event.can_veto() {
                            event.veto();
                        }
                        app.exit_application();
                    }
                }
            });
        let timer = Timer::new(&self.frame);
        let weak = Rc::downgrade(self);
        timer.on_tick(move |_| {
            if let Some(app) = weak.upgrade() {
                app.poll();
            }
        });
        timer.start(250, false);
        *self.timer.borrow_mut() = Some(timer);
        let dialog_timer = Timer::new(&self.frame);
        let weak = Rc::downgrade(self);
        dialog_timer.on_tick(move |_| {
            if let Some(app) = weak.upgrade()
                && !app.closing.get()
                && app.modal.get().is_none()
                && !app.dispatching_dialog.replace(true)
            {
                let event = app.deferred_dialogs.borrow_mut().pop_front();
                if let Some(event) = event {
                    app.handle_event(event);
                }
                app.dispatching_dialog.set(false);
                if app.exit_after_dialog.replace(false) {
                    app.exit_application();
                }
            }
        });
        *self.dialog_timer.borrow_mut() = Some(dialog_timer);
    }
}
