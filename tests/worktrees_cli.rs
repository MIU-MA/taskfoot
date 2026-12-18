#![cfg(windows)]
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = env::temp_dir().join(format!("taskfoot-wt-cli-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn installed_git() -> PathBuf {
    ["ProgramW6432", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .flat_map(|p| {
            [
                p.join("Git/cmd/git.exe"),
                p.join("Programs/Git/cmd/git.exe"),
            ]
        })
        .find(|p| p.is_file())
        .expect("Git for Windows must be installed to run worktree CLI tests")
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new(installed_git())
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_AUTHOR_NAME", "TaskFoot Test")
        .env("GIT_AUTHOR_EMAIL", "test@taskfoot.local")
        .env("GIT_COMMITTER_NAME", "TaskFoot Test")
        .env("GIT_COMMITTER_EMAIL", "test@taskfoot.local")
        .args(args)
        .status()
        .expect("spawn git");
    assert!(status.success(), "git {:?} failed in {:?}", args, dir);
}

fn taskfoot() -> Command {
    Command::new(env!("CARGO_BIN_EXE_taskfoot"))
}

#[test]
fn worktrees_cli_detects_remote_drift_gone_upstream_missing_dir_and_squash() {
    let sandbox = TempDir::new("remote");
    let bare = sandbox.0.join("origin.git");
    let repo = sandbox.0.join("app");
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&repo).unwrap();

    git(&bare, &["init", "--bare", "-b", "main"]);
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
    fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
    fs::write(repo.join("index.js"), "console.log('v1');\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init"]);
    git(&repo, &["push", "-u", "origin", "main"]);

    // Duplicate node_modules in main + another worktree.
    fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
    fs::write(repo.join("node_modules/pkg/a.js"), vec![b'a'; 2048]).unwrap();

    // Branch pushed to origin, then deleted on origin -> `[gone]` after fetch --prune.
    let gone_wt = sandbox.0.join("wt-gone");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/pr-gone",
            gone_wt.to_str().unwrap(),
        ],
    );
    fs::write(gone_wt.join("extra.js"), "export const x = 1;\n").unwrap();
    git(&gone_wt, &["add", "extra.js"]);
    git(&gone_wt, &["commit", "-m", "wip 1"]);
    git(&gone_wt, &["push", "-u", "origin", "feat/pr-gone"]);

    // Missing/prunable worktree (create then remove directory directly).
    let missing_wt = sandbox.0.join("wt-missing");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/missing",
            missing_wt.to_str().unwrap(),
        ],
    );
    fs::remove_dir_all(&missing_wt).unwrap();

    // Linked worktree with duplicate node_modules that stays behind origin/main.
    let behind_wt = sandbox.0.join("wt-behind");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/stale-base",
            behind_wt.to_str().unwrap(),
        ],
    );
    fs::create_dir_all(behind_wt.join("node_modules/pkg")).unwrap();
    fs::write(behind_wt.join("node_modules/pkg/a.js"), vec![b'a'; 4096]).unwrap();

    // Advance origin/main via a temporary clone so local main is 1 commit behind origin/main!
    let peer = sandbox.0.join("peer");
    git(
        &sandbox.0,
        &["clone", bare.to_str().unwrap(), peer.to_str().unwrap()],
    );
    fs::write(peer.join("index.js"), "console.log('v2');\n").unwrap();
    git(&peer, &["add", "index.js"]);
    git(&peer, &["commit", "-m", "remote advance"]);
    git(&peer, &["push", "origin", "main"]);
    // Delete feat/pr-gone on remote (simulating GitHub auto-delete after PR merge/close).
    git(&peer, &["push", "origin", "--delete", "feat/pr-gone"]);

    // Fetch --prune locally (local `main` stays behind `origin/main` by 1 commit!).
    git(&repo, &["fetch", "--prune", "origin"]);

    let out = taskfoot()
        .args(["worktrees", "--root"])
        .arg(&repo)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["schema_version"], 1);
    assert_eq!(data["base_ref"], "origin/main");
    assert_eq!(data["summary"]["total_worktrees"], 4);

    let wts = data["worktrees"].as_array().unwrap();
    let main_wt = wts.iter().find(|w| w["is_main"] == true).unwrap();
    assert_eq!(main_wt["behind"], 1);
    assert_eq!(main_wt["grade"], "amber");
    assert_eq!(main_wt["status_code"], "main_behind");

    let gone_entry = wts.iter().find(|w| w["branch"] == "feat/pr-gone").unwrap();
    assert_eq!(gone_entry["upstream_gone"], true);
    assert_eq!(gone_entry["grade"], "amber");
    assert_eq!(gone_entry["status_code"], "upstream_gone");

    let missing_entry = wts.iter().find(|w| w["branch"] == "feat/missing").unwrap();
    assert_eq!(missing_entry["missing"], true);
    assert_eq!(missing_entry["grade"], "green");
    assert_eq!(missing_entry["cleanup_cmd"], "git worktree prune");

    let node_dup = data["duplicate_caches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["kind"] == "node")
        .expect("should detect cross-worktree duplicate node_modules");
    assert_eq!(node_dup["worktree_count"], 2);
    assert_eq!(node_dup["duplicate_logical"], 2048);

    // Also verify human-readable text output runs cleanly.
    let text_out = taskfoot()
        .args(["worktrees", "--root"])
        .arg(&repo)
        .output()
        .unwrap();
    assert!(text_out.status.success());
    let text = String::from_utf8(text_out.stdout).unwrap();
    assert!(text.contains("Git 工作树体检"));
    assert!(text.contains("origin/main"));
    assert!(text.contains("跨工作树重复构建缓存"));

    // Verify Task Bill Drift Guard records branch + behind count on `taskfoot run`!
    let state = TempDir::new("state");
    let run_out = taskfoot()
        .current_dir(&repo)
        .env("LOCALAPPDATA", &state.0)
        .args([
            "run",
            "--label",
            "drift-check",
            "--",
            "cmd.exe",
            "/c",
            "exit 0",
        ])
        .output()
        .unwrap();
    assert!(run_out.status.success());

    let hist_out = taskfoot()
        .env("LOCALAPPDATA", &state.0)
        .args(["history", "--json"])
        .output()
        .unwrap();
    assert!(hist_out.status.success());
    let hist: Value = serde_json::from_slice(&hist_out.stdout).unwrap();
    let row = &hist["rows"][0];
    assert_eq!(row["label"], "drift-check");
    assert_eq!(row["git_ref"]["branch"], "main");
    assert_eq!(row["git_ref"]["base"], "origin/main");
    assert_eq!(row["git_ref"]["behind"], 1);
    assert_eq!(row["git_ref"]["ahead"], 0);

    let run_id = row["run_id"].as_str().unwrap();
    let bill_out = taskfoot()
        .env("LOCALAPPDATA", &state.0)
        .args(["bill", run_id])
        .output()
        .unwrap();
    assert!(bill_out.status.success());
    let bill_text = String::from_utf8(bill_out.stdout).unwrap();
    assert!(bill_text.contains("分支基准"));
    assert!(bill_text.contains("落后 origin/main 1 版"));
}

#[test]
fn worktrees_cli_rejects_non_git_folder_and_bad_args() {
    let empty = TempDir::new("nogit");
    let out = taskfoot()
        .args(["worktrees", "--root"])
        .arg(&empty.0)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["error"], "not_a_git_repo");

    let bad = taskfoot().args(["worktrees", "--bogus"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
}
