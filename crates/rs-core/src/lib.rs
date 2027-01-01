//! RustySweep's logic, with no window in it. Everything here is read-only or cleans only what it
//! was handed: a list of cache folders that `discover` found by their layout and `safety` agreed to.

pub mod autostart;
pub mod clean;
pub mod discover;
pub mod feedback;
pub mod large;
pub mod leftover;
pub mod log;
pub mod mem;
pub mod mft;
pub mod platform;
pub mod rules;
pub mod safety;
pub mod scan;
pub mod cache;
pub mod schedule;
pub mod settings;
pub mod startup;
pub mod sweep;
pub mod usn;
pub mod usage;

use std::path::PathBuf;

/// The add-on's id: its folder in rustyfiles' add-ons folder and the name of its program.
pub const ID: &str = "rustysweep";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The folders every path is read against. Tests build them from temp folders; the program reads
/// them from the environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    pub local_app_data: PathBuf,
    pub app_data: PathBuf,
    pub user_profile: PathBuf,
    pub system_drive: PathBuf,
    pub one_drive: Option<PathBuf>,
    pub drives: Vec<PathBuf>,
}

impl Roots {
    pub fn from_env() -> Self {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
        Roots {
            local_app_data: env("LOCALAPPDATA").unwrap_or_default(),
            app_data: env("APPDATA").unwrap_or_default(),
            user_profile: env("USERPROFILE").unwrap_or_default(),
            system_drive: env("SYSTEMDRIVE").unwrap_or_else(|| PathBuf::from("C:")),
            one_drive: env("OneDrive"),
            drives: platform::fixed_drives(),
        }
    }
}

/// The groups the list shows, in the order it shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Group {
    Browsers,
    Apps,
    Graphics,
    Windows,
    Dev,
    Recycle,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::Browsers, Group::Apps, Group::Graphics, Group::Windows, Group::Dev, Group::Recycle];

    pub fn id(self) -> &'static str {
        match self {
            Group::Browsers => "browsers",
            Group::Apps => "apps",
            Group::Graphics => "graphics",
            Group::Windows => "windows",
            Group::Dev => "dev",
            Group::Recycle => "recycle",
        }
    }

    pub fn from_id(s: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.id() == s)
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::Browsers => "Browsers",
            Group::Apps => "Applications",
            Group::Graphics => "Graphics",
            Group::Windows => "Windows",
            Group::Dev => "Development tools",
            Group::Recycle => "Recycle Bin",
        }
    }
}
