use std::path::{Path, PathBuf};

use photocraft_automation::AutomationError;

use crate::actions::ActionsError;

/// Why a subcommand failed: printed as `error: {e}`, exit 1.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CliError {
    #[error(transparent)]
    Automation(#[from] AutomationError),
    #[error(transparent)]
    Engine(#[from] photocraft_engine::EngineError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Actions(#[from] ActionsError),
    #[error("{}: {source}", path.display())]
    ReadDir { path: PathBuf, source: std::io::Error },
    /// A `--commands` file starts a `run` that has no <FILE> or --new with something other than a merge.
    #[error(transparent)]
    RunSource(#[from] crate::args::RunSourceRequired),
    #[error("--params must follow a --cmd")]
    ParamsBeforeCmd,
    /// A `--cmd` value that carries its parameters (#8673); both parts are shortened already.
    #[error("--cmd takes only a command id; pass the parameters with --params: --cmd {id} --params '{params}'")]
    InlineParams { id: String, params: String },
    #[error("--new: {0}")]
    New(#[source] AutomationError),
    #[error("`{id}`: {source}")]
    Command { id: String, source: AutomationError },
    /// A step inside an action the command played failed ([`photocraft_engine::actions_cmds::nested_failure`]).
    #[error("`{id}`: {message}")]
    NestedFailure { id: String, message: String },
    #[error("{} is the input file, so the result would replace the original: choose another output, or pass --in-place to overwrite it", .0.display())]
    OutIsInput(PathBuf),
    /// `run --preview`: nothing allows it to be an input file.
    #[error("--preview {} is an input file, which a preview never replaces: choose another file", .0.display())]
    PreviewIsInput(PathBuf),
    /// Two of `run`'s `--out` and `--preview` name one file.
    #[error("{} is named as an output more than once: each --out and the --preview needs a file of its own", .0.display())]
    OutputTwice(PathBuf),
    /// One of `run`'s several `--out` files, which the error then names. The path is boxed to keep this no larger
    /// than [`Self::Command`].
    #[error("--out {}: {source}", path.display())]
    Output { path: Box<Path>, source: AutomationError },
    #[error("--preview {}: {source}", path.display())]
    Preview { path: Box<Path>, source: AutomationError },
    #[error("--out {} is the --in folder, so the results would replace the originals: choose another --out folder, or pass --in-place to overwrite them", .0.display())]
    OutIsIn(PathBuf),
    #[error("--naming: {0}")]
    Naming(String),
    #[error("{0}")]
    BatchOption(String),
    /// A path the engine command takes as JSON text: the command line took it as a native path.
    #[error("{what} must be valid UTF-8: {path:?}")]
    PathNotUtf8 { what: &'static str, path: PathBuf },
    #[error("{0} file(s) failed")]
    FilesFailed(usize),
    #[error("invalid value '{0}' for 'PHOTOCRAFT_GPU': expected '1' or '0'")]
    GpuEnvironment(String),
    #[error("{0}")]
    Other(String),
}

pub(crate) type Result<T = (), E = CliError> = std::result::Result<T, E>;
