use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn update_is_dispatched_without_project_setup_or_ai_fallback() {
    let work = tempfile::tempdir().unwrap();
    let marker = work.path().join("VERSION");
    fs::write(&marker, b"original").unwrap();
    for exe in [env!("CARGO_BIN_EXE_vv"), env!("CARGO_BIN_EXE_vibeversion")] {
        let run = |args: &[&str]| {
            Command::new(exe)
                .args(args)
                .current_dir(work.path())
                .env("VIBE_HOME", work.path().join("uninitialized"))
                .env("PATH", "")
                .output()
                .unwrap()
        };
        let bare = run(&["update"]);
        assert!(!bare.status.success());
        assert!(String::from_utf8_lossy(&bare.stderr).contains("Usage:"));
        let unauthorized = run(&["update", "--online"]);
        assert!(!unauthorized.status.success());
        assert!(String::from_utf8_lossy(&unauthorized.stderr).contains("--yes"));
        let unmanaged = run(&[
            "--json",
            "--request-id",
            "test",
            "update",
            "--rollback",
            "--yes",
        ]);
        assert!(!unmanaged.status.success());
        assert!(unmanaged.stderr.is_empty());
        let result: Value = serde_json::from_slice(&unmanaged.stdout).unwrap();
        assert_eq!(result["protocolVersion"], "1.0");
        assert_eq!(result["requestId"], "test");
        assert_eq!(result["ok"], false);
        assert!(matches!(
            result["error"]["code"].as_str(),
            Some("MANAGED_UPDATE_REFUSED" | "FEATURE_UNAVAILABLE")
        ));
    }
    assert_eq!(fs::read(&marker).unwrap(), b"original");
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 1);
}
