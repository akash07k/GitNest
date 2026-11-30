use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Fixture {
    directory: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("repo");
        let bin = directory.path().join("bin");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let fixture = Self {
            directory,
            root,
            bin,
        };
        fixture.git(&["init", "-q"]);
        fixture.git(&["config", "user.name", "Test"]);
        fixture.git(&["config", "user.email", "test@example.invalid"]);
        fixture.write(
            ".githooks/pre-commit",
            include_bytes!("../../../.githooks/pre-commit"),
        );
        fixture.write("Cargo.toml", b"[workspace]\n");
        fixture.write("tools/line-limit/Cargo.lock", b"# test\n");
        fixture.write("tools/line-limit/Cargo.toml", b"[package]\n");
        fixture.write("tools/line-limit/exceptions.toml", b"# No exceptions.\n");
        fixture.write("tools/line-limit/src/lib.rs", b"// tool\n");
        fixture.write("source.rs", b"small\n");
        fs::write(
            fixture.bin.join("cargo"),
            "#!/bin/sh\nexec \"$GITNEST_CHECKER\" --staged\n",
        )
        .unwrap();
        executable(&fixture.bin.join("cargo"));
        fixture.git(&["add", "."]);
        fixture
    }

    fn write(&self, name: &str, content: &[u8]) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        let mut paths = vec![self.bin.clone()];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        command
            .current_dir(&self.root)
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env("GITNEST_CHECKER", env!("CARGO_BIN_EXE_gitnest-line-limit"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                self.directory.path().join("no-global-config"),
            );
        command
    }

    fn git(&self, args: &[&str]) {
        success(&self.command("git").args(args).output().unwrap());
    }

    fn install(&self, args: &[&OsStr]) -> Output {
        self.command(env!("CARGO_BIN_EXE_install-line-limit-hook"))
            .args(args)
            .output()
            .unwrap()
    }

    fn commit(&self) -> Output {
        self.command("git")
            .args(["commit", "-m", "test"])
            .output()
            .unwrap()
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(windows)]
fn executable(path: &Path) {
    let output = Command::new("git").arg("--exec-path").output().unwrap();
    success_status(&output);
    let exec_path = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    let shell = exec_path
        .ancestors()
        .nth(3)
        .unwrap()
        .join("bin")
        .join("sh.exe");
    let output = Command::new(shell)
        .args(["-c", "chmod +x \"$1\"", "sh"])
        .arg(path)
        .output()
        .unwrap();
    success(&output);
}

#[cfg(windows)]
fn success_status(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
fn executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_mode(permissions.mode() | 0o111);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn direct_install_is_repeatable_and_checks_the_staged_commit() {
    let fixture = Fixture::new();
    success(&fixture.install(&[]));
    success(&fixture.install(&[]));
    fixture.write("source.rs", "x\n".repeat(601).as_bytes());
    fixture.git(&["add", "source.rs"]);
    let rejected = fixture.commit();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("601"));
    fixture.write("source.rs", b"small\n");
    fixture.git(&["add", "source.rs"]);
    success(&fixture.commit());
}

