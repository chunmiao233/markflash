mod cli;
mod csv;
mod docx;
mod encoding;
mod html;
mod io;
mod limits;
mod markdown;
mod model;
mod ooxml;
mod paths;
mod pptx;
mod runner;
mod xlsx;

use std::process::ExitCode;

use cli::Cli;
use model::ExitStatus;

fn main() -> ExitCode {
    let invocation = match Cli::parse_invocation() {
        Ok(invocation) => invocation,
        Err(error) => return report_fatal(error),
    };

    match runner::run(invocation) {
        Ok(status) => ExitCode::from(status.as_u8()),
        Err(error) => report_fatal(error),
    }
}

fn report_fatal(error: impl std::fmt::Display) -> ExitCode {
    eprintln!("{error}");
    ExitCode::from(ExitStatus::UsageOrFatal.as_u8())
}
