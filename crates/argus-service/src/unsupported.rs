//! What the host sees of the privileged service where there is none: the
//! service, the administrator start and the task manager replacement are
//! Windows features. These stand-ins keep the host's types and calls and
//! report that nothing is installed or possible.
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

pub fn is_own_service(name: &str) -> bool {
    name.eq_ignore_ascii_case("ArgusPrivileged") || name.eq_ignore_ascii_case("ArgusPrivilegedDev")
}

/// Handle service/helper modes before starting the native UI: none here.
pub fn run_mode() -> Option<i32> {
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceState {
    #[default]
    NotInstalled,
    Running,
    Stopped,
    StartPending,
    StopPending,
    Broken,
    DeletePending,
    Unavailable,
}

impl ServiceState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotInstalled => "notInstalled",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::StartPending => "startPending",
            Self::StopPending => "stopPending",
            Self::Broken => "broken",
            Self::DeletePending => "deletePending",
            Self::Unavailable => "unavailable",
        }
    }
}

impl fmt::Display for ServiceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepairAction {
    Update,
    Repair,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Damage {
    Directory,
    Owner,
    Image,
    OwnerAndImage,
}

impl Damage {
    pub fn log(self) -> &'static str {
        match self {
            Self::Directory => "service folder missing",
            Self::Owner => "authorization record missing or unreadable",
            Self::Image => "registered image missing",
            Self::OwnerAndImage => "registered image and authorization record missing",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnsafeReason {
    Writable,
    Owner,
    ReparsePoint,
    Permissions,
}

/// Why a service request failed. Off Windows only "unsupported" happens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ServiceIssue {
    Unsupported,
    Text { message: String },
}

impl ServiceIssue {
    pub fn diagnostic(&self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Unsupported => "unsupported on this system".into(),
            Self::Text { .. } => "external error".into(),
        }
    }
}

pub fn issue_for_path(_code: u32, _path: Option<String>) -> ServiceIssue {
    ServiceIssue::Unsupported
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManageServiceAction {
    Install,
    Update,
    Start,
    Uninstall,
    Repair,
}

impl ManageServiceAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Start => "start",
            Self::Uninstall => "uninstall",
            Self::Repair => "repair",
        }
    }

    pub fn parse(action: &str) -> Option<Self> {
        match action {
            "install" => Some(Self::Install),
            "update" => Some(Self::Update),
            "start" => Some(Self::Start),
            "uninstall" => Some(Self::Uninstall),
            "repair" => Some(Self::Repair),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceStatus {
    pub state: ServiceState,
    pub authorized: bool,
    pub version: Option<String>,
    pub error: Option<ServiceIssue>,
    pub incompatible: bool,
    pub damage: Option<Damage>,
    pub repair: Option<RepairAction>,
}

impl ServiceStatus {
    /// The authorization record names another account: never here.
    pub fn other_owner(&self) -> bool {
        false
    }
}

pub fn status() -> Result<ServiceStatus, ServiceIssue> {
    Ok(ServiceStatus::default())
}

pub fn manage(_action: ManageServiceAction) -> Result<ServiceStatus, ServiceIssue> {
    Err(ServiceIssue::Unsupported)
}

pub fn status_issue(status: &ServiceStatus) -> Option<std::borrow::Cow<'static, str>> {
    status.error.as_ref().map(ServiceIssue::diagnostic)
}

/// The privileged operations are Windows-only; a read of handles stays local.
pub fn find_handle_lockers(_paths: Vec<String>) -> argus_core::handles::HandleReport {
    argus_core::handles::HandleReport::default()
}

pub fn disk_details(index: u32) -> argus_core::hardware::disk_details::DiskDetails {
    let _ = index;
    Default::default()
}

/// The process rules need the privileged service's account to act; nothing
/// runs them off Windows.
pub struct RuleRunner;

impl RuleRunner {
    pub fn inactive() -> Self {
        Self
    }

    pub fn spawn(_elevated: bool) -> Self {
        Self
    }

    pub fn set_rules(&self, _rules: Vec<argus_core::rules::ProcessRule>) {}

    pub fn observe(&self, _processes: &[argus_core::ProcessRow]) {}

    pub fn stats(&self) -> std::collections::HashMap<String, argus_core::rules::RuleStats> {
        Default::default()
    }
}

pub mod inspector {
    pub fn query(request: argus_core::inspector::Request) -> argus_core::inspector::Report {
        argus_core::inspector::Report {
            request,
            incomplete: true,
            ..Default::default()
        }
    }
}

pub mod driver {
    pub const SUPPORTED: bool = false;
}

pub mod admin {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "camelCase")]
    pub enum AdminError {
        Development,
        Busy,
        Outdated,
        StandardAccount,
        Fallback,
        RevokedRestartFailed,
        Service { issue: ServiceIssue },
        Text { message: String },
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    pub struct Status {
        pub supported: bool,
        pub enabled: bool,
        pub ready: bool,
        pub elevated: bool,
        pub eligible: bool,
        pub error: Option<AdminError>,
    }

    pub fn configure_support(_release: bool) {}

    pub fn run_mode(_id: &str) -> Option<i32> {
        None
    }

    pub fn is_copy(_path: &Path, _id: &str) -> bool {
        false
    }

    pub fn source(_id: &str) -> Option<PathBuf> {
        None
    }

    pub fn launcher(_id: &str) -> Option<PathBuf> {
        None
    }
}

