use super::*;

#[test]
fn display_paths_preserves_nonstandard_windows_paths() {
    for (path, expected) in [
        (r"\\?\D:\tmp\hello", r"D:\tmp\hello"),
        (r"\\?\UNC\server\share\repo", r"\\server\share\repo"),
        (r"\\?\D:\資料\hello", r"D:\資料\hello"),
        (r"D:\tmp\hello", r"D:\tmp\hello"),
        (r"\\?\D:\tmp\name. ", r"\\?\D:\tmp\name. "),
        (r"\\?\D:\tmp\NUL.txt", r"\\?\D:\tmp\NUL.txt"),
        (r"\\?\Volume{abc}\repo", r"\\?\Volume{abc}\repo"),
    ] {
        assert_eq!(display_path(Path::new(path)), expected, "{path}");
    }
    let long = format!(r"\\?\D:\{}", "a".repeat(260));
    assert_eq!(display_path(Path::new(&long)), long);
}

#[test]
fn portable_roundtrip_and_failed_save_preserve_file() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let inside = root.path().join("repo");
    fs::create_dir(&inside)?;
    let mut config = Config::load(root.path())?;
    config.repositories.push(Repository {
        id: 1,
        name: "Repo".into(),
        path: fs::canonicalize(inside)?,
        automatic: false,
        interval_minutes: Some(12),
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    config.last_repository_id = 1;
    config.save(root.path())?;
    let before = fs::read(root.path().join("config.toml"))?;
    assert!(String::from_utf8_lossy(&before).contains("path = \"repo\""));
    assert_eq!(Config::load(root.path())?, config);
    config.settings.interval_minutes = 0;
    assert!(config.save(root.path()).is_err());
    assert_eq!(fs::read(root.path().join("config.toml"))?, before);
    Ok(())
}

#[test]
fn announcement_preference_defaults_off_and_roundtrips() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::load(root.path())?;
    let path = root.path().join("config.toml");
    assert!(!config.settings.announce_automatic_success);
    assert!(!fs::read_to_string(&path)?.contains("announce_automatic_success"));
    config.settings.announce_automatic_success = true;
    config.save(root.path())?;
    assert!(fs::read_to_string(&path)?.contains("announce_automatic_success = true"));
    assert!(
        Config::load(root.path())?
            .settings
            .announce_automatic_success
    );
    config.settings.announce_automatic_success = false;
    config.save(root.path())?;
    assert!(!fs::read_to_string(path)?.contains("announce_automatic_success"));
    Ok(())
}

#[test]
fn two_way_and_parallel_defaults_are_configurable_and_bounded() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::load(root.path())?;
    assert!(!config.settings.startup);
    assert!(config.settings.push);
    assert!(config.settings.automatic_updates);
    assert_eq!(config.settings.max_parallel, 16);
    config.repositories.push(Repository {
        id: 1,
        name: "Fixture".into(),
        path: root.path().join("missing"),
        automatic: false,
        interval_minutes: None,
        push: false,
        sync_mode: None,
        branch: Some("feature/例".into()),
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    config.last_repository_id = 1;
    config.settings.push = false;
    config.settings.automatic_updates = false;
    config.settings.max_parallel = 64;
    config.save(root.path())?;
    let saved = Config::load(root.path())?;
    assert!(!saved.settings.push);
    assert!(!saved.settings.automatic_updates);
    assert_eq!(saved.settings.max_parallel, 64);
    assert!(!saved.repositories[0].push);
    assert_eq!(saved.repositories[0].branch.as_deref(), Some("feature/例"));
    for invalid in [0, 65] {
        config.settings.max_parallel = invalid;
        assert!(config.validate(root.path()).is_err());
    }
    Ok(())
}

#[test]
fn persisted_hotkey_matches_runtime_validation() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    for hotkey in ["Ctrl+Alt+F12", "Ctrl+Ctrl+G", "Ctrl+Control+G", "Ctrl+F25"] {
        config.settings.hotkey = hotkey.into();
        assert!(config.validate(root.path()).is_err(), "{hotkey}");
    }
    for hotkey in ["Ctrl+Alt+G", "Control+Shift+F24"] {
        config.settings.hotkey = hotkey.into();
        assert!(config.validate(root.path()).is_ok(), "{hotkey}");
    }
    Ok(())
}

