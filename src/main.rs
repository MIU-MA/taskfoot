#[cfg(windows)]
fn main() {
    std::process::exit(taskfoot::dispatch(std::env::args_os().skip(1).collect()))
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "TaskFoot desktop: cargo run --bin taskfoot-gui. The NTFS / Job Object CLI requires Windows."
    );
    std::process::exit(2)
}
