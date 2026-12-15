use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
use uuid::Uuid;

const BIN: &str = env!("CARGO_BIN_EXE_taskfoot");
struct Case(PathBuf);
impl Case {
    fn new() -> Self {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        assert_eq!(
            target.canonicalize().unwrap().parent(),
            Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );
        let path = target.join(format!("cli 测试 {}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        assert_eq!(
            path.canonicalize().unwrap().parent(),
            Some(target.canonicalize().unwrap().as_path())
        );
        Self(path)
    }
    fn invoke(&self, args: &[&str], code: i32) -> Output {
        let out = Command::new(BIN)
            .args(args)
            .env("LOCALAPPDATA", &self.0)
            .env("DEMO_TOKEN", "synthetic-token")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }
    fn json(&self, action: &str, id: &str, code: i32) -> Value {
        serde_json::from_slice(&self.invoke(&[action, id, "--json"], code).stdout).unwrap()
    }
    fn locate(&self) -> (String, PathBuf) {
        let mut runs = fs::read_dir(self.0.join("TaskFoot/runs")).unwrap();
        let run = runs.next().unwrap().unwrap().path();
        assert!(runs.next().is_none());
        let id = run.file_name().unwrap().to_str().unwrap().to_owned();
        Uuid::parse_str(&id).unwrap();
        (id, run)
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        if self.0.parent() == Some(target.as_path())
            && self
                .0
                .canonicalize()
                .ok()
                .is_some_and(|p| p.parent() == target.canonicalize().ok().as_deref())
        {
            // Rust on Windows unlinks reparse points without descending into them.
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}
#[test]
fn interrupted_start_has_no_invented_totals() {
    let case = Case::new();
    let absent = case.0.join("synthetic-secret.exe");
    let out = case.invoke(&["run", "--", absent.to_str().unwrap()], 2);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("synthetic-secret"));
    let (id, run) = case.locate();
    assert!(!run.join("report.json").exists());
    assert_eq!(case.json("show", &id, 0)["status"], "interrupted");
    assert!(case.json("verify", &id, 4)["decrease_bytes"].is_null());
    fs::write(run.join("report.json"), b"{broken").unwrap();
    assert_eq!(case.json("show", &id, 3)["error"], "invalid_history");
}
#[test]
fn immutable_private_report_and_replaced_directory() {
    let case = Case::new();
    let result = case.invoke(
        &[
            "run",
            "--label",
            "样例 75",
            "--",
            BIN,
            "--help",
            "synthetic-secret",
        ],
        0,
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("TaskFoot"));
    let (id, run) = case.locate();
    for name in ["started.json", "report.json"] {
        let data = fs::read_to_string(run.join(name)).unwrap();
        for secret in [
            "synthetic-token",
            "synthetic-secret",
            "taskfoot.exe",
            "cli 测试",
        ] {
            assert!(!data.contains(secret))
        }
    }
    let report = fs::read(run.join("report.json")).unwrap();
    let shown = case.json("show", &id, 0);
    assert_eq!(shown["label"], "样例 75");
    assert_eq!(shown["process"]["exit_code"], 0);
    assert!(shown.get("temp").is_none());
    let tmp = run.join("tmp");
    fs::write(tmp.join("more"), b"abc").unwrap();
    assert_eq!(case.json("verify", &id, 0)["decrease_bytes"], -3);
    fs::rename(&tmp, run.join("first")).unwrap();
    assert_eq!(case.json("verify", &id, 4)["comparable"], false);
    fs::create_dir(&tmp).unwrap();
    assert!(case.json("verify", &id, 4)["decrease_bytes"].is_null());
    assert_eq!(fs::read(run.join("report.json")).unwrap(), report);
    assert_eq!(case.json("show", &id, 0), shown);
}

#[test]
fn closed_diagnostics_must_not_replace_child_status() {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    let case = Case::new();
    let mut proc = Command::new(BIN)
        .args(["run", "--", BIN, "show", &Uuid::new_v4().to_string()])
        .env("LOCALAPPDATA", &case.0)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(proc.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.contains("任务编号"));
    assert_eq!(proc.wait().unwrap().code(), Some(3));
    let (id, _) = case.locate();
    assert_eq!(case.json("show", &id, 0)["process"]["exit_code"], 3);
}

#[test]
fn occupied_report_destination_is_preserved() {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    let case = Case::new();
    let mut proc = Command::new(BIN)
        .args(["run", "--", BIN, "--help"])
        .stdout(Stdio::null())
        .env("LOCALAPPDATA", &case.0)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = BufReader::new(proc.stderr.take().unwrap());
    let mut line = String::new();
    pipe.read_line(&mut line).unwrap();
    let (id, home) = case.locate();
    assert!(line.contains(&id));
    let report = home.join("report.json");
    let marker = home.join("reserved");
    fs::write(&marker, b"sentinel").unwrap();
    fs::hard_link(&marker, &report).unwrap();
    let diagnostic = pipe
        .lines()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    assert_eq!(proc.wait().unwrap().code(), Some(0));
    assert!(diagnostic.contains("报告写入失败") && diagnostic.contains(&id));
    assert_eq!(fs::read(&marker).unwrap(), b"sentinel");
    assert_eq!(fs::read(&report).unwrap(), b"sentinel");
    assert_eq!(case.json("show", &id, 3)["error"], "invalid_history");
}
