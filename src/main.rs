fn main() {
    std::process::exit(taskfoot::dispatch(std::env::args_os().skip(1).collect()))
}
