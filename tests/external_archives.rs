//! Real CLI tests with isolated HOME/config/storage; never touch user projects/clouds.
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::{tempdir, TempDir};

struct Fixture {
    root: TempDir,
    project: PathBuf,
    library: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let project = root.path().join("project");
        let library = root.path().join("library");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("hello.txt"), "hello world\n").unwrap();
        fs::create_dir(project.join("src")).unwrap();
        fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
        Self {
            root,
            project,
            library,
        }
    }
    fn command(&self, cwd: &Path) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_vv"));
        c.current_dir(cwd)
            .env("HOME", self.root.path())
            .env("XDG_CONFIG_HOME", self.root.path().join("config"))
            .env("VV_ARCHIVE_ROOT", &self.library)
            .env("VIBE_HOME", self.root.path().join("vibe"))
            .env("NO_COLOR", "1")
            .env("VV_UI_EMOJI", "0")
            .stdin(std::process::Stdio::null());
        c
    }
    fn run_at(&self, cwd: &Path, args: &[&str]) -> Output {
        self.command(cwd).args(args).output().unwrap()
    }
    fn run(&self, args: &[&str]) -> Output {
        self.run_at(&self.project, args)
    }
    fn ok(&self, args: &[&str]) -> String {
        success(self.run(args))
    }
    fn init(&self) {
        self.ok(&["init"]);
    }
    fn save(&self, tag: &str) {
        self.ok(&[
            "save",
            "--tag",
            tag,
            "--message",
            "fixture",
            "--yes",
            "--no-hooks",
        ]);
    }
    fn store(&self) -> PathBuf {
        let identity: Value =
            serde_json::from_slice(&fs::read(self.project.join(".v-cli/vv/project.json")).unwrap())
                .unwrap();
        self.library
            .join(identity["store_folder"].as_str().unwrap())
    }
    fn index(&self) -> Value {
        serde_json::from_slice(&fs::read(self.store().join("index.json")).unwrap()).unwrap()
    }
    fn archive(&self, n: usize) -> PathBuf {
        self.store().join(
            self.index()["snapshots"][n]["archive_name"]
                .as_str()
                .unwrap(),
        )
    }
}
fn success(o: Output) -> String {
    assert!(
        o.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).to_string()
}
fn failed(o: Output) -> String {
    assert!(
        !o.status.success(),
        "unexpected success: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn save_is_external_zip_only() {
    let f = Fixture::new();
    // Linux honors isolated XDG user dirs. Windows/macOS query the platform's
    // actual Documents folder, so use the isolated library override there.
    #[cfg(target_os = "linux")]
    let library = {
        let config = f.root.path().join("config");
        fs::create_dir(&config).unwrap();
        fs::write(
            config.join("user-dirs.dirs"),
            "XDG_DOCUMENTS_DIR=\"$HOME/Documents\"\n",
        )
        .unwrap();
        f.root.path().join("Documents/VibeVersions")
    };
    #[cfg(not(target_os = "linux"))]
    let library = f.library.clone();
    for args in [
        &["init"][..],
        &["save", "-t", "one", "-m", "test", "-y", "--no-hooks"][..],
    ] {
        let mut cmd = f.command(&f.project);
        #[cfg(target_os = "linux")]
        cmd.env_remove("VV_ARCHIVE_ROOT");
        success(cmd.args(args).output().unwrap());
    }
    assert!(!f.project.join(".v-cli/vv/versions.json").exists());
    assert!(!f.project.join(".v-cli/vv/snapshots").exists());
    assert!(library.is_dir());
    let store = fs::read_dir(library)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let index: Value =
        serde_json::from_slice(&fs::read(store.join("index.json")).unwrap()).unwrap();
    let zip = store.join(index["snapshots"][0]["archive_name"].as_str().unwrap());
    let mut archive = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
    assert!(archive.by_name("manifest.json").is_ok());
    assert!(archive.by_name("files/hello.txt").is_ok());
    assert!(archive.file_names().all(|p| !p.contains(".v-cli/")));
}

#[test]
fn list_rescan_and_diff_read_manifests_and_missing_is_visible() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    fs::write(f.project.join("hello.txt"), "changed\n").unwrap();
    f.save("two");
    assert!(f.ok(&["diff", "one", "two"]).contains("hello.txt"));
    let original = f.archive(0);
    fs::remove_file(f.store().join("index.json")).unwrap();
    assert!(f.ok(&["list"]).contains("one"));
    f.ok(&["list", "--rescan"]);
    assert_eq!(f.index()["snapshots"].as_array().unwrap().len(), 2);
    fs::remove_file(original).unwrap();
    assert!(f.ok(&["list"]).contains("MISSING"));
    fs::write(f.store().join("broken.zip"), b"incomplete").unwrap();
    let output = f.ok(&["list", "--rescan"]);
    assert!(output.contains("broken.zip"));
    assert_eq!(f.index()["snapshots"].as_array().unwrap().len(), 1);
}