#[test]
fn legacy_config_defaults_new_policy_and_preserves_id_high_water() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    fs::create_dir(root.path().join("repo"))?;
    fs::write(
        root.path().join("config.toml"),
        r#"
[settings]
automatic = true
interval_minutes = 30
hotkey = "Ctrl+Alt+G"
startup = false
push = true
automatic_updates = true
max_parallel = 16
announce_automatic_success = true

[[repositories]]
id = 7
name = "Repo"
path = "repo"
automatic = true
push = true
"#,
    )?;
    let config = Config::load(root.path())?;
    let repository = &config.repositories[0];
    assert_eq!(config.last_repository_id, 7);
    assert_eq!(config.next_repository_id(), Some(8));
    assert_eq!(
        config.effective_notification_policy(repository),
        NotificationPolicy::All
    );
    assert_eq!(config.effective_sync_window(repository), None);
    assert!(repository.inherit_sync_window);
    Ok(())
}

#[test]
fn notification_policy_and_sync_window_overrides_are_explicit() {
    let mut config = Config::default();
    let window = SyncWindow {
        days: vec![SyncWeekday::Monday, SyncWeekday::Friday],
        start_minute: 9 * 60,
        end_minute: 17 * 60,
    };
    config.settings.sync_window = Some(window.clone());
    config.settings.notification_policy = Some(NotificationPolicy::Attention);
    let repository = Repository {
        id: 1,
        name: "Repo".into(),
        path: PathBuf::from("."),
        automatic: true,
        interval_minutes: None,
        push: true,
        sync_mode: None,
        branch: None,
        group: Some("Work".into()),
        notification_policy: Some(NotificationPolicy::Off),
        inherit_sync_window: false,
        sync_window: Some(window.clone()),
    };
    assert_eq!(
        config.effective_notification_policy(&repository),
        NotificationPolicy::Off
    );
    assert_eq!(config.effective_sync_window(&repository), Some(&window));
}

#[test]
fn selective_sync_modes_migrate_and_override_legacy_push() {
    let mut config = Config::default();
    let mut repository = Repository {
        id: 1,
        name: "Repo".into(),
        path: PathBuf::from("."),
        automatic: true,
        interval_minutes: None,
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    };
    assert_eq!(
        config.effective_sync_mode(&repository),
        SyncMode::TwoWay,
        "default 0.1/0.2 behavior is two-way"
    );
    repository.push = false;
    config.settings.push = false;
    assert_eq!(config.effective_sync_mode(&repository), SyncMode::PullOnly);

    config.settings.sync_mode = Some(SyncMode::PushOnly);
    assert_eq!(config.effective_sync_mode(&repository), SyncMode::PushOnly);
    repository.sync_mode = Some(SyncMode::TwoWay);
    assert_eq!(config.effective_sync_mode(&repository), SyncMode::TwoWay);
}

#[test]
fn clock_and_window_validation_cover_boundaries() -> Result<()> {
    assert_eq!(parse_clock_time("09:05")?, 9 * 60 + 5);
    assert_eq!(parse_clock_time("23:59")?, 1439);
    assert!(parse_clock_time("24:00").is_err());
    assert!(parse_clock_time("9:00").is_err());
    assert_eq!(format_clock_time(8 * 60 + 4), "08:04");
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.settings.sync_window = Some(SyncWindow {
        days: vec![SyncWeekday::Monday],
        start_minute: 22 * 60,
        end_minute: 6 * 60,
    });
    assert!(config.validate(root.path()).is_ok());
    config.settings.sync_window.as_mut().unwrap().days.clear();
    assert!(config.validate(root.path()).is_err());
    Ok(())
}

#[test]
fn malformed_config_is_not_replaced_and_paths_cannot_duplicate() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let path = root.path().join("config.toml");
    fs::write(&path, "not valid = [")?;
    assert!(Config::load(root.path()).is_err());
    assert_eq!(fs::read_to_string(&path)?, "not valid = [");
    let mut config = Config::default();
    for (id, path) in [(1, "."), (2, "x\\..")] {
        config.repositories.push(Repository {
            id,
            name: "Repo".into(),
            path: PathBuf::from(path),
            automatic: true,
            interval_minutes: None,
            push: true,
            sync_mode: None,
            branch: None,
            group: None,
            notification_policy: None,
            inherit_sync_window: true,
            sync_window: None,
        });
    }
    assert!(config.validate(root.path()).is_err());
    assert!(interval(u64::MAX).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn readonly_destination_preserves_the_previous_configuration() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let config = Config::load(root.path())?;
    let path = root.path().join("config.toml");
    let before = fs::read(&path)?;
    let original_permissions = fs::metadata(&path)?.permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly)?;
    let mut edited = config;
    edited.settings.automatic = false;
    let result = edited.save(root.path());
    fs::set_permissions(&path, original_permissions)?;
    assert!(
        result.is_err(),
        "atomic replacement must not bypass read-only storage"
    );
    assert_eq!(fs::read(&path)?, before);
    Ok(())
}
