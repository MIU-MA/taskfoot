use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};
use taskfoot::{
    contracts::{Coverage, DirectoryId, RunObservation, RunSpec},
    disk::directory_id,
    runner::execute,
};
use uuid::Uuid;

#[path = "../src/runner/test_support.rs"]
mod support;

fn spec(args: &[&str]) -> RunSpec {
    RunSpec {
        run_id: Uuid::new_v4(),
        exe: support::probe().into(),
        args: args.iter().map(Into::into).collect(),
    }
}

fn observed(obs: &RunObservation) {
    assert_eq!(obs.coverage, Coverage::Job);
    assert!(obs.warnings.is_empty(), "{:?}", obs.warnings);
    assert!(obs.cpu_ms.is_some());
    assert!(obs.peak_commit_bytes.is_some_and(|bytes| bytes > 0));
    assert!(obs.observed_after_ms.is_some_and(|ms| ms >= 2000));
}

#[test]
fn same_name_parallel_tasks_keep_arguments_and_parent_environment() {
    let environment = || ["TEMP", "TMP", "TASKFOOT_RUN_ID", "PATH"].map(env::var_os);
    let before = environment();
    let cwd = env::current_dir().unwrap();
    let start = Barrier::new(2);
    // Labels belong to the CLI. At the runner boundary both commands use
    // exactly the same executable and output name, with independent UUIDs.
    let run = |size| {
        start.wait();
        let mut spec = spec(&["--file", "依赖 包/同名.bin", size, "--check-argv"]);
        spec.args.push(cwd.clone().into());
        spec.args.extend(
            [
                "",
                "中文 空格",
                "a\tb",
                "a\"b",
                "x\\\"y",
                "尾部 \\",
                "&|<>%",
            ]
            .map(std::ffi::OsString::from),
        );
        let dir = support::temp(spec.run_id);
        let wall = Instant::now();
        let (obs, elapsed) = execute(&spec, &dir).unwrap();
        assert!(wall.elapsed() >= Duration::from_millis(elapsed + 2000));
        assert_eq!(obs.exit_code, Some(0));
        observed(&obs);
        assert!(obs.remaining.unwrap().is_empty());
        assert_eq!(
            fs::metadata(dir.join("依赖 包/同名.bin")).unwrap().len(),
            size.parse::<u64>().unwrap()
        );
        (spec.run_id, dir)
    };
    let (a, b) = thread::scope(|scope| {
        let first = scope.spawn(|| run("3145728"));
        let second = scope.spawn(|| run("7340032"));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_ne!(a.0, b.0);
    assert_ne!(a.1, b.1);
    assert_eq!(environment(), before);
    assert_eq!(env::current_dir().unwrap(), cwd);
}

#[test]
fn nonzero_root_leaves_one_short_lived_child_that_exits_on_its_own() {
    let spec = spec(&["--count", "--child-ms", "8000", "--signal", "--exit", "7"]);
    let dir = support::temp(spec.run_id);
    let (obs, _) = execute(&spec, &dir).unwrap();
    assert_eq!(obs.exit_code, Some(7));
    observed(&obs);
    let children = obs.remaining.unwrap();
    assert_eq!(children.len(), 1);
    assert_ne!(children[0].pid, 0);
    assert_eq!(children[0].name.as_deref(), Some("合成 probe.exe"));
    assert_eq!(
        fs::read_to_string(dir.join("launches.txt")).unwrap(),
        format!("{}\n", spec.run_id)
    );

    // A marker after the grace period proves that closing our job did not
    // terminate this child. No PID-based cleanup or arbitrary process query.
    let marker = dir.join("child-finished");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !marker.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    assert!(marker.is_file());
}

#[test]
fn malformed_commands_and_nonempty_dirs_are_rejected_before_launch() {
    let mut workload = spec(&["--count"]);
    let dir = support::temp(workload.run_id);
    let exe = workload.exe.clone();
    for bad in ["", "fake.CmD", "fake.bat ", "x\".exe", "not\0valid"] {
        workload.exe = bad.into();
        assert!(execute(&workload, &dir).is_err());
    }
    workload.exe = dir.join("missing.exe").into();
    assert!(execute(&workload, &dir).is_err());
    workload.exe = exe;
    workload.args.push("secret\0argument".into());
    let err = execute(&workload, &dir).unwrap_err();
    assert!(!err.to_string().contains("secret"));
    assert_eq!(fs::read_dir(&*dir).unwrap().count(), 0);
    workload.args.pop();
    fs::File::create_new(dir.join("preserve")).unwrap();
    assert!(execute(&workload, &dir).is_err());
    assert!(execute(&workload, Path::new("relative")).is_err());
    assert_eq!(fs::read_dir(&*dir).unwrap().count(), 1);
}

#[test]
fn a_preexisting_cargo_target_blocks_launch_even_inside_the_original_work_directory() {
    let job = spec(&["--count"]);
    let dir = support::temp(job.run_id);
    let work = dir.with_file_name("work");
    fs::create_dir(&work).unwrap();
    let initial = directory_id(&work).unwrap();
    let target = work.join("cargo-target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("untouched"), b"known").unwrap();
    assert_eq!(directory_id(&work).unwrap(), initial);
    let result = taskfoot::runner::execute_with_cargo_target(&job, &dir);
    assert!(result.is_err(), "a pre-populated target was accepted");
    assert_eq!(fs::read(target.join("untouched")).unwrap(), b"known");
    assert!(fs::read_dir(&*dir).unwrap().next().is_none());
    fs::rename(&target, dir.with_file_name("saved")).unwrap();
    fs::create_dir(&target).unwrap();
    assert!(taskfoot::runner::execute_with_cargo_target(&job, &dir).is_err());
    assert!(fs::read_dir(&*dir).unwrap().next().is_none());
}

#[test]
fn redirected_streams_and_unrelated_environment_reach_the_child() {
    // Re-enter the test under pipes without touching the test host's handles
    // or environment. Exercise all 32 exit-code bits on the same launch.
    if env::var("TASKFOOT_PROBE_MARKER").as_deref() == Ok("inherited") {
        let spec = spec(&["--check-stdio", "--exit", "4294967295"]);
        let (obs, _) = execute(&spec, &support::temp(spec.run_id)).unwrap();
        assert_eq!(obs.exit_code, Some(u32::MAX));
        return;
    }
    let temp = support::temp(Uuid::new_v4());
    let mut host = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "redirected_streams_and_unrelated_environment_reach_the_child",
            "--nocapture",
        ])
        .env("TASKFOOT_PROBE_MARKER", "inherited")
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    host.stdin
        .take()
        .unwrap()
        .write_all(b"probe-input\n")
        .unwrap();
    let output = host.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("probe-stdout"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("probe-stderr"));
}