#[test]
fn restore_standalone_zip_after_original_project_and_index_are_deleted() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let downloaded = f.root.path().join("downloaded.zip");
    fs::copy(f.archive(0), &downloaded).unwrap();
    fs::remove_dir_all(&f.project).unwrap();
    fs::remove_dir_all(&f.library).unwrap();
    let target = f.root.path().join("recovered");
    success(f.run_at(
        f.root.path(),
        &[
            "restore",
            "--archive",
            downloaded.to_str().unwrap(),
            "--dir",
            target.to_str().unwrap(),
        ],
    ));
    assert_eq!(
        fs::read(target.join("hello.txt")).unwrap(),
        b"hello world\n"
    );
    assert!(!target.join("manifest.json").exists());
    assert!(!target.join(".v-cli").exists());
}

#[test]
fn write_lock_prevents_partial_or_competing_history_updates() {
    use fs2::FileExt;
    let f = Fixture::new();
    f.init();
    let lock = fs::File::create(f.store().join(".lock")).unwrap();
    lock.lock_exclusive().unwrap();
    assert!(
        failed(f.run(&["save", "-t", "one", "-m", "test", "-y", "--no-hooks"]))
            .contains("Archive store is busy")
    );
    assert!(!f.store().join("index.json").exists());
    fs2::FileExt::unlock(&lock).unwrap();
    f.save("one");
    assert!(f.archive(0).is_file());
    assert!(f.index()["snapshots"][0].get("file_hashes").is_none());
}

#[test]
fn global_root_inheritance_is_not_pinned_by_init_or_cloud_configuration() {
    let f = Fixture::new();
    let config = f.root.path().join("config/v-cli");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("vv_backup.json"),
        serde_json::to_vec(&json!({"local_backup_path":f.library})).unwrap(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        success(
            f.command(&f.project)
                .env_remove("VV_ARCHIVE_ROOT")
                .args(args)
                .output()
                .unwrap(),
        )
    };
    run(&["init"]);
    let cloud = f.root.path().join("cloud");
    fs::create_dir(&cloud).unwrap();
    run(&["backup", "set-cloud", cloud.to_str().unwrap()]);
    let project_config: Value =
        serde_json::from_slice(&fs::read(f.project.join(".v-cli/vv/backup.json")).unwrap())
            .unwrap();
    assert!(project_config.get("local_backup_path").is_none());
    let new_root = f.root.path().join("new-library");
    run(&["backup", "set-local", new_root.to_str().unwrap()]);
    run(&["save", "-t", "one", "-m", "test", "--yes", "--no-hooks"]);
    assert!(!f.store().join("index.json").exists());
    let identity: Value =
        serde_json::from_slice(&fs::read(f.project.join(".v-cli/vv/project.json")).unwrap())
            .unwrap();
    assert!(new_root
        .join(identity["store_folder"].as_str().unwrap())
        .join("index.json")
        .is_file());
}

#[test]
fn malformed_config_does_not_silently_redirect_archives() {
    let f = Fixture::new();
    f.init();
    fs::write(f.project.join(".v-cli/vv/backup.json"), "broken json").unwrap();
    failed(f.run(&["save", "-t", "one", "-m", "test", "-y", "--no-hooks"]));
    assert!(!f.store().join("index.json").exists());
}

#[test]
fn standalone_restore_never_runs_configured_restore_hooks() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let vibe = f.root.path().join("vibe");
    fs::create_dir_all(&vibe).unwrap();
    fs::write(
        vibe.join("config.toml"),
        "[hooks]\nafter-restore = [\"echo executed > hook-marker\"]\nhooks-strict = true\n",
    )
    .unwrap();
    let target = f.root.path().join("restored");
    f.ok(&[
        "restore",
        "--archive",
        f.archive(0).to_str().unwrap(),
        "--dir",
        target.to_str().unwrap(),
    ]);
    assert!(!target.join("hook-marker").exists());
    assert!(!f.project.join("hook-marker").exists());
}

