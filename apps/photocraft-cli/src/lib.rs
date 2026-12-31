//! Headless PhotoCraft command line. `run` is the whole program, so it can be
//! tested in-process as well as through the binary.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::ffi::OsString;
use std::io::Write;

use clap::CommandFactory;

mod actions;
mod args;
mod automation;
mod batch;
mod command_file;
mod document;
mod error;
mod gpu;
mod output;
mod perf_report;

pub use actions::{ActionsError, Steps, load_actions, load_actions_file, parse_actions};
use args::{Command, parse};
use automation::{commands, mcp, serve};
use batch::{batch, droplet};
use document::{convert, info, run_cmds};
pub(crate) use error::{CliError, Result};

/// The command line's clap definition, for generating shell completions and man pages
/// (`examples/man-and-completions.rs`).
pub fn command() -> clap::Command {
    args::Cli::command()
}

/// Run the CLI on its arguments (without the program name). Returns the process exit code (0 ok,
/// 1 failure, 2 usage). clap reads the arguments as they are: a path that is not valid Unicode (a
/// Latin-1 file name on Linux) is taken, and one where text is expected is a usage error (exit 2).
/// Never a panic, as `std::env::args()` aborts on one (issue #1108).
pub fn run<I, T>(args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    // nightly-v1 is a desktop-only contract. Never let GUI profile arguments fall through
    // to stable CLI/MCP directory and credential discovery.
    if args.iter().take_while(|arg| arg.as_os_str() != std::ffi::OsStr::new("--")).any(|arg| {
        let text = arg.to_string_lossy();
        text == "--launch-profile" || text == "--profile-root" || text.starts_with("--launch-profile=") || text.starts_with("--profile-root=")
    }) {
        let _ = writeln!(err, "nightly-v1 is supported only by the PhotoCraft desktop launcher protocol");
        return 2;
    }

    // Help and `--version` (`help`, `-h`, `<subcommand> --help`, `-V`) come back as errors too,
    // for `out`, exit 0: the subcommand never runs.
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(e) => {
            let to: &mut dyn Write = if e.use_stderr() { err } else { out };
            let _ = write!(to, "{}", e.render());
            return e.exit_code();
        }
    };
    let result = (|| {
        // The startup path belongs to the local caller, independent of the document roots.
        // Keep it alive until the subcommand has dropped its sessions, documents and jobs.
        let _scratch = cli
            .command
            .scratch_directory()
            .map(|dir| photocraft_engine::CliScratch::start(dir).map_err(|error| CliError::Other(format!("--scratch-dir {}: {error}", dir.display()))))
            .transpose()?;
        // Once the command is certain to start: a refusal before it leaves the process's font policy alone.
        if cli.command.no_system_fonts() {
            photocraft_text::turn_system_fonts_off();
        }
        match &cli.command {
            Command::Convert(a) => convert(a, out, err),
            Command::Info(a) => info(a, out, err),
            Command::Run(a) if a.control.is_some() => command_file::run(a, out),
            Command::Run(a) => run_cmds(a, out, err),
            Command::Batch(a) => batch(a, out, err),
            Command::Droplet(a) => droplet(a, out, err),
            Command::Commands(a) => commands(a, out),
            Command::Guide => out.write_all(include_str!("scripting_guide.md").as_bytes()).map_err(Into::into),
            Command::PerfReport(a) => perf_report::perf_report(a, out, err),
            Command::Mcp(a) => mcp(a, err),
            Command::Serve(a) => serve(a, err),
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            1
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    /// What [`crate::run`] returned and wrote.
    pub(crate) struct Invoke {
        pub(crate) code: i32,
        pub(crate) stdout: String,
        pub(crate) stderr: String,
    }

    pub(crate) fn invoke(args: &[&str]) -> Invoke {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let code = crate::run(args, &mut stdout, &mut stderr);
        Invoke { code, stdout: String::from_utf8(stdout).unwrap(), stderr: String::from_utf8(stderr).unwrap() }
    }
}

#[cfg(test)]
mod nightly_protocol_tests {
    #[test]
    fn gui_profile_protocol_is_refused_before_any_cli_command() {
        let result = super::test_support::invoke(&["--launch-profile", "nightly-v1", "--profile-root", "a-private-root", "--", "file.psd"]);
        assert_eq!(result.code, 2);
        assert!(result.stdout.is_empty());
        assert!(result.stderr.contains("desktop launcher protocol"));
    }
}
