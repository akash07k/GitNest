use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Fixture {
    directory: tempfile::TempDir,
    repository: PathBuf,
    bin: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("repo");
        let bin = directory.path().join("bin");
        fs::create_dir_all(repository.join(".githooks")).unwrap();
        fs::create_dir_all(repository.join("tools").join("line-limit").join("src")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        fs::write(
            repository.join(".githooks").join("pre-commit"),
            include_bytes!("../../../.githooks/pre-commit"),
        )
        .unwrap();
        fs::write(
            bin.join("cargo"),
            "#!/bin/sh\nexec \"$GITNEST_CHECKER\" --staged\n",
        )
        .unwrap();
        executable(&repository.join(".githooks").join("pre-commit"));
        executable(&bin.join("cargo"));
        let fixture = Self {
            directory,
            repository,
            bin,
        };
        fixture.git(&["init", "-q"]);
        fixture.git(&["config", "user.name", "Test"]);
        fixture.git(&["config", "user.email", "test@example.invalid"]);
        fixture.git(&["config", "core.hooksPath", ".githooks"]);
        fixture.write("Cargo.toml", b"[workspace]\n");
        fixture.write("tools/line-limit/Cargo.lock", b"# test lock\n");
        fixture.write("tools/line-limit/Cargo.toml", b"[package]\n");
        fixture.write("tools/line-limit/exceptions.toml", b"# No exceptions.\n");
        fixture.write("tools/line-limit/src/lib.rs", b"// tool\n");
        fixture.git(&["add", "."]);
        fixture
    }

    fn write(&self, path: &str, content: &[u8]) {
        let path = self.repository.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        let mut paths = vec![self.bin.clone()];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        command
            .current_dir(&self.repository)
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env("GITNEST_CHECKER", env!("CARGO_BIN_EXE_gitnest-line-limit"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                self.directory.path().join("no-global-config"),
            );
        command
    }

    fn git(&self, arguments: &[&str]) {
        let output = self.command("git").args(arguments).output().unwrap();
        assert!(
            output.status.success(),
            "git {arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn hook(&self) -> Output {
        self.command(shell())
            .arg(self.repository.join(".githooks").join("pre-commit"))
            .output()
            .unwrap()
    }
}

#[cfg(windows)]
fn shell() -> PathBuf {
    let output = Command::new("git").arg("--exec-path").output().unwrap();
    assert!(output.status.success());
    let path = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    path.ancestors().nth(3).unwrap().join("bin").join("sh.exe")
}

#[cfg(not(windows))]
fn shell() -> PathBuf {
    PathBuf::from("/bin/sh")
}

#[cfg(windows)]
fn executable(path: &Path) {
    let status = Command::new(shell())
        .args(["-c", "chmod +x \"$1\"", "sh"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

#[cfg(unix)]
fn executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_mode(permissions.mode() | 0o111);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn hook_rejects_an_oversized_staged_file_even_if_working_tree_is_short() {
    let fixture = Fixture::new();
    fixture.write("source.rs", "x\n".repeat(601).as_bytes());
    fixture.git(&["add", "source.rs"]);
    fixture.write("source.rs", b"short\n");
    let output = fixture.hook();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("601"));

    let commit = fixture
        .command("git")
        .args(["commit", "-m", "test"])
        .output()
        .unwrap();
    assert!(!commit.status.success());
    assert!(String::from_utf8_lossy(&commit.stderr).contains("601"));
    let head = fixture
        .command("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .unwrap();
    assert!(!head.status.success());
}

#[test]
fn hook_accepts_staged_content_when_only_working_content_is_oversized() {
    let fixture = Fixture::new();
    fixture.write("source.rs", b"short\n");
    fixture.git(&["add", "source.rs"]);
    fixture.write("source.rs", "x\n".repeat(601).as_bytes());
    let output = fixture.hook();
    assert!(
        output.status.success(),
        "hook failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let commit = fixture
        .command("git")
        .args(["commit", "-m", "test"])
        .output()
        .unwrap();
    assert!(
        commit.status.success(),
        "commit failed: {}",
        String::from_utf8_lossy(&commit.stderr)
    );
    let committed = fixture
        .command("git")
        .args(["show", "HEAD:source.rs"])
        .output()
        .unwrap();
    assert!(committed.status.success());
    assert_eq!(committed.stdout, b"short\n");
}

#[test]
fn hook_rejects_unstaged_checker_source_changes() {
    let fixture = Fixture::new();
    fixture.write("tools/line-limit/src/lib.rs", b"// modified tool\n");
    let output = fixture.hook();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Stage checker source"));
}

#[test]
fn hook_rejects_untracked_checker_source_even_when_ignored() {
    let fixture = Fixture::new();
    fixture.write(".gitignore", b"tools/line-limit/src/ignored.rs\n");
    fixture.git(&["add", ".gitignore"]);
    fixture.write("tools/line-limit/src/ignored.rs", b"// ignored source\n");
    let output = fixture.hook();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Stage checker source"));
}