#[test]
fn rejects_unknown_schema_resource_limits_and_reserved_metadata_paths() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let bad = f.root.path().join("bad.zip");
    let target = f.root.path().join("restored");
    for case in [
        "schema",
        "size",
        "count",
        "metadata",
        "case-collision",
        "file-dir-conflict",
    ] {
        rewrite_zip(&f.archive(0), &bad, |name, bytes| {
            if name != "manifest.json" {
                return (name.into(), bytes);
            }
            let mut m: Value = serde_json::from_slice(&bytes).unwrap();
            match case {
                "schema" => m["schema_version"] = json!(999),
                "size" => m["total_size_bytes"] = json!(100u64 * 1024 * 1024 * 1024 + 1),
                "count" => m["file_count"] = json!(100_001),
                path_case => {
                    let replacement = match path_case {
                        "metadata" => ".git/config",
                        "case-collision" => "HELLO.txt",
                        _ => "src",
                    };
                    for field in ["file_hashes", "file_sizes"] {
                        let value = m[field]
                            .as_object_mut()
                            .unwrap()
                            .remove("hello.txt")
                            .unwrap();
                        m[field][replacement] = value;
                    }
                    if path_case == "case-collision" {
                        // Rename main.rs to the same portable filename as HELLO.txt.
                        for field in ["file_hashes", "file_sizes"] {
                            let value = m[field]
                                .as_object_mut()
                                .unwrap()
                                .remove("src/main.rs")
                                .unwrap();
                            m[field]["hello.txt"] = value;
                        }
                    }
                }
            }
            (name.into(), serde_json::to_vec(&m).unwrap())
        });
        failed(f.run(&[
            "restore",
            "--archive",
            bad.to_str().unwrap(),
            "--dir",
            target.to_str().unwrap(),
        ]));
        assert!(!target.exists(), "case {case}");
    }
}

#[test]
fn rejects_link_entries_inside_zip() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let bad = f.root.path().join("link.zip");
    let mut reader = zip::ZipArchive::new(fs::File::open(f.archive(0)).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(fs::File::create(&bad).unwrap());
    for i in 0..reader.len() {
        let mut entry = reader.by_index(i).unwrap();
        if entry.name() == "files/hello.txt" {
            writer
                .add_symlink(
                    entry.name(),
                    "/etc/passwd",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
        } else {
            writer
                .start_file(entry.name(), zip::write::SimpleFileOptions::default())
                .unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            writer.write_all(&bytes).unwrap();
        }
    }
    writer.finish().unwrap();
    let target = f.root.path().join("restored");
    assert!(failed(f.run(&[
        "restore",
        "--archive",
        bad.to_str().unwrap(),
        "--dir",
        target.to_str().unwrap()
    ]))
    .contains("links and special"));
    assert!(!target.exists());
}

#[test]
fn projects_and_explicit_store_work_without_original_project() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let store = f.store();
    fs::remove_dir_all(&f.project).unwrap();
    assert!(success(f.run_at(f.root.path(), &["projects"])).contains("project"));
    assert!(success(f.run_at(
        f.root.path(),
        &["list", "--store", store.to_str().unwrap(), "--rescan"]
    ))
    .contains("one"));
}

#[test]
fn moved_project_retains_identity_and_same_named_projects_do_not_collide() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let old_store = f.store();
    let moved = f.root.path().join("renamed");
    fs::rename(&f.project, &moved).unwrap();
    assert!(success(f.run_at(&moved, &["list"])).contains("one"));
    fs::create_dir(&f.project).unwrap();
    f.init();
    assert_ne!(old_store, f.store());
}

