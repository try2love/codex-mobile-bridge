#[path = "../ios_tests/mod.rs"]
mod ios_tests;

fn main() -> std::process::ExitCode {
    ios_tests::main("notification-routing")
}
