//! Only fresh, identity-checked profiles under target. No host sessions, global
//! process enumeration, real TEMP, manual PID probes or cleanup of user data.
#[path = "support/junction.rs"]
mod junction;
#[path = "../src/runner/test_support.rs"]
mod support;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
use taskfoot::{contracts::DirectoryId, disk::directory_id};
use uuid::Uuid;

const EXE: &str = env!("CARGO_BIN_EXE_taskfoot");
const PRIVATE: &str = "no-collection-from-args-43772";
const M: u64 = 1024 * 1024;

struct Lab {
    base: support::Fixture,
    project: PathBuf,
}
impl Lab {
    fn new() -> Self {
        let base = support::temp(Uuid::new_v4());
        let project = base.join("本地 test workspace");
        fs::create_dir(&project).unwrap();
        Self { base, project }
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(EXE);
        cmd.env("LOCALAPPDATA", &self.base)
            .env("TEMP", &self.base)
            .env("TMP", &self.base)
            .env("TRACE_PRIVATE", PRIVATE)
            .env("GIT_CEILING_DIRECTORIES", &self.base)
            .current_dir(&self.project);
        cmd
    }
    fn call(&self, args: &[&str], code: i32) -> Output {
        let out = self.command().args(args).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!stdout.contains(PRIVATE) && !err.contains(PRIVATE));
        assert_eq!(out.status.code(), Some(code), "{args:?}\n{err}\n{stdout}");
        out
    }
    fn resource(&self, id: &str, now: bool, code: i32) -> Value {
        let mut args = vec!["trace", id];
        if now {
            args.push("--now")
        }
        args.push("--json");
        let x = self.call(&args, code);
        let text = String::from_utf8(x.stdout).unwrap();
        for forbidden in [
            "workspace",
            ":\\",
            "file_id",
            "born",
            "TASKFOOT_RUN_ID",
            PRIVATE,
        ] {
            assert!(!text.contains(forbidden))
        }
        serde_json::from_str(&text).unwrap()
    }
    fn wrap(&self, options: &[&str], args: &[&str], code: i32) -> String {
        let exe = support::probe();
        let mut cmd = vec!["run", "--label", "合成任务"];
        cmd.extend(options);
        cmd.extend(["--", exe.to_str().unwrap()]);
        cmd.extend(args);
        let out = self.call(&cmd, code);
        assert!(out.stdout.is_empty());
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains("taskfoot trace"), "{err}");
        err.split_whitespace()
            .find_map(|s| Uuid::parse_str(s).ok())
            .unwrap()
            .to_string()
    }
    fn home(&self, id: &str) -> PathBuf {
        self.base.join("TaskFoot/runs").join(id)
    }
}