#[test]
fn snap_and_save_share_the_same_storage_and_deletion_preserves_cloud_copies() {
    let f = Fixture::new();
    let cloud = f.root.path().join("cloud");
    fs::create_dir(&cloud).unwrap();
    f.ok(&["init", "--cloud", cloud.to_str().unwrap()]);
    f.save("one");
    f.ok(&["snap", "-t", "two", "-m", "test", "--yes", "--no-hooks"]);
    let identity: Value =
        serde_json::from_slice(&fs::read(f.project.join(".v-cli/vv/project.json")).unwrap())
            .unwrap();
    let cloud_store = cloud
        .join("Documents/VibeVersions")
        .join(identity["store_folder"].as_str().unwrap());
    let local = f.archive(0);
    let cloud_zip = cloud_store.join(local.file_name().unwrap());
    assert_eq!(fs::read(&local).unwrap(), fs::read(&cloud_zip).unwrap());
    f.ok(&["delete", "one", "--yes"]);
    assert!(!local.exists());
    assert!(cloud_zip.exists());
    f.ok(&["clean", "--keep", "0", "--yes"]);
    assert!(f.index()["snapshots"].as_array().unwrap().is_empty());
    assert!(cloud_zip.exists());
}

#[test]
fn cloud_is_opt_in_and_offline_copy_does_not_invalidate_local_save() {
    let f = Fixture::new();
    f.init();
    let config: Value =
        serde_json::from_slice(&fs::read(f.project.join(".v-cli/vv/backup.json")).unwrap())
            .unwrap();
    assert!(config.get("cloud_path").is_none());
    fs::write(
        f.project.join(".v-cli/vv/backup.json"),
        serde_json::to_vec(&json!({"cloud_path":f.root.path().join("offline")})).unwrap(),
    )
    .unwrap();
    let output = f.ok(&["save", "-t", "one", "-m", "test", "--yes", "--no-hooks"]);
    assert!(f.archive(0).is_file());
    assert!(output.contains("Cloud ZIP replica failed"));
    assert_eq!(fs::read(f.project.join("VERSION")).unwrap(), b"one\n");
}

#[test]
fn automatic_versions_update_the_marker_and_zip_and_increment_for_save_and_snap() {
    let f = Fixture::new();
    f.init();
    let today = chrono::Local::now().format("%Y.%m.%d.").to_string();
    f.ok(&["save", "-m", "first", "--yes", "--no-hooks"]);
    assert_eq!(
        fs::read_to_string(f.project.join("VERSION")).unwrap(),
        format!("{today}01\n")
    );
    // Reproduce the stale VERSION left by the previous implementation.
    fs::write(f.project.join("VERSION"), "2000.01.01.99\n").unwrap();
    f.ok(&["save", "-m", "second", "--yes", "--no-hooks"]);
    f.ok(&["snap", "-m", "third", "--yes", "--no-hooks"]);
    assert_eq!(
        fs::read_to_string(f.project.join("VERSION")).unwrap(),
        format!("{today}03\n")
    );
    for n in 0..3 {
        let expected = format!("{today}{:02}", n + 1);
        assert_eq!(f.index()["snapshots"][n]["id"], expected);
        let mut zip = zip::ZipArchive::new(fs::File::open(f.archive(n)).unwrap()).unwrap();
        let mut archived_version = String::new();
        zip.by_name("files/VERSION")
            .unwrap()
            .read_to_string(&mut archived_version)
            .unwrap();
        assert_eq!(archived_version, format!("{expected}\n"));
        let target = f.root.path().join(format!("restored-{n}"));
        f.ok(&[
            "restore",
            "--archive",
            f.archive(n).to_str().unwrap(),
            "--dir",
            target.to_str().unwrap(),
        ]);
        assert_eq!(
            fs::read_to_string(target.join("VERSION")).unwrap(),
            archived_version
        );
    }
}

#[test]
fn explicit_tags_update_existing_version_without_changing_the_previous_archive() {
    let f = Fixture::new();
    f.init();
    fs::write(f.project.join("VERSION"), "1.2.3\n").unwrap();
    f.ok(&["save", "-m", "manual version", "--yes", "--no-hooks"]);
    assert_eq!(f.index()["snapshots"][0]["id"], "1.2.3");
    let old_archive = fs::read(f.archive(0)).unwrap();
    f.save("v2.0.0");
    assert_eq!(
        fs::read_to_string(f.project.join("VERSION")).unwrap(),
        "v2.0.0\n"
    );
    assert_eq!(fs::read(f.archive(0)).unwrap(), old_archive);
    let mut zip = zip::ZipArchive::new(fs::File::open(f.archive(1)).unwrap()).unwrap();
    let mut archived_version = String::new();
    zip.by_name("files/VERSION")
        .unwrap()
        .read_to_string(&mut archived_version)
        .unwrap();
    assert_eq!(archived_version, "v2.0.0\n");
}

