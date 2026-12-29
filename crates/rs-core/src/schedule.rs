//! The weekly clean, kept in Windows Task Scheduler as one per-user task that runs
//! `rustysweep.exe --clean` every Sunday at noon. Nothing is registered until the person turns
//! it on in the window, it needs no administrator, and `--uninstall` removes it.

use std::path::Path;
use std::process::Command;

/// Task Scheduler name of the weekly clean.
pub const TASK: &str = "RustySweep";

/// The arguments that register the weekly clean of `exe`.
pub fn create_args(task: &str, exe: &Path, day: u8, hour: u8) -> Vec<String> {
    let days = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
    let day = days[usize::from(day.clamp(1, 7) - 1)];
    let hour = hour.min(23);
    vec![
        "/Create".into(),
        "/F".into(),
        "/SC".into(),
        "WEEKLY".into(),
        "/D".into(),
        day.into(),
        "/ST".into(),
        format!("{hour:02}:00"),
        "/TN".into(),
        task.into(),
        "/TR".into(),
        format!("\"{}\" --clean", exe.display()),
    ]
}

pub fn delete_args(task: &str) -> Vec<String> {
    vec!["/Delete".into(), "/TN".into(), task.into(), "/F".into()]
}

pub fn query_args(task: &str) -> Vec<String> {
    vec!["/Query".into(), "/TN".into(), task.into()]
}

/// The user-facing line when `schtasks` refuses; plain words, the exit code kept for a bug report.
fn refusal(action: &str, status: &std::process::ExitStatus) -> String {
    format!("Windows Task Scheduler did not {action} (exit {}).", status.code().unwrap_or(-1))
}

/// Whether the weekly clean task exists.
pub fn installed() -> bool {
    run(&query_args(TASK)).is_some_and(|s| s.success())
}

/// Registers the weekly task for `exe` as the current user. No password and no administrator.
pub fn enable(exe: &Path) -> Result<(), String> {
    enable_at(exe, 7, 12)
}

/// Registers the weekly task at the given day (1 Mon .. 7 Sun) and hour (0..23).
pub fn enable_at(exe: &Path, day: u8, hour: u8) -> Result<(), String> {
    match run(&create_args(TASK, exe, day, hour)) {
        Some(s) if s.success() => Ok(()),
        Some(s) => Err(refusal("add the weekly clean", &s)),
        None => Err("Windows Task Scheduler could not be started.".into()),
    }
}

/// Removes the weekly task; a task that is not there counts as removed.
pub fn disable() -> Result<(), String> {
    match run(&delete_args(TASK)) {
        Some(s) if s.success() => Ok(()),
        Some(_) if !installed() => Ok(()),
        Some(s) => Err(refusal("remove the weekly clean", &s)),
        None => Err("Windows Task Scheduler could not be started.".into()),
    }
}

/// Points the weekly task at `exe` again when the program has moved: RustyFiles unpacks every
/// add-on version in its own folder, so an update leaves the task naming the old copy. Does
/// nothing when no task is registered. `true` when the task was rewritten.
pub fn refresh(exe: &Path) -> Result<bool, String> {
    refresh_at(exe, 7, 12)
}

/// Re-points the task at `exe` and the chosen day and hour.
pub fn refresh_at(exe: &Path, day: u8, hour: u8) -> Result<bool, String> {
    if !installed() {
        return Ok(false);
    }
    enable_at(exe, day, hour)?;
    Ok(true)
}

#[cfg(windows)]
fn run(args: &[String]) -> Option<std::process::ExitStatus> {
    use std::os::windows::process::CommandExt as _;
    // CREATE_NO_WINDOW: the switch in the window must not flash a console for a moment.
    Command::new("schtasks.exe").args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(0x0800_0000).status().ok()
}

#[cfg(not(windows))]
fn run(_args: &[String]) -> Option<std::process::ExitStatus> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_runs_the_exe_with_the_clean_flag_every_sunday() {
        let args = create_args(TASK, Path::new(r"C:\Users\Noah\AppData\Local\Programs\RustySweep\rustysweep.exe"), 7, 12);
        assert!(args.contains(&"/Create".to_string()));
        assert!(args.windows(2).any(|w| w == ["/SC", "WEEKLY"]), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["/D", "SUN"]), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["/TN", "RustySweep"]), "{args:?}");
        assert_eq!(
            args.last().map(String::as_str),
            Some(r#""C:\Users\Noah\AppData\Local\Programs\RustySweep\rustysweep.exe" --clean"#),
            "the exe path is quoted so a space in it does not split the command"
        );
        assert_eq!(query_args(TASK), vec!["/Query", "/TN", "RustySweep"]);
        assert_eq!(delete_args(TASK), vec!["/Delete", "/TN", "RustySweep", "/F"]);
    }

    /// With no task registered there is nothing to re-point; this only queries Task Scheduler.
    #[test]
    fn refresh_without_a_task_changes_nothing() {
        if installed() {
            return;
        }
        assert_eq!(refresh(Path::new(r"C:\somewhere\rustysweep.exe")), Ok(false));
    }
}
