#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod about;
mod app;
mod artwork;
mod chart;
mod configuration;
mod database;
mod diagnostics;
mod format;
mod hero_portrait;
mod heroes;
mod library;
mod logging;
mod outcome_badge;
mod performance;
mod picker;
mod reference;
mod replay;
mod scroll;
mod settings;
mod shortcuts;
mod storage;
mod table;
#[cfg(test)]
mod test_support;
mod theme;
mod toast;
mod updates;
mod window_resize;

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "Soular {}", env!("SOULAR_VERSION"));
        return;
    }
    logging::init();
    if updates::finish_install() {
        return;
    }
    #[cfg(feature = "frame-bench")]
    #[expect(
        clippy::print_stderr,
        reason = "the frame benchmark reports its failure on the terminal"
    )]
    if let Some(result) = replay::frame_bench::run_from_arguments() {
        if let Err(error) = result {
            eprintln!("The frame benchmark failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    app::run();
}