#[test]
fn cancelled_or_failed_save_does_not_rewrite_existing_version() {
    let f = Fixture::new();
    f.init();
    fs::write(f.project.join("VERSION"), "old\n").unwrap();
    f.ok(&["save", "-t", "new", "--no-hooks"]); // EOF cancels.
    assert_eq!(fs::read(f.project.join("VERSION")).unwrap(), b"old\n");
    fs::write(
        f.project.join(".v-cli/vv/config.toml"),
        "max_files_per_snapshot = 1\n",
    )
    .unwrap();
    assert!(
        failed(f.run(&["save", "-t", "new", "-m", "test", "-y", "--no-hooks"]))
            .contains("file count")
    );
    assert_eq!(fs::read(f.project.join("VERSION")).unwrap(), b"old\n");
    assert!(!f.store().join("index.json").exists());
    assert!(!fs::read_dir(f.store()).unwrap().any(|e| e
        .unwrap()
        .path()
        .extension()
        .is_some_and(|e| e == "zip")));
}

#[test]
fn index_failure_keeps_the_valid_zip_and_does_not_publish_the_version_marker() {
    let f = Fixture::new();
    f.init();
    fs::write(f.project.join("VERSION"), "old\n").unwrap();
    fs::create_dir(f.store().join("index.json")).unwrap();
    let error = failed(f.run(&["save", "-t", "new", "-m", "test", "-y", "--no-hooks"]));
    assert!(error.contains("ZIP saved, but index update failed"));
    assert_eq!(fs::read(f.project.join("VERSION")).unwrap(), b"old\n");
    let archives: Vec<_> = fs::read_dir(f.store())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    assert_eq!(archives.len(), 1);
    let target = f.root.path().join("restored");
    f.ok(&[
        "restore",
        "--archive",
        archives[0].to_str().unwrap(),
        "--dir",
        target.to_str().unwrap(),
    ]);
    assert_eq!(fs::read(target.join("VERSION")).unwrap(), b"new\n");
}

#[test]
fn ignored_version_is_updated_but_not_included_in_zip() {
    let f = Fixture::new();
    f.init();
    fs::write(f.project.join(".v-cli-ignore"), "VERSION\n").unwrap();
    f.save("one");
    assert_eq!(fs::read(f.project.join("VERSION")).unwrap(), b"one\n");
    let mut zip = zip::ZipArchive::new(fs::File::open(f.archive(0)).unwrap()).unwrap();
    assert!(zip.by_name("files/VERSION").is_err());
}

#[cfg(unix)]
#[test]
fn version_update_refuses_symlinks_and_readonly_files_and_preserves_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let f = Fixture::new();
    f.init();
    let outside = f.root.path().join("outside-version");
    fs::write(&outside, "outside\n").unwrap();
    let marker = f.project.join("VERSION");
    symlink(&outside, &marker).unwrap();
    // Ignoring the link must not allow the managed VERSION write to follow it.
    fs::write(f.project.join(".v-cli-ignore"), "VERSION\n").unwrap();
    assert!(
        failed(f.run(&["save", "-t", "new", "-m", "test", "-y", "--no-hooks"]))
            .contains("VERSION must be a regular file")
    );
    assert_eq!(fs::read(&outside).unwrap(), b"outside\n");
    fs::remove_file(&marker).unwrap();
    fs::write(&marker, "old\n").unwrap();
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(
        failed(f.run(&["save", "-t", "new", "-m", "test", "-y", "--no-hooks"]))
            .contains("read-only")
    );
    assert_eq!(fs::read(&marker).unwrap(), b"old\n");
    assert!(!f.store().join("index.json").exists());
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o640)).unwrap();
    f.save("new");
    assert_eq!(fs::read(&marker).unwrap(), b"new\n");
    assert_eq!(
        fs::metadata(&marker).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn duplicate_tags_rejected_and_cancelled_save_leaves_no_history_or_version_file() {
    let f = Fixture::new();
    f.init();
    f.ok(&["save", "--no-hooks"]); // EOF cancels.
    assert!(!f.project.join("VERSION").exists());
    assert!(!f.store().join("index.json").exists());
    failed(f.run(&["--non-interactive", "save", "--no-hooks"]));
    f.save("one");
    failed(f.run(&["save", "-t", "one", "-m", "test", "-y", "--no-hooks"]));
    assert_eq!(f.index()["snapshots"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read(f.project.join("VERSION")).unwrap(), b"one\n");
}

#[test]
fn refuses_archive_root_inside_project_including_symlink_alias() {
    let f = Fixture::new();
    let output = f
        .command(&f.project)
        .env("VV_ARCHIVE_ROOT", f.project.join("backups"))
        .arg("init")
        .output()
        .unwrap();
    assert!(failed(output).contains("outside"));
    assert!(!f.project.join("backups").exists());
    #[cfg(unix)]
    {
        let alias = f.root.path().join("alias");
        std::os::unix::fs::symlink(&f.project, &alias).unwrap();
        assert!(failed(
            f.command(&f.project)
                .env("VV_ARCHIVE_ROOT", alias.join("backups"))
                .arg("init")
                .output()
                .unwrap()
        )
        .contains("outside"));
    }
}

#[test]
fn restore_refuses_nonempty_targets_and_preserves_existing_files() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let target = f.root.path().join("existing");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), "valuable").unwrap();
    failed(f.run(&["restore", "one", "--dir", target.to_str().unwrap()]));
    assert_eq!(fs::read(target.join("keep")).unwrap(), b"valuable");
    assert!(!target.join("hello.txt").exists());
    fs::remove_file(target.join("keep")).unwrap();
    f.ok(&["restore", "one", "--dir", target.to_str().unwrap()]);
    assert!(target.join("hello.txt").is_file());
}

