use photocraft_engine::EngineError;
use photocraft_engine::error::AutomationMemoryError;
use photocraft_io::IoError;

use crate::{AutomationError, AutomationErrorCode};

impl AutomationError {
    pub(crate) fn code(&self) -> AutomationErrorCode {
        use AutomationErrorCode as Code;
        match self {
            Self::Engine(error) => error.automation_code(),
            Self::BadRequest(_) => Code::InvalidParameters,
            Self::PathNotAuthorized(_) | Self::PathNotAuthorizedWithPartial { .. } => Code::PathNotAuthorized,
            Self::FileNotFound(_) => Code::FileNotFound,
            Self::CancelledWithPartial(_) => Code::Cancelled,
            Self::Import(IoError::Unsupported(_) | IoError::UnknownFormat(_)) => Code::InvalidParameters,
            Self::BudgetExceeded(_)
            | Self::Import(IoError::PsdApprovalRequired { .. } | IoError::PsdImportBudget { .. } | IoError::OutOfMemory(_) | IoError::OverLimit(_)) => {
                Code::BudgetExceeded
            }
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
            error => match error.memory_details() {
                Some(memory) => EngineError::AutomationMemory { message: error.to_string(), memory },
                None => EngineError::Automation { code: error.code(), message: error.to_string() },
            },
        }
    }

    pub(crate) fn memory_details(&self) -> Option<AutomationMemoryError> {
        match self {
            Self::Engine(error) => error.automation_memory(),
            Self::Import(IoError::PsdApprovalRequired { required, soft_limit, hard_limit, available_ram }) => {
                Some(AutomationMemoryError { required: *required, soft_limit: Some(*soft_limit), hard_limit: *hard_limit, available_ram: *available_ram })
            }
            Self::Import(IoError::PsdImportBudget { required, limit, free_memory }) => {
                Some(AutomationMemoryError { required: *required, soft_limit: None, hard_limit: *limit, available_ram: *free_memory })
            }
            Self::ReportedApp { memory, .. } => memory.as_deref().copied(),
            _ => None,
        }
    }
}