#[test]
fn concurrent_live_reads_are_isolated_and_superseded_by_immutable_reports() {
    let lab = Lab::new();
    let exe = support::probe();
    let mut tasks = [3, 7].map(|mb| {
        let mut child = lab
            .command()
            .args(["run", "--brief", "--watch", "2", "--label", "same", "--"])
            .arg(&exe)
            .args([
                "--file",
                PRIVATE,
                &(mb * M).to_string(),
                "--sleep-ms",
                "4700",
                "--exit",
                "7",
            ])
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        err.read_line(&mut line).unwrap();
        let id = line
            .split_whitespace()
            .find_map(|s| Uuid::parse_str(s).ok())
            .unwrap()
            .to_string();
        // Before the first disk tick the GUI must know to keep refreshing.
        let initial = lab.resource(&id, false, 4);
        assert_eq!(initial["collecting"], true);
        assert!(initial["logical_delta_bytes"].is_null());
        (id, child, err, mb)
    });
    assert_ne!(tasks[0].0, tasks[1].0);
    let start = Instant::now();
    for (id, _, _, mb) in &tasks {
        loop {
            let r = lab.resource(id, true, 4);
            if !r["trace"].is_null() {
                assert_eq!(r["trace"]["provisional"], true);
                assert_eq!(r["trace"]["points"][0]["after_exit"], false);
                assert_eq!(r["trace"]["points"][0]["disk"]["logical_bytes"], mb * M);
                assert_eq!(r["summary"]["last_process_count"], 1);
                assert!(r["summary"]["last_after_ms"].is_null());
                assert!(r["logical_delta_bytes"].is_null());
                assert!(
                    r["warnings"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("collecting"))
                );
                assert!(!lab.home(id).join("trace.json").exists());
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(4), "{r}");
            thread::sleep(Duration::from_millis(80))
        }
    }
    let items: Value = serde_json::from_slice(&lab.call(&["history", "--json"], 0).stdout).unwrap();
    assert_eq!(items["rows"].as_array().unwrap().len(), 2);
    assert!(
        items["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["resources"]["provisional"] == true)
    );
    for (id, child, _, mb) in &mut tasks {
        assert_eq!(child.wait().unwrap().code(), Some(7));
        let final_report = lab.resource(id, true, 0);
        assert_eq!(final_report["collecting"], false);
        assert_eq!(final_report["trace"]["provisional"], false);
        assert_eq!(final_report["current"]["logical_bytes"], *mb * M);
        assert_eq!(final_report["summary"]["last_process_count"], 0);
        assert!(final_report["summary"]["last_after_ms"].as_u64().unwrap() >= 2000);
        let stored = lab.home(id).join("trace.json");
        let mut invalid = final_report["trace"].clone();
        invalid["provisional"] = json!(true);
        fs::write(stored, serde_json::to_vec(&invalid).unwrap()).unwrap();
        lab.resource(id, false, 3);
    }
}

#[test]
fn default_is_bounded_and_new_switches_are_strict() {
    let lab = Lab::new();
    for bad in [
        "1",
        "3601",
        "-2",
        "+4",
        "1.5",
        "inf",
        "18446744073709551616",
    ] {
        lab.call(&["run", "--watch", bad, "--", "absent.exe"], 2);
    }
    lab.call(
        &["run", "--watch", "4", "--watch", "3", "--", "absent.exe"],
        2,
    );
    lab.call(&["trace", "../tmp", "--json"], 2);
    let id = Uuid::new_v4().to_string();
    lab.call(&["trace", &id, "--now", "--now", "--json"], 2);
    lab.call(&["trace", &id, "--top", "5"], 2);
    lab.call(&["trace", &id, "--now", "--top"], 2);
    lab.call(&["trace", &id, "--now", "--top", "3", "--top", "1"], 2);
    for bad in ["0", "129", "-1", "+5", "3.0", "18446744073709551616"] {
        lab.call(&["trace", &id, "--now", "--top", bad, "--json"], 2);
    }
    lab.call(&["trace", &id, "--deep", "--json"], 2);
    lab.resource(&id, false, 3);
    assert!(!lab.base.join("TaskFoot").exists());
    let id = lab.wrap(
        &[],
        &[
            "--file",
            "a.txt",
            "9",
            "--work-file",
            "b.txt",
            "17",
            "--exit",
            "7",
        ],
        7,
    );
    let x = lab.resource(&id, false, 0);
    assert_eq!(x["trace"]["watch_seconds"], 0);
    assert_eq!(x["summary"]["post_samples"], 1);
    assert_eq!(x["summary"]["last_process_count"], 0);
    assert_eq!(x["summary"]["growing_at_end"], 0);
    assert_eq!(x["summary"]["signals"], json!([]));
    assert!(x["current"].is_null());
    assert_eq!(x["trace"]["points"][0]["disk"]["logical_bytes"], 26);
    let y = lab.resource(&id, true, 0);
    assert_eq!(y["current"]["work_bytes"], 17);
    assert_eq!(y["logical_delta_bytes"], 0);
    assert!(y["summary"]["post_logical_delta_bytes"].is_null());
}

#[test]
fn a_busy_job_sums_simultaneous_samples_without_merging_process_histories() {
    let lab = Lab::new();
    let id = lab.wrap(
        &["--watch", "7"],
        &["--child-ms", "3500", "--signal", "--sleep-ms", "2100"],
        0,
    );
    let v = lab.resource(&id, false, 0);
    assert!(lab.home(&id).join("tmp/child-finished").is_file());
    let s = &v["summary"];
    assert_eq!(s["max_sampled_process_count"], 2);
    assert_eq!(s["last_process_count"], 0);
    assert_eq!(s["signals"].as_array().unwrap().len(), 2);
    assert_ne!(s["signals"][0]["instance"], s["signals"][1]["instance"]);
    assert_eq!(s["growing_at_end"], 0);
    let points = v["trace"]["points"].as_array().unwrap();
    for k in ["private_bytes", "working_set_bytes"] {
        let maximum = points
            .iter()
            .map(|p| {
                p["memory"]["processes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m[k].as_u64().unwrap())
                    .sum::<u64>()
            })
            .max()
            .unwrap();
        let field = if k == "private_bytes" {
            "max_sampled_private_bytes"
        } else {
            "max_sampled_working_set_sum_bytes"
        };
        assert_eq!(s[field], maximum);
        assert!(maximum > 0);
    }
}

#[test]
fn running_samples_and_private_arguments_never_leak_into_a_trace() {
    let lab = Lab::new();
    let id = lab.wrap(
        &["--watch", "30"],
        &["--work-file", PRIVATE, "714", "--sleep-ms", "1740"],
        0,
    );
    let x = lab.resource(&id, true, 0);
    assert_eq!(x["trace"]["points"][0]["after_exit"], false);
    assert_eq!(x["trace"]["points"][0]["memory"]["process_count"], 1);
    assert_eq!(x["trace"]["points"][0]["disk"]["work_bytes"], 714);
    assert_eq!(x["summary"]["post_samples"], 1);
    assert_eq!(x["summary"]["last_process_count"], 0);
    assert_eq!(x["summary"]["signals"][0]["trend"], "insufficient");
    assert_eq!(x["summary"]["signals"][0]["present_at_end"], false);
    let path = lab.home(&id).join("trace.json");
    assert!(!fs::read_to_string(&path).unwrap().contains(PRIVATE));
    let mut bad = x["trace"].clone();
    bad["points"][0]["memory"]["private_bytes"] = json!(1);
    fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
    assert_eq!(lab.resource(&id, false, 3)["error"], "invalid_history");
    lab.call(&["show", &id, "--json"], 0);
    let mut bad = x["trace"].clone();
    bad["run_id"] = json!(Uuid::new_v4());
    fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
    lab.resource(&id, true, 3);
    fs::rename(&path, lab.base.join("injected.json")).unwrap();
    let legacy = lab.resource(&id, true, 4);
    assert!(legacy["summary"].is_null() && legacy["trace"].is_null());
    assert!(legacy["logical_delta_bytes"].is_null());
    assert_eq!(legacy["current"]["logical_bytes"], 714);
}

#[test]
fn file_ranking_is_opt_in_current_only_bounded_and_ordered_by_allocation() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
    let lab = Lab::new();
    let id = lab.wrap(
        &[],
        &[
            "--file",
            "node_modules/dep/marker.bin",
            "1048576",
            "--work-file",
            "中文 目录/b.bin",
            "524288",
            "--work-file",
            "中文 目录/a.bin",
            "524288",
            "--file",
            "empty",
            "0",
        ],
        0,
    );
    let root = lab.home(&id);
    let original = fs::read(root.join("trace.json")).unwrap();
    let tmp = root.join("tmp");
    let work = root.join("work");
    let sparse = fs::File::create_new(tmp.join("sparse.zip")).unwrap();
    let mut used = 0;
    // SAFETY: the handle belongs to the new file in this test's own fixture.
    assert_ne!(
        unsafe {
            DeviceIoControl(
                sparse.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut used,
                std::ptr::null_mut(),
            )
        },
        0
    );
    sparse.set_len(128 * M).unwrap();
    drop(sparse);
    for name in [
        format!("{PRIVATE}.sqlite"),
        format!(".env.{PRIVATE}"),
        format!("node_modules/dep/{PRIVATE}.db"),
        format!("{PRIVATE}.rs"),
    ] {
        fs::File::create_new(tmp.join(name))
            .unwrap()
            .set_len(2 * M)
            .unwrap();
    }
    fs::create_dir(work.join("outputs")).unwrap();
    fs::File::create_new(work.join("outputs").join(PRIVATE))
        .unwrap()
        .set_len(2 * M)
        .unwrap();
    let secret_link = tmp.join(format!("hardlink-{PRIVATE}"));
    fs::File::create_new(&secret_link)
        .unwrap()
        .set_len(2 * M)
        .unwrap();
    fs::hard_link(&secret_link, work.join(PRIVATE)).unwrap();
    fs::File::create_new(root.join("not-registered"))
        .unwrap()
        .set_len(2 * M)
        .unwrap();
    let normal = lab.resource(&id, true, 0);
    assert!(normal.get("file_ranking").is_none());
    assert!(normal["current"]["shared"].as_bool().unwrap());
    assert!(!normal.to_string().contains("marker.bin"));
    let ranked = |top| {
        let out = lab.call(&["trace", &id, "--json", "--top", top, "--now"], 0);
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["current"], normal["current"]);
        assert_eq!(value["trace"], normal["trace"]);
        assert_eq!(value["file_ranking"]["order"], "allocated_bytes");
        assert_eq!(
            value["file_ranking"]["limit"],
            top.parse::<usize>().unwrap()
        );
        value["file_ranking"]["files"].as_array().unwrap().clone()
    };
    let all = ranked("128");
    assert_eq!(all.len(), 4, "{all:?}");
    assert_eq!(ranked("2"), all[..2]);
    assert_eq!(ranked("1"), all[..1]);
    assert_eq!(all[0]["path"], "tmp/node_modules/dep/marker.bin");
    assert_eq!(all[0]["kind"], "dependency");
    assert_eq!(all[1]["path"], "work/中文 目录/a.bin");
    assert_eq!(all[2]["path"], "work/中文 目录/b.bin");
    assert_eq!(all[2]["kind"], "other");
    assert_eq!(all[3]["path"], "tmp/sparse.zip");
    assert_eq!(all[3]["logical_bytes"], 128 * M);
    assert_eq!(all[3]["allocated_bytes"], 0);
    assert_eq!(all[3]["kind"], "archive");
    assert!(
        all.iter()
            .all(|f| f["modified_at"].is_string() && f.get("file_id").is_none())
    );
    let text =
        String::from_utf8(lab.call(&["trace", &id, "--now", "--top", "2"], 0).stdout).unwrap();
    assert!(text.contains("work/中文 目录/a.bin") && !text.contains("work/中文 目录/b.bin"));
    assert!(text.contains("不能证明") && !text.contains("sparse.zip"));
    assert_eq!(original, fs::read(root.join("trace.json")).unwrap());
    assert!(!String::from_utf8(original).unwrap().contains("marker.bin"));
    assert_eq!(lab.resource(&id, true, 0), normal);
}