#[test]
fn existing_default_hooks_are_not_bypassed() {
    let fixture = Fixture::new();
    let existing = fixture.root.join(".git").join("hooks").join("post-commit");
    fs::write(&existing, b"existing hook").unwrap();
    let output = fixture.install(&[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Existing Git hooks"));
    assert_eq!(fs::read(existing).unwrap(), b"existing hook");
    let config = fixture
        .command("git")
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .unwrap();
    assert!(!config.status.success());
}

#[test]
fn explicit_directory_preserves_conflicting_hooks_and_does_not_change_config() {
    let fixture = Fixture::new();
    fixture.git(&["config", "core.hooksPath", "opaque"]);
    let dir = fixture.root.join("chosen");
    fs::create_dir_all(&dir).unwrap();
    let hook = dir.join("pre-commit");
    fs::write(&hook, b"different hook").unwrap();
    let args = [OsStr::new("--hook-dir"), dir.as_os_str()];
    assert!(!fixture.install(&args).status.success());
    assert_eq!(fs::read(&hook).unwrap(), b"different hook");
    fs::remove_file(&hook).unwrap();
    success(&fixture.install(&args));
    success(&fixture.install(&args));
    assert_eq!(
        fs::read(&hook).unwrap(),
        fs::read(fixture.root.join(".githooks").join("pre-commit")).unwrap()
    );
    let config = fixture
        .command("git")
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(config.stdout).unwrap().trim(), "opaque");
}

#[test]
fn dispatcher_invokes_both_the_installed_hook_and_its_own_behavior() {
    let fixture = Fixture::new();
    let original = fixture.root.join("original").join("pre-commit");
    let path = original.to_string_lossy().replace('\\', "/");
    fixture.write(
        "manager/pre-commit",
        format!("#!/bin/sh\noriginal='{path}'\nif [ -x \"$original\" ]; then\n\"$original\" \"$@\" || exit $?\nfi\necho manager > manager-ran\n").as_bytes(),
    );
    executable(&fixture.root.join("manager").join("pre-commit"));
    fixture.git(&["config", "core.hooksPath", "manager"]);
    success(&fixture.install(&[]));
    success(&fixture.install(&[]));
    fixture.write("source.rs", "x\n".repeat(601).as_bytes());
    fixture.git(&["add", "source.rs"]);
    let rejected = fixture.commit();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("601"));
    fixture.write("source.rs", b"small\n");
    fixture.git(&["add", "source.rs"]);
    success(&fixture.commit());
    assert_eq!(
        fs::read(fixture.root.join("manager-ran")).unwrap(),
        b"manager\n"
    );
}

