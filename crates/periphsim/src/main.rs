// Release builds on Windows are GUI apps (no console window); CLI subcommands re-attach to the
// console they were started from.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod gui;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// Simulate serial / TCP / UDP peripherals (scales, RFID readers, scanners...) without the hardware.
#[derive(Parser)]
#[command(name = "periphsim", version, about)]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open the desktop UI (default). Files are added to the saved session.
    Gui { files: Vec<PathBuf> },
    /// Run devices headless and print their traffic; Ctrl+C to stop.
    Run {
        /// Profile or session files, or `preset:<id>`.
        #[arg(required = true)]
        files: Vec<String>,
        /// Serve the control API, e.g. 127.0.0.1:8790.
        #[arg(long)]
        api: Option<String>,
        /// Show data as hex instead of escaped text.
        #[arg(long)]
        hex: bool,
        /// Do not print traffic, only status changes and errors.
        #[arg(short, long)]
        quiet: bool,
    },
    /// Validate profiles and print one rendered frame of each.
    Check {
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// List built-in presets, or print one as a starting point: `periphsim presets scale-continuous > scale.toml`.
    Presets { id: Option<String> },
    /// List serial ports.
    Ports,
}

fn main() -> std::process::ExitCode {
    let args = Args::parse_from(std::env::args_os());
    #[cfg(windows)]
    if args.cmd.as_ref().is_some_and(|c| !matches!(c, Cmd::Gui { .. })) {
        // SAFETY: plain Win32 call; failure just means there is no parent console.
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            )
        };
    }
    let result = match args.cmd {
        None => gui::run(vec![]),
        Some(Cmd::Gui { files }) => gui::run(files),
        Some(Cmd::Run { files, api, hex, quiet }) => cli::run(files, api, hex, quiet),
        Some(Cmd::Check { files }) => cli::check(files),
        Some(Cmd::Presets { id }) => cli::presets(id),
        Some(Cmd::Ports) => cli::ports(),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
