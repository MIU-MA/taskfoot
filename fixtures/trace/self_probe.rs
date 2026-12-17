//! Disposable Windows x64 workload for TaskFoot's two-second observation.
//! The private-memory readings below are from this synthetic process only.
use std::ffi::c_void;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
type Handle = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Counters {
    size: u32,
    faults: u32,
    peak_ws: usize,
    ws: usize,
    pool: [usize; 4],
    page: usize,
    peak_page: usize,
    private: usize,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn K32GetProcessMemoryInfo(h: Handle, info: *mut Counters, size: u32) -> i32;
    fn WaitForSingleObject(h: Handle, timeout: u32) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
}
fn measured() -> Counters {
    let mut m = Counters {
        size: size_of::<Counters>() as u32,
        ..Default::default()
    };
    assert_eq!(m.size, 80);
    // Borrow only the current process and write into a full-size native struct.
    assert_ne!(
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.size) },
        0
    );
    m
}
fn dir(path: &std::path::Path) {
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(meta.is_dir() && meta.file_attributes() & 0x400 == 0);
    assert_eq!(
        fs::canonicalize(path)
            .unwrap()
            .to_string_lossy()
            .trim_start_matches(r"\\?\"),
        path.to_str().unwrap()
    );
}
fn main() {
    let args: Vec<_> = env::args().collect();
    let case = args[1].as_str();
    assert!(matches!(case, "exit" | "release" | "stable" | "growth"));
    let base = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
    let id = env::var("TASKFOOT_RUN_ID").unwrap();
    assert!(id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'));
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("tf-lab-")
    );
    assert_eq!(env::var_os("TF_LAB_ROOT").unwrap(), base);
    let tmp = base.join("TaskFoot").join("runs").join(&id).join("tmp");
    for key in ["TEMP", "TMP"] {
        assert_eq!(env::var_os(key).unwrap(), tmp)
    }
    dir(&base);
    dir(&tmp);
    if args.len() == 2 {
        let mut child = Command::new(env::current_exe().unwrap())
            .arg(case)
            .arg(process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut message = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut message)
            .unwrap();
        assert_eq!(message.trim(), "ready");
        println!("{} {}", child.id(), id);
        // Drop the handle. The child observes this root's exit, runs for at
        // most a few cycles, and exits independently of the outer wrapper.
        return;
    }
    assert_eq!(args.len(), 3);
    let parent = unsafe { OpenProcess(0x00100000, 0, args[2].parse().unwrap()) };
    assert!(!parent.is_null());
    // Owned wait-only handle acquired before the parent leaves its handshake.
    let parent = unsafe { OwnedHandle::from_raw_handle(parent) };
    assert!(fs::read_dir(&tmp).unwrap().next().is_none());
    let deps = tmp.join("node_modules");
    fs::create_dir(&deps).unwrap();
    dir(&deps);
    let mut f = fs::File::create_new(deps.join("fixture.bin")).unwrap();
    let mut csv = fs::File::create_new(base.join("samples.csv")).unwrap();
    writeln!(csv, "t_ms,private_bytes,working_set_bytes,file_bytes").unwrap();
    const M: usize = 1 << 20;
    let mut retained = vec![vec![0x3c_u8; 16 * M]];
    for _ in 0..8 {
        f.write_all(&retained[0][..M]).unwrap()
    }
    f.flush().unwrap();
    std::hint::black_box(&retained);
    println!("ready");
    std::io::stdout().flush().unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(parent.as_raw_handle(), 8000) },
        0
    );
    let t = Instant::now();
    drop(parent);
    let at = |ms| thread::sleep(Duration::from_millis(ms).saturating_sub(t.elapsed()));
    for step in 0..=4 {
        if step > 0 {
            at(1000 + 2000 * step);
            if case == "exit" {
                break;
            }
            if step == 1 && case == "release" {
                retained.clear();
            }
            // Same short 4 MiB allocation per cycle. Only one case keeps it.
            let data = vec![step as u8; 4 * M];
            std::hint::black_box(&data);
            if case == "growth" {
                f.write_all(&data[..2 * M]).unwrap();
                f.flush().unwrap();
                retained.push(data)
            }
        }
        at(2000 + 2000 * step);
        std::hint::black_box(&retained);
        let m = measured();
        writeln!(
            csv,
            "{},{},{},{}",
            t.elapsed().as_millis(),
            m.private,
            m.ws,
            f.metadata().unwrap().len()
        )
        .unwrap();
        csv.flush().unwrap()
    }
    if case != "exit" {
        at(11000);
    }
    drop(f);
    drop(csv);
    fs::File::create_new(base.join("done")).unwrap();
}
