//! A11. Run from an ordinary writable directory with a release build.
use std::{
    env, fs, io,
    os::windows::io::AsRawHandle,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use taskfoot::disk::directory_id;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    Threading::WaitForSingleObject,
};

fn measure(label: &str, bin: &Path, root: &Path, scan: bool) -> io::Result<()> {
    let mut cmd = Command::new(bin);
    cmd.current_dir(root)
        .env("LOCALAPPDATA", root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if scan {
        cmd.args(["scan", "--root", "small", "--json"]);
    } else {
        cmd.args(["run", "--"])
            .arg(env::current_exe()?)
            .arg("empty");
    }
    let start = Instant::now();
    let child = cmd.spawn()?;
    let mut peak = 0;
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    loop {
        // SAFETY: child owns the handle until wait_with_output. Only the
        // wrapper is measured. This query does not include its descendants.
        if unsafe {
            GetProcessMemoryInfo(
                child.as_raw_handle(),
                &mut mem,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        } != 0
        {
            peak = peak.max(mem.PeakWorkingSetSize);
        }
        match unsafe { WaitForSingleObject(child.as_raw_handle(), 1) } {
            WAIT_OBJECT_0 => break,
            WAIT_TIMEOUT => continue,
            _ => return Err(io::Error::last_os_error()),
        }
    }
    let elapsed = start.elapsed();
    let out = child.wait_with_output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let grace = if scan {
        Duration::ZERO
    } else {
        Duration::from_secs(2)
    };
    let memory = if peak > 0 {
        format!("{:.2}", peak as f64 / 1048576.)
    } else {
        "unknown".to_owned()
    };
    println!(
        "{label},{:.2},{},{:.2},{memory}",
        elapsed.as_secs_f64() * 1000.,
        grace.as_millis(),
        elapsed.saturating_sub(grace).as_secs_f64() * 1000.
    );
    Ok(())
}

fn main() -> io::Result<()> {
    if env::args().nth(1).as_deref() == Some("empty") {
        return Ok(());
    }
    let me = env::current_exe()?;
    let mut bin = me.with_file_name("taskfoot.exe");
    if !bin.is_file() && me.parent().unwrap().ends_with("examples") {
        bin = me.parent().unwrap().with_file_name("taskfoot.exe");
    }
    assert!(bin.is_file());
    let cwd = env::current_dir()?;
    directory_id(&cwd)?;
    let root = cwd.join(format!("taskfoot-bench-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let identity = directory_id(&root)?;
    let small = root.join("small");
    fs::create_dir(&small)?;
    for i in 0..10_000 {
        fs::File::create_new(small.join(format!("{i}.bin")))?.set_len(128)?;
    }
    println!("case,wall_ms,fixed_ms,excluding_fixed_ms,wrapper_peak_working_set_MiB");
    for label in ["first", "warm-1", "warm-2"] {
        measure(label, &bin, &root, true)?
    }
    for i in 1..=5 {
        measure(&format!("empty-{i}"), &bin, &root, false)?
    }
    assert_eq!(identity, directory_id(&root)?);
    fs::remove_dir_all(root)
}
