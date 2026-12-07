#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(
    test,
    expect(
        clippy::panic_in_result_fn,
        reason = "UI and Windows tests use assertions inside Result to combine assertions and native I/O"
    )
)]

use std::{cell::RefCell, rc::Rc};
use wxdragon::prelude::*;

use gitnest::{config, logging, runtime, updates};
use velopack::VelopackApp;
mod ui;
mod windows;

fn main() {
    VelopackApp::build().set_app_user_model_id("GitNest").run();
    let application = Rc::new(RefCell::new(None));
    let holder = Rc::clone(&application);
    let instance = Rc::new(RefCell::new(None));
    let instance_holder = Rc::clone(&instance);
    let logger = Rc::new(RefCell::new(None));
    let logger_holder = Rc::clone(&logger);
    let result = wxdragon::main(move |_| {
        let result = (|| -> anyhow::Result<()> {
            let executable = std::fs::canonicalize(std::env::current_exe()?)?;
            let scope = windows::InstanceScope::detect();
            let interactive = std::env::args().skip(1).all(|argument| {
                argument != "--background"
                    && argument != "--ui-test"
                    && !argument.starts_with("--veloapp-")
            });
            let guard = match windows::InstanceSlot::claim(scope.clone(), &executable)? {
                windows::InstanceSlot::Owned(guard) => guard,
                windows::InstanceSlot::Occupied(occupied) => {
                    if occupied.running().executable == executable {
                        if interactive {
                            windows::request_restore(occupied.scope())?;
                        }
                        std::process::exit(0);
                    }
                    if !interactive {
                        std::process::exit(0);
                    }
                    let frame = Frame::builder().with_title("GitNest").build();
                    let prompt = MessageDialog::builder(
                        &frame,
                        &format!(
                            "Another GitNest instance is running from:\n{}\n\n\
                             Exit it and start this copy from:\n{}?\n\n\
                             Repository files and configuration will not be deleted.",
                            config::display_path(&occupied.running().executable),
                            config::display_path(&executable),
                        ),
                        "GitNest is already running",
                    )
                    .with_style(
                        MessageDialogStyle::YesNo
                            | MessageDialogStyle::NoDefault
                            | MessageDialogStyle::IconWarning,
                    )
                    .build();
                    prompt.set_yes_no_labels("Exit && start this copy", "Keep existing");
                    if prompt.show_modal() != ID_YES {
                        frame.destroy();
                        std::process::exit(0);
                    }
                    windows::request_exit(occupied.scope(), occupied.running().pid)?;
                    frame.destroy();
                    occupied.take_over(&executable, std::time::Duration::from_secs(15))?
                }
            };
            let restore_signal = windows::RestoreSignal::create(&scope)?;
            let exit_signal = windows::ExitSignal::create(&scope)?;
            *instance_holder.borrow_mut() = Some(guard);
            let root = updates::storage_root(&executable)?;
            *logger_holder.borrow_mut() = Some(logging::start(&root)?);
            let config = config::Config::load(&root)?;
            let app = ui::Application::create(root, config, restore_signal, exit_signal)?;
            let mode = if std::env::args().any(|argument| argument == "--ui-test") {
                ui::LaunchMode::UiTest
            } else if std::env::args().any(|argument| argument == "--background") {
                ui::LaunchMode::Background
            } else {
                ui::LaunchMode::Window
            };
            app.launch(mode);
            *holder.borrow_mut() = Some(app);
            Ok(())
        })();
        if let Err(error) = result {
            log::error!("startup failed: {error:#}");
            let frame = Frame::builder().with_title("GitNest").build();
            MessageDialog::builder(&frame, &format!("{error:#}"), "GitNest could not start")
                .with_style(MessageDialogStyle::OK | MessageDialogStyle::IconError)
                .build()
                .show_modal();
            frame.destroy();
        }
    });
    if let Some(app) = application.borrow_mut().take()
        && let Err(error) = app.shutdown()
    {
        log::error!("shutdown failed: {error:#}");
    }
    if let Err(error) = result {
        log::error!("GitNest GUI failed: {error}");
        if let Err(display_error) = windows::show_error(&format!("GitNest GUI failed: {error}")) {
            eprintln!(
                "GitNest GUI failed: {error}; displaying the error failed: {display_error:#}"
            );
        }
    }
    if let Some(logger) = logger.borrow_mut().take() {
        logger.shutdown();
    }
}