#[test]
fn a_flat_total_can_hide_opposite_directory_changes_and_reclassification() {
    let lab = Lab::new();
    let label = format!("node_modules/{PRIVATE}");
    let id = lab.wrap(
        &[],
        &[
            "--file",
            &label,
            "8388608",
            "--file",
            "pack.tar.gz",
            "67108864",
            "--file",
            "data.sqlite",
            "4096",
            "--work-file",
            "small.txt",
            "17",
        ],
        0,
    );
    let root = lab.home(&id);
    let stored = root.join("trace.json");
    let original = fs::read(&stored).unwrap();
    assert!(!String::from_utf8_lossy(&original).contains(PRIVATE));
    let first = lab.resource(&id, true, 0);
    assert_eq!(first["trace"]["schema_version"], 2);
    let breakdown = &first["current"]["breakdown"];
    assert_eq!(breakdown["temp"]["file_count"], 3);
    assert_eq!(breakdown["temp"]["dependency_bytes"], 8 * M);
    assert_eq!(breakdown["temp"]["archive_bytes"], 64 * M);
    assert_eq!(breakdown["temp"]["protected_bytes"], 4096);
    assert_eq!(breakdown["work"]["other_bytes"], 17);
    assert_eq!(
        breakdown["temp"]["allocated_bytes"].as_u64().unwrap()
            + breakdown["work"]["allocated_bytes"].as_u64().unwrap(),
        first["current"]["allocated_bytes"].as_u64().unwrap()
    );
    let dest = root.join("work").join(PRIVATE);
    fs::rename(root.join("tmp").join(&label), &dest).unwrap();
    let moved = lab.resource(&id, true, 0);
    assert_eq!(moved["logical_delta_bytes"], 0);
    let delta = &moved["directory_delta"];
    assert_eq!(delta["temp"]["file_count"], -1);
    assert_eq!(delta["work"]["file_count"], 1);
    assert_eq!(delta["temp"]["dependency_bytes"], -8_388_608);
    assert_eq!(delta["work"]["other_bytes"], 8 * M);
    assert_eq!(delta["work"]["logical_bytes"], 8 * M);
    assert_eq!(delta["temp"]["archive_bytes"], 0);
    let text = String::from_utf8(lab.call(&["trace", &id, "--now"], 0).stdout).unwrap();
    assert!(
        text.contains("依赖减少 8 MiB") && text.contains("其他增加 8 MiB"),
        "{text}"
    );
    fs::rename(&dest, root.join("work/result.db")).unwrap();
    let changed = lab.resource(&id, true, 0);
    assert_eq!(changed["directory_delta"]["work"]["protected_bytes"], 8 * M);
    assert_eq!(changed["directory_delta"]["work"]["other_bytes"], 0);
    assert_eq!(original, fs::read(&stored).unwrap());

    // Simulate a v1 history with the same measurements. Neither the new
    // comparison nor the new charts may fill its gaps using present-day data.
    let mut t = first["trace"].clone();
    t["points"][0]["disk"]["breakdown"]["temp"]["file_count"] = json!(0);
    fs::write(&stored, serde_json::to_vec(&t).unwrap()).unwrap();
    assert_eq!(lab.resource(&id, false, 3)["error"], "invalid_history");
    t["schema_version"] = json!(1);
    for p in t["points"].as_array_mut().unwrap() {
        p["disk"].as_object_mut().unwrap().remove("breakdown");
    }
    fs::write(&stored, serde_json::to_vec(&t).unwrap()).unwrap();
    let old = lab.resource(&id, true, 0);
    assert!(old["directory_delta"].is_null() && old["summary"]["directory_trends"].is_null());
    assert_eq!(old["logical_delta_bytes"], 0);
    assert_eq!(old["work_delta_bytes"], 8 * M);
    assert_eq!(
        old["current"]["breakdown"]["work"]["protected_bytes"],
        8 * M
    );
}

