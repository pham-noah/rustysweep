//! Bug reports and feedback: one plain block of facts about the machine and the program (nothing
//! about the person's files) plus the GitHub issue links the Settings buttons open. The program
//! sends nothing by itself; the report is copied to the clipboard and the issue page opens in the
//! browser, where the person can read and edit it before posting.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use crate::settings::Settings;

/// Where a new issue is started on GitHub, without a template.
pub const ISSUE_NEW: &str = "https://github.com/pham-noah/rustysweep/issues/new";

/// Label for a bug report issue.
pub const BUG_LABEL: &str = "bug";

/// Label for general feedback.
pub const FEEDBACK_LABEL: &str = "feedback";

/// Shells and browsers cut long command lines; the issue link stays well under 2,000 characters.
const MAX_URL: usize = 1800;

/// Percent-encodes one query value: RFC 3986 unreserved characters stay, everything else is
/// `%XX` over its UTF-8 bytes; a space is `%20`.
pub fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The last `max_lines` non-empty lines of `text`, in order, with the profile folder replaced by
/// `%USERPROFILE%` when `home` is known.
pub fn tail(text: &str, max_lines: usize, home: Option<&str>) -> String {
    let clean = redact(text, home);
    let lines: Vec<&str> = clean.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

/// Replaces the account's folder in any path with `%USERPROFILE%`.
fn redact(text: &str, home: Option<&str>) -> String {
    match home.map(str::trim).filter(|h| h.len() > 2) {
        None => text.to_string(),
        Some(h) => {
            let with_fwd = h.replace('\\', "/");
            text.replace(h, "%USERPROFILE%").replace(&with_fwd, "%USERPROFILE%")
        }
    }
}

/// Reads the end of a log file (at most the last 64 KiB) and keeps its last `max_lines` lines,
/// with the profile folder cut out. A missing or unreadable file is just an empty string.
pub fn log_tail(path: &Path, max_lines: usize, home: Option<&str>) -> String {
    const READ_BACK: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > READ_BACK && f.seek(SeekFrom::Start(len - READ_BACK)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    tail(&String::from_utf8_lossy(&buf), max_lines, home)
}

/// The diagnostics block a report carries: version, Windows build, the settings that change what
/// the program does, and the ends of the two logs. No cache names, no file names, no user name.
pub fn diagnostics(
    version: &str,
    windows_build: u32,
    settings: &Settings,
    scheduled: bool,
    clean_log: &str,
    ui_log: &str,
    home: Option<&str>,
) -> String {
    let on_off = |v: bool| if v { "on" } else { "off" };
    let build = if windows_build == 0 { "unknown".to_string() } else { windows_build.to_string() };
    let mut out = String::new();
    out.push_str(&format!("RustySweep {version} ({})\n", crate::ID));
    out.push_str(&format!("Windows build: {build}\n"));
    out.push_str(&format!("Start with Windows: {}\n", on_off(settings.autostart)));
    out.push_str(&format!(
        "Weekly clean: {} (day {} at {:02}:00)\n",
        on_off(scheduled),
        settings.schedule_day.unwrap_or(7).clamp(1, 7),
        settings.schedule_hour.unwrap_or(12).min(23)
    ));
    out.push_str(&format!("Update check: {}\n", on_off(settings.update_check)));
    out.push_str(&format!("Faster Disk scans (administrator): {}\n", on_off(settings.disk_admin)));
    out.push_str(&format!("Fast Usage scan (administrator): {}\n", on_off(settings.admin_scan)));
    out.push_str(&format!("Visual effects: {}\n", if settings.reduced { "off" } else { "full" }));
    out.push_str(&format!("Theme: {}\n", settings.theme.as_deref().unwrap_or("follows rustyfiles")));
    out.push_str(&format!("Language: {}\n", settings.language.as_deref().unwrap_or("follows rustyfiles")));
    out.push_str(&format!("Caches set to never clean: {}\n", settings.excluded.len()));
    out.push_str(&format!("Weekly clean summary: {}\n", on_off(settings.notify)));
    let clean = tail(clean_log, 30, home);
    out.push_str("--- clean.log (last lines) ---\n");
    if clean.is_empty() {
        out.push_str("(empty)\n");
    } else {
        out.push_str(&clean);
        out.push('\n');
    }
    let ui = tail(ui_log, 20, home);
    out.push_str("--- ui.log (last lines) ---\n");
    if ui.is_empty() {
        out.push_str("(empty)\n");
    } else {
        out.push_str(&ui);
        out.push('\n');
    }
    out
}

/// A GitHub new-issue link with the label, title and body filled in. The body is shortened at a
/// line boundary when the link would be too long to open; the full text is on the clipboard.
pub fn issue_url(label: &str, title: &str, body: &str) -> String {
    let base = format!("{ISSUE_NEW}?labels={}&title={}", encode_query(label), encode_query(title));
    if base.len() >= MAX_URL {
        return ISSUE_NEW.to_string();
    }
    let mut end = body.len();
    loop {
        let candidate = if end == body.len() {
            format!("{base}&body={}", encode_query(body))
        } else {
            let mut cut = end.min(body.len());
            while cut > 0 && !body.is_char_boundary(cut) {
                cut -= 1;
            }
            format!("{base}&body={}", encode_query(&body[..cut]))
        };
        if candidate.len() <= MAX_URL || end == 0 {
            return candidate;
        }
        // drop roughly the last tenth of the body, keeping the cut on a character boundary
        end = end.saturating_sub(120);
        while end > 0 && !body.is_char_boundary(end) {
            end -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_value_has_no_spaces_or_breaks_left() {
        assert_eq!(encode_query("Bug report & details"), "Bug%20report%20%26%20details");
        assert_eq!(encode_query("a/b?c=d"), "a%2Fb%3Fc%3Dd");
        assert_eq!(encode_query("Türkçe"), "T%C3%BCrk%C3%A7e");
    }

    #[test]
    fn a_log_tail_keeps_the_last_lines_and_takes_the_user_name_out() {
        let text = "line one C:\\Users\\Noah\\x\n\nline two C:/Users/Noah/y\nline three\nline four\n";
        let got = tail(text, 2, Some("C:\\Users\\Noah"));
        assert_eq!(got, "line three\nline four");
        let redacted = tail(text, 4, Some("C:\\Users\\Noah"));
        assert!(!redacted.contains("Noah"), "{redacted}");
        assert!(redacted.contains("%USERPROFILE%\\x"), "{redacted}");
        assert!(redacted.contains("%USERPROFILE%/y"), "{redacted}");
    }

    #[test]
    fn the_diagnostics_block_names_the_version_settings_and_logs_without_the_home_folder() {
        let mut s = Settings {
            autostart: true,
            disk_admin: true,
            theme: Some("dark".into()),
            language: Some("tr".into()),
            ..Settings::default()
        };
        s.excluded.insert("rule:temp".into());
        let block = diagnostics(
            "0.1.6",
            26100,
            &s,
            true,
            "note at C:\\Users\\Noah\\AppData\\Local\\rustysweep\\clean.log\nfreed 5 bytes",
            "glass state -> Running",
            Some("C:\\Users\\Noah"),
        );
        assert!(block.contains("RustySweep 0.1.6"));
        assert!(block.contains("Windows build: 26100"));
        assert!(block.contains("Start with Windows: on"));
        assert!(block.contains("Weekly clean: on (day 7 at 12:00)"));
        assert!(block.contains("Faster Disk scans (administrator): on"));
        assert!(block.contains("Caches set to never clean: 1"));
        assert!(block.contains("Theme: dark"));
        assert!(block.contains("Language: tr"));
        assert!(block.contains("%USERPROFILE%"));
        assert!(!block.contains("Noah"));
        assert!(block.contains("--- clean.log (last lines) ---"));
        assert!(block.contains("freed 5 bytes"));
        assert!(block.contains("--- ui.log (last lines) ---"));
        assert!(block.contains("glass state -> Running"));

        let empty = diagnostics("0.1.6", 0, &Settings::default(), false, "", "", None);
        assert!(empty.contains("Windows build: unknown"));
        assert!(empty.contains("Weekly clean: off"));
        assert!(empty.contains("(empty)"));
    }

    #[test]
    fn a_long_report_still_gives_a_link_short_enough_to_open() {
        let body = "Step one happened.\n".repeat(500);
        let url = issue_url(BUG_LABEL, "RustySweep bug report", &body);
        assert!(url.len() <= MAX_URL, "{}", url.len());
        assert!(url.starts_with("https://github.com/pham-noah/rustysweep/issues/new?labels=bug&title="));
        assert!(!url.contains(' '));
        assert!(!url.contains('\n'));
        let short = issue_url(FEEDBACK_LABEL, "Feedback", "Nice app");
        assert!(short.contains("labels=feedback"));
        assert!(short.ends_with("body=Nice%20app"));
    }
}