pub use admin::AdminError;

pub mod taskmgr {
    use super::*;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum TaskmgrState {
        #[default]
        Disabled,
        Enabled,
        RecoveryNeeded,
        Conflict,
        Revoked,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum ManageTaskmgrAction {
        Enable,
        Restore,
    }

    impl ManageTaskmgrAction {
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Enable => "enable",
                Self::Restore => "restore",
            }
        }

        pub fn parse(action: &str) -> Option<Self> {
            match action {
                "enable" => Some(Self::Enable),
                "restore" => Some(Self::Restore),
                _ => None,
            }
        }
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "camelCase")]
    pub enum TaskmgrDetail {
        #[default]
        Native,
        Text {
            message: String,
        },
    }

    impl TaskmgrState {
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Disabled => "disabled",
                Self::Enabled => "enabled",
                Self::RecoveryNeeded => "recoveryNeeded",
                Self::Conflict => "conflict",
                Self::Revoked => "revoked",
            }
        }
    }

    impl fmt::Display for TaskmgrState {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.as_str())
        }
    }

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    pub struct Status {
        pub state: TaskmgrState,
        pub can_enable: bool,
        pub can_restore: bool,
        pub recovery_path: String,
        #[serde(deserialize_with = "deserialize_detail")]
        pub detail: TaskmgrDetail,
    }

    /// Older fixtures and replies give the detail as plain text.
    fn deserialize_detail<'de, D>(deserializer: D) -> Result<TaskmgrDetail, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Text(String),
            Structured(TaskmgrDetail),
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Text(message) => TaskmgrDetail::Text { message },
            Wire::Structured(detail) => detail,
        })
    }

    impl Status {
        /// For the diagnostic log.
        pub fn summary(&self) -> String {
            self.state.to_string()
        }
    }

    /// Replacing the task manager is a Windows feature.
    #[derive(Debug)]
    pub struct Error;

    impl Error {
        pub fn diagnostic(&self) -> std::borrow::Cow<'static, str> {
            "unsupported on this system".into()
        }
    }

    /// A failed enable or restore.
    #[derive(Debug)]
    pub struct Failure {
        pub error: Error,
    }

    impl Failure {
        pub fn log(&self) -> &'static str {
            "unsupported on this system"
        }
    }

    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("unsupported on this system")
        }
    }

    pub fn status() -> Result<Status, Error> {
        Ok(Status::default())
    }

    pub fn manage(_action: ManageTaskmgrAction) -> Result<Status, Failure> {
        Err(Failure { error: Error })
    }

    pub fn open_native() -> Result<(), Error> {
        Err(Error)
    }

    pub fn run_mode(_assets: Option<(&'static [u8], &'static [u8])>) -> Option<i32> {
        None
    }

    pub fn is_interface_copy(_path: &Path) -> bool {
        false
    }

    pub fn is_interface_name(_name: &str) -> bool {
        false
    }

    pub mod ready {
        /// A request of the replacement's launcher: none comes here.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Entry {
            Probe,
            Show,
            Invalid,
        }

        #[derive(Clone, Copy)]
        pub enum Progress {
            Ready,
            Commit,
        }

        pub fn queue_start(_args: &[String]) -> Option<Entry> {
            None
        }

        pub fn queue(_args: &[String]) -> bool {
            false
        }

        pub fn has_pending() -> bool {
            false
        }

        pub struct Completion;

        impl Completion {
            pub fn should_show(&self) -> bool {
                false
            }

            pub fn initial_probe(&self) -> bool {
                false
            }

            pub fn acknowledge(self) -> bool {
                false
            }
        }

        pub fn complete(_progress: fn(Progress)) -> Vec<Completion> {
            Vec::new()
        }
    }
}