#[test]
fn recheck_changes_and_shared_storage_are_identity_bound() {
    let lab = Lab::new();
    let id = lab.wrap(
        &[],
        &[
            "--file",
            "payload.zip",
            "262144",
            "--work-file",
            "out",
            "17",
        ],
        0,
    );
    let root = lab.home(&id);
    let read = || fs::read(root.join("trace.json")).unwrap();
    let original = read();
    let work = root.join("work");
    let escape = work.join("other");
    fs::create_dir(&escape).unwrap();
    let outside = lab.base.join("unregistered");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel"), [7; 98]).unwrap();
    junction::link(&lab.base, &escape, &outside);
    let skipped = lab.resource(&id, true, 4);
    let ranked = || {
        let out = lab.call(&["trace", &id, "--now", "--top", "3", "--json"], 4);
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["file_ranking"]["limit"], 3);
        assert_eq!(json["file_ranking"]["files"], Value::Null);
        assert!(!json.to_string().contains("payload.zip"));
    };
    ranked();
    assert!(
        skipped["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("reparse_skipped"))
    );
    assert!(
        skipped["logical_delta_bytes"].is_null() && skipped["current"]["logical_bytes"].is_null()
    );
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), [7; 98]);
    fs::remove_dir(&escape).unwrap(); // Remove only our fixture's junction.
    fs::hard_link(root.join("tmp/payload.zip"), work.join("alias")).unwrap();
    fs::create_dir(root.join("outside")).unwrap();
    fs::write(root.join("outside/untracked"), [0u8; 999]).unwrap();
    let linked = lab.resource(&id, true, 0);
    assert_eq!(linked["current"]["shared"], true);
    assert_eq!(linked["current"]["logical_bytes"], 262144 + 17);
    assert_eq!(linked["logical_delta_bytes"], 0);
    assert!(linked["current"]["breakdown"].is_null() && linked["directory_delta"].is_null());
    assert!(linked["current"]["temp_bytes"].is_null() && linked["current"]["work_bytes"].is_null());
    fs::write(work.join("increase"), [1; 456]).unwrap();
    assert_eq!(lab.resource(&id, true, 0)["logical_delta_bytes"], 456);
    fs::rename(work.join("alias"), lab.base.join("saved-a")).unwrap();
    fs::rename(root.join("tmp/payload.zip"), lab.base.join("saved-b")).unwrap();
    assert_eq!(
        lab.resource(&id, true, 0)["logical_delta_bytes"],
        456 - 262144
    );
    fs::rename(&work, lab.base.join("old-work")).unwrap();
    for replaced in [false, true] {
        if replaced {
            fs::create_dir(&work).unwrap()
        }
        let x = lab.resource(&id, true, 4);
        ranked();
        assert!(x["logical_delta_bytes"].is_null() && x["allocated_delta_bytes"].is_null());
        assert!(x["current"]["logical_bytes"].is_null());
        assert!(x["current"]["breakdown"].is_null() && x["directory_delta"].is_null());
        assert!(
            x["warnings"]
                .as_array()
                .unwrap()
                .contains(&json!("identity_changed"))
        );
    }
    assert_eq!(original, read());
    lab.resource(&id, false, 0);
}

