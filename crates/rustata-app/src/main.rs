// No console window behind the app in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[global_allocator]
static GLOBAL_ALLOC: rustata_kernel::EvictingSystemAlloc = rustata_kernel::EvictingSystemAlloc;

fn main() {
    rustata_protocol::heap::configure();
    if let Some(args) = rustata_app::terminal::command_line(std::env::args_os()) {
        std::process::exit(rustata_app::terminal::run(args));
    }
    rustata_app::run();
}
