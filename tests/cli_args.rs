use serde_json::Value;
use std::process::Command;

#[test]
fn display_version_is_consistent_with_the_package_and_cli_help() {
    let bin = env!("CARGO_BIN_EXE_taskfoot");
    let version = Command::new(bin).arg("--version").output().unwrap();
    let help = Command::new(bin).arg("--help").output().unwrap();
    let displayed = format!("TaskFoot {}", taskfoot::contracts::VERSION);
    assert!(version.status.success() && help.status.success());
    assert_eq!(String::from_utf8(version.stdout).unwrap().trim(), displayed);
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(
        help.starts_with(&displayed)
            && help.contains("--space")
            && help.contains("--cargo-target")
            && help.contains("recheck <run-id>")
    );
}

#[test]
fn rejected_input_is_private_json() {
    for args in [
        vec!["show", r"..\synthetic-secret", "--json"],
        vec!["audit", r"..\synthetic-secret", "--json"],
        vec!["audit", "--top", "0", "--json"],
        vec!["audit", "--top", "129", "--json"],
        vec![
            "changes",
            "--root",
            ".",
            "--since",
            r"..\synthetic-secret",
            "--json",
        ],
        vec!["changes", "--root", ".", "--json"],
        vec!["baseline", "--root", ".", "--top", "0", "--json"],
        vec!["baseline", "--root", ".", "--space", "--json"],
        vec!["baseline", "--root", ".", "--top", "129", "--json"],
        vec!["verify", "synthetic-secret", "--json"],
        vec!["scan", "--json"],
        vec!["scan", "--root", ".", "--by-allocated", "--json"],
        vec!["scan", "--root", ".", "--out", "report.html", "--json"],
        vec![
            "scan",
            "--root",
            ".",
            "--space",
            "--top",
            "0",
            "--out",
            "report.html",
            "--json",
        ],
        vec![
            "scan",
            "--root",
            ".",
            "--space",
            "--top",
            "129",
            "--out",
            "report.html",
            "--json",
        ],
        vec![
            "scan",
            "--root",
            ".",
            "--space",
            "--out",
            "report.html",
            "--out",
            "report2.html",
            "--json",
        ],
        vec!["review", "--root", ".", "--by-allocated", "--json"],
        vec!["review", "--root", ".", "--since", "latest", "--json"],
        vec![
            "review",
            "--root",
            ".",
            "--space",
            "--since",
            r"..\synthetic-secret",
            "--json",
        ],
        vec![
            "review", "--root", ".", "--space", "--since", "latest", "--since", "latest", "--json",
        ],
        vec!["baseline", "--root", ".", "--since", "latest", "--json"],
        vec![
            "review",
            "--root",
            ".",
            "--space",
            "--by-allocated",
            "--by-allocated",
            "--json",
        ],
        vec!["scan", "--top", "-1", "--json"],
        vec!["scan", "--root", "", "--json"],
        vec![
            "review",
            "--root",
            ".",
            "--space",
            "--probe-seconds",
            "31",
            "--json",
        ],
        vec!["review", "--root", ".", "--probe-seconds", "1", "--json"],
        vec!["review", "--root", ".", "--space", "--space", "--json"],
        vec!["review", "--root", ".", "--out", "report.html", "--json"],
        vec![
            "review", "--space", "--root", ".", "--out", "a.html", "--out", "b.html", "--json",
        ],
        vec!["show", "--json", "--json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_taskfoot"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["error"], "invalid_arguments");
        for data in [out.stderr, out.stdout] {
            assert!(!String::from_utf8_lossy(&data).contains("synthetic-secret"))
        }
    }
}
#[test]
fn run_needs_a_boundary_and_an_executable() {
    for args in [
        vec!["run", "--"],
        vec!["run", "secret.exe"],
        vec!["run", "--label", "../secret", "--", "secret.exe"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_taskfoot"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("secret"));
    }
}