#[test]
fn real_jobs_distinguish_exit_release_stable_and_growth() {
    let cases = [
        "exit", "release", "stable", "growth", "scratch", "plateau", "recover",
    ];
    let threads = cases.map(|case| {
        thread::spawn(move || {
            let lab = Lab::new();
            let watch = if matches!(case, "plateau" | "recover") {
                "18"
            } else {
                "12"
            };
            let id = lab.wrap(
                &["--watch", watch],
                &["--resource-case", case, "--exit", "7"],
                7,
            );
            let x = lab.resource(&id, true, 0);
            let summary = &x["summary"];
            assert_eq!(x["remaining_at_grace"], 1);
            let history = lab.call(&["history", "--json"], 0);
            let text = std::str::from_utf8(&history.stdout).unwrap();
            assert!(!text.contains("合成 probe.exe") && !text.contains("\"pid\""));
            let v: Value = serde_json::from_str(text).unwrap();
            let preview = &v["rows"][0]["resources"];
            assert_eq!(
                preview["growth_before_exit"],
                matches!(case, "growth" | "plateau")
            );
            assert_eq!(preview["high_plateau_at_end"], 0);
            assert_eq!(preview["slow_rise_at_end"], 0);
            assert_eq!(preview["last_process_count"], 0);
            assert_eq!(preview["logical_bytes"], x["current"]["logical_bytes"]);
            assert_eq!(summary["last_process_count"], 0);
            assert_eq!(summary["growing_at_end"], 0);
            let signal = &summary["signals"][0];
            assert_eq!(signal["present_at_end"], false);
            let trend = match case {
                "exit" => "insufficient",
                "release" | "recover" => "declined",
                "plateau" => "high_plateau",
                "stable" | "scratch" => "stable",
                _ => "growing",
            };
            assert_eq!(signal["trend"], trend, "{case}: {summary}");
            let (end, high) = match case {
                "growth" => (16 * M, 16 * M),
                "scratch" => (M, 12 * M),
                _ => (8 * M, 8 * M),
            };
            assert_eq!(
                summary["post_logical_delta_bytes"],
                end as i64 - (8 * M) as i64
            );
            assert_eq!(summary["max_sampled_logical_bytes"], high);
            assert_eq!(
                summary["directory_trends"]["temp"]["max_sampled_logical_bytes"],
                high
            );
            if case == "scratch" {
                let trend = &summary["directory_trends"]["temp"];
                assert_eq!(
                    trend["largest_file_growth"]["change"]["dependency_bytes"],
                    4 * M
                );
                assert_eq!(
                    summary["post_directory_delta"]["temp"]["dependency_bytes"],
                    -7_340_032
                );
            }
            assert_eq!(x["current"]["logical_bytes"], end);
            assert_eq!(x["logical_delta_bytes"], 0);
            assert_eq!(x["trace"]["points"][0]["disk"]["logical_bytes"], 8 * M);
            assert!(
                x["trace"]["points"][0]["memory"]["private_bytes"]
                    .as_u64()
                    .unwrap()
                    >= 16 * M
            );
            assert!(
                x["trace"]["points"][0]["memory"]["working_set_sum_bytes"]
                    .as_u64()
                    .unwrap()
                    > 0
            );
            assert!(
                x["holds"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("live_descendant"))
            );
            let r = lab.call(&["show", &id, "--json"], 0);
            let original: Value = serde_json::from_slice(&r.stdout).unwrap();
            assert_eq!(original["process"]["exit_code"], 7);
            assert_eq!(original["process"]["remaining"][0]["pid"], signal["pid"]);
            assert_eq!(original["scan"]["logical_bytes"], 8 * M);
            if case == "growth" {
                assert!(signal["growth_bytes"].as_u64().unwrap() >= 15 * M);
                assert!(signal["growth_span_ms"].as_u64().unwrap() >= 7800);
            }
            if matches!(case, "plateau" | "recover") {
                let rise = &signal["recent_rise"];
                assert!(
                    rise["to_bytes"].as_u64().unwrap()
                        >= rise["from_bytes"].as_u64().unwrap() + 15 * M
                );
                assert!(rise["after_samples"].as_u64().unwrap() >= 3);
                assert!(signal["growth_bytes"].is_null());
                let text = String::from_utf8(lab.call(&["trace", &id], 0).stdout).unwrap();
                assert!(text.contains("末次较增长前"));
                assert!(text.contains(if case == "plateau" {
                    "离开前高位趋稳"
                } else {
                    "已回落"
                }));
            }
            id
        })
    });
    let ids: std::collections::HashSet<_> =
        threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(ids.len(), cases.len());
}

