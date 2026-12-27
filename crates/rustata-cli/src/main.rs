#[global_allocator]
static GLOBAL_ALLOC: rustata_kernel::EvictingSystemAlloc = rustata_kernel::EvictingSystemAlloc;

fn main() {
    rustata_protocol::heap::configure();
    let code = rustata_cli::run(std::env::args_os());
    if code != 0 {
        std::process::exit(code);
    }
}