fn rewrite_zip(
    source: &Path,
    target: &Path,
    transform: impl Fn(&str, Vec<u8>) -> (String, Vec<u8>),
) {
    let mut reader = zip::ZipArchive::new(fs::File::open(source).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(fs::File::create(target).unwrap());
    for i in 0..reader.len() {
        let mut entry = reader.by_index(i).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        let (name, bytes) = transform(entry.name(), bytes);
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn corrupted_contents_and_path_traversal_are_rejected_before_target_publication() {
    let f = Fixture::new();
    f.init();
    f.save("one");
    let corrupt = f.root.path().join("corrupt.zip");
    rewrite_zip(&f.archive(0), &corrupt, |name, bytes| {
        (
            name.into(),
            if name == "files/hello.txt" {
                b"HELLO world\n".to_vec()
            } else {
                bytes
            },
        )
    });
    let target = f.root.path().join("restore");
    assert!(failed(f.run(&[
        "restore",
        "--archive",
        corrupt.to_str().unwrap(),
        "--dir",
        target.to_str().unwrap()
    ]))
    .contains("Integrity"));
    assert!(!target.exists());
    rewrite_zip(&f.archive(0), &corrupt, |name, bytes| {
        if name == "manifest.json" {
            let mut m: Value = serde_json::from_slice(&bytes).unwrap();
            for field in ["file_hashes", "file_sizes"] {
                let v = m[field]
                    .as_object_mut()
                    .unwrap()
                    .remove("hello.txt")
                    .unwrap();
                m[field]["../../escape.txt"] = v;
            }
            (name.into(), serde_json::to_vec(&m).unwrap())
        } else {
            (name.into(), bytes)
        }
    });
    failed(f.run(&[
        "restore",
        "--archive",
        corrupt.to_str().unwrap(),
        "--dir",
        target.to_str().unwrap(),
    ]));
    assert!(!f.root.path().join("escape.txt").exists());
    assert!(!target.exists());
}

#[cfg(unix)]
#[test]
fn rejects_source_and_target_symlinks_and_restores_executable_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let f = Fixture::new();
    f.init();
    fs::set_permissions(
        f.project.join("hello.txt"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    f.save("one");
    let target = f.root.path().join("target");
    f.ok(&["restore", "one", "--dir", target.to_str().unwrap()]);
    assert_ne!(
        fs::metadata(target.join("hello.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o111,
        0
    );
    let link = f.root.path().join("link");
    symlink(&target, &link).unwrap();
    failed(f.run(&[
        "restore",
        "one",
        "--dir",
        link.join("child").to_str().unwrap(),
    ]));
    symlink(f.root.path(), f.project.join("escape")).unwrap();
    failed(f.run(&["save", "-t", "two", "-m", "test", "-y", "--no-hooks"]));
}