#[test]
fn growth_alert_is_a_snapshot_and_never_claims_current_liveness() {
    let lab = Lab::new();
    let id = lab.wrap(&["--watch", "10"], &["--resource-case", "growth"], 0);
    let data = lab.resource(&id, false, 0);
    let path = lab.home(&id).join("tmp/sample-finished");
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(data["summary"]["growing_at_end"], 1);
    assert_eq!(data["summary"]["last_process_count"], 1);
    assert_eq!(data["summary"]["signals"][0]["present_at_end"], true);
    assert_eq!(data["summary"]["growth_rule"]["min_growth_bytes"], 8 * M);
    let then = lab.resource(&id, true, 0);
    assert_eq!(data["summary"], then["summary"]);
    assert_eq!(then["temp_delta_bytes"], 0);
    let text = String::from_utf8(lab.call(&["trace", &id, "--now"], 0).stdout).unwrap();
    assert!(
        text.contains("建议排查")
            && text.contains("不能据此确认内存泄漏")
            && text.contains("历史快照")
    );
    assert!(!text.contains("可以删除"));
    lab.call(&["plan", &id, "--json"], 4);
}

#[test]
fn large_tree_backoff_keeps_sampling_memory_and_never_invents_a_delta() {
    let lab = Lab::new();
    let bulk = lab.base.join("large");
    fs::create_dir(&bulk).unwrap();
    for i in 0..20_010 {
        fs::File::create_new(bulk.join(i.to_string())).unwrap();
    }
    fs::write(bulk.join("known-size"), [9; 700]).unwrap();
    let mut child = lab
        .command()
        .args(["run", "--brief", "--"])
        .arg(support::probe())
        .args(["--sleep-ms", "5500"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    err.read_line(&mut line).unwrap();
    let id = line
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok())
        .unwrap()
        .to_string();
    let work = lab.home(&id).join("work");
    directory_id(&work).unwrap();
    fs::rename(bulk, work.join("bulk")).unwrap();
    assert!(child.wait().unwrap().success());
    let value = lab.resource(&id, true, 4);
    assert_eq!(value["current"]["logical_bytes"], 700);
    assert_eq!(value["current"]["work_bytes"], 700);
    assert!(value["logical_delta_bytes"].is_null() && value["allocated_delta_bytes"].is_null());
    let samples = value["trace"]["points"].as_array().unwrap();
    let warn = |p: &Value, code: &str| {
        p["disk"]["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!(code))
    };
    assert!(warn(samples.last().unwrap(), "scan_limit"));
    assert!(samples.iter().any(|p| warn(p, "disk_backoff")
        && p["disk"]["logical_bytes"].is_null()
        && p["memory"]["private_bytes"].as_u64().is_some_and(|n| n > 0)));
    assert!(value["summary"]["observed_logical_delta_bytes"].is_null());
}
