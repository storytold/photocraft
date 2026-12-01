use photocraft_engine::EngineError;
use photocraft_io::IoError;
use serde::{Deserialize, Serialize};

use crate::AutomationError;

/// Stable categories used by MCP callers. Display text may change independently.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationErrorCode {
    UnknownCommand,
    CommandDisabled,
    NoDocument,
    InvalidParameters,
    PathNotAuthorized,
    FileNotFound,
    Cancelled,
    BudgetExceeded,
    InternalError,
}

impl AutomationError {
    pub(crate) fn code(&self) -> AutomationErrorCode {
        use AutomationErrorCode as Code;
        match self {
            Self::Engine(EngineError::UnknownCommand(_)) => Code::UnknownCommand,
            Self::Engine(EngineError::Disabled(..)) => Code::CommandDisabled,
            Self::Engine(EngineError::NoDocument) => Code::NoDocument,
            Self::BadRequest(_) | Self::Engine(EngineError::BadParams { .. }) => Code::InvalidParameters,
            Self::Engine(EngineError::Cancelled) => Code::Cancelled,
            Self::Engine(EngineError::BatchLimit(_) | EngineError::PsdApprovalRequired { .. } | EngineError::PsdHardBudget { .. })
            | Self::Import(IoError::PsdApprovalRequired { .. } | IoError::PsdImportBudget { .. }) => Code::BudgetExceeded,
            Self::ReportedApp { code, .. } => *code,
            _ => Code::InternalError,
        }
    }

    pub(crate) fn disabled_reason(&self) -> Option<&str> {
        match self {
            Self::Engine(EngineError::Disabled(_, reason)) | Self::ReportedApp { code: AutomationErrorCode::CommandDisabled, reason: Some(reason), .. } => {
                Some(reason)
            }
            _ => None,
        }
    }
}