#[test]
fn opaque_dispatcher_is_not_modified_automatically() {
    let fixture = Fixture::new();
    let content = b"#!/bin/sh\nexit 0\n";
    fixture.write("manager/pre-commit", content);
    fixture.git(&["config", "core.hooksPath", "manager"]);
    let output = fixture.install(&[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--hook-dir"));
    assert_eq!(
        fs::read(fixture.root.join("manager").join("pre-commit")).unwrap(),
        content
    );
}

#[test]
fn dynamic_dispatcher_assignments_are_not_executed() {
    let fixture = Fixture::new();
    fixture.write(
        "manager/pre-commit",
        b"#!/bin/sh\noriginal=$(touch unexpected)\n",
    );
    fixture.git(&["config", "core.hooksPath", "manager"]);
    assert!(!fixture.install(&[]).status.success());
    assert!(!fixture.root.join("unexpected").exists());
}

#[test]
fn conflicting_original_hook_is_preserved() {
    let fixture = Fixture::new();
    let original = fixture.root.join("original").join("pre-commit");
    fixture.write("original/pre-commit", b"existing");
    let path = original.to_string_lossy().replace('\\', "/");
    fixture.write(
        "manager/pre-commit",
        format!("original='{path}'\nif [ -x \"$original\" ]; then\n\"$original\" \"$@\" || exit $?\nfi\n").as_bytes(),
    );
    fixture.git(&["config", "core.hooksPath", "manager"]);
    assert!(!fixture.install(&[]).status.success());
    assert_eq!(fs::read(original).unwrap(), b"existing");
}

#[test]
fn installer_rejects_an_unstaged_replacement_of_the_tracked_hook() {
    let fixture = Fixture::new();
    fixture.write(".githooks/pre-commit", b"#!/bin/sh\nexit 0\n");
    let output = fixture.install(&[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("staged hook"));
    let config = fixture
        .command("git")
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .unwrap();
    assert!(!config.status.success());
}

#[test]
fn default_install_does_not_change_shared_worktree_configuration() {
    let fixture = Fixture::new();
    success(&fixture.commit());
    let worktree = fixture.directory.path().join("another-worktree");
    success(
        &fixture
            .command("git")
            .args(["worktree", "add", "--detach"])
            .arg(worktree)
            .output()
            .unwrap(),
    );
    let output = fixture.install(&[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Multiple worktrees"));
    let config = fixture
        .command("git")
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .unwrap();
    assert!(!config.status.success());
}

#[cfg(windows)]
#[test]
fn git_bash_dispatcher_path_installs_at_the_native_location() {
    let fixture = Fixture::new();
    let original = fixture.root.join("original").join("pre-commit");
    let native = original.to_string_lossy().replace('\\', "/");
    let path = format!("/{}/{}", native[..1].to_lowercase(), &native[3..]);
    fixture.write(
        "manager/pre-commit",
        format!("#!/bin/sh\noriginal='{path}'\nif [ -x \"$original\" ]; then\n\"$original\" \"$@\" || exit $?\nfi\n").as_bytes(),
    );
    executable(&fixture.root.join("manager").join("pre-commit"));
    fixture.git(&["config", "core.hooksPath", "manager"]);
    success(&fixture.install(&[]));
    assert!(original.is_file());
    fixture.write("source.rs", "x\n".repeat(601).as_bytes());
    fixture.git(&["add", "source.rs"]);
    let rejected = fixture.commit();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("601"));
}

#[test]
fn shared_global_hook_paths_are_not_modified() {
    let fixture = Fixture::new();
    let shared = fixture.directory.path().join("shared-hooks");
    fs::create_dir_all(&shared).unwrap();
    let hook = shared.join("pre-commit");
    let contents = include_bytes!("../../../.githooks/pre-commit");
    fs::write(&hook, contents).unwrap();
    let global = fixture.directory.path().join("no-global-config");
    fs::write(
        &global,
        format!(
            "[core]\n\thooksPath = {}\n",
            shared.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    let output = fixture.install(&[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--hook-dir"));
    assert_eq!(fs::read(hook).unwrap(), contents);
}

#[cfg(unix)]
#[test]
fn explicit_linked_directory_is_rejected() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let actual = fixture.directory.path().join("actual");
    fs::create_dir_all(&actual).unwrap();
    let link = fixture.root.join("linked");
    symlink(&actual, &link).unwrap();
    let output = fixture.install(&[OsStr::new("--hook-dir"), link.as_os_str()]);
    assert!(!output.status.success());
    assert!(!actual.join("pre-commit").exists());
}

#[cfg(windows)]
#[test]
fn explicit_linked_directory_is_rejected() {
    let fixture = Fixture::new();
    let actual = fixture.directory.path().join("actual");
    fs::create_dir_all(&actual).unwrap();
    let link = fixture.root.join("linked");
    success(
        &Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&actual)
            .output()
            .unwrap(),
    );
    let output = fixture.install(&[OsStr::new("--hook-dir"), link.as_os_str()]);
    assert!(!output.status.success());
    assert!(!actual.join("pre-commit").exists());
}

#[test]
fn underlay_and_the_hook_work_in_both_installation_orders() {
    let available = Command::new("un").arg("version").output();
    if matches!(&available, Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
        eprintln!("Underlay is not installed; compatibility test skipped");
        return;
    }
    success(&available.unwrap());
    for manager_first in [true, false] {
        let fixture = Fixture::new();
        if manager_first {
            success(
                &fixture
                    .command("un")
                    .args(["init", "--yes"])
                    .output()
                    .unwrap(),
            );
            success(&fixture.install(&[]));
        } else {
            success(&fixture.install(&[]));
            success(
                &fixture
                    .command("un")
                    .args(["init", "--yes"])
                    .output()
                    .unwrap(),
            );
        }
        success(&fixture.install(&[]));
        fixture.write("source.rs", "x\n".repeat(601).as_bytes());
        fixture.git(&["add", "source.rs"]);
        let rejected = fixture.commit();
        assert!(
            !rejected.status.success() && String::from_utf8_lossy(&rejected.stderr).contains("601"),
            "manager_first={manager_first}: {}",
            String::from_utf8_lossy(&rejected.stderr)
        );
        fixture.write("source.rs", b"small\n");
        fixture.git(&["add", "source.rs"]);
        success(&fixture.commit());
    }
}
