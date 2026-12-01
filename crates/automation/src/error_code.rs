use photocraft_engine::EngineError;
use photocraft_io::IoError;

use crate::{AutomationError, AutomationErrorCode};

impl AutomationError {
    pub(crate) fn code(&self) -> AutomationErrorCode {
        use AutomationErrorCode as Code;
        match self {
            Self::Engine(error) => error.automation_code(),
            Self::BadRequest(_) => Code::InvalidParameters,
            Self::PathNotAuthorized(_) => Code::PathNotAuthorized,
            Self::FileNotFound(_) => Code::FileNotFound,
            Self::CancelledWithPartial(_) => Code::Cancelled,
            Self::BudgetExceeded(_) | Self::Import(IoError::PsdApprovalRequired { .. } | IoError::PsdImportBudget { .. }) => Code::BudgetExceeded,
            Self::ReportedApp { code, .. } => *code,
            _ => Code::InternalError,
        }
    }

    pub(crate) fn disabled_reason(&self) -> Option<&str> {
        match self {
            Self::Engine(EngineError::Disabled(_, reason) | EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: reason })
            | Self::ReportedApp { code: AutomationErrorCode::CommandDisabled, reason: Some(reason), .. } => Some(reason),
            _ => None,
        }
    }

    /// Preserves a host capability failure across the desktop application's service boundary.
    pub fn into_engine_error(self) -> EngineError {
        match self {
            Self::Engine(error) => error,
            error => EngineError::Automation { code: error.code(), message: error.to_string() },
        }
    }
}
