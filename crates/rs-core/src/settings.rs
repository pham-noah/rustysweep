//! What RustySweep remembers between runs: the caches the person asked never to clean. One small
//! JSON file in `%APPDATA%\rustysweep`, read and written in one place; a file that is missing or
//! unreadable is simply no exclusions, so it can never stop a scan.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::scan::Found;

/// The remembered choices. Today that is the set of item ids set to "never clean this".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Item ids left out of every clean (`rule:temp`, `chromium:...`, `recycle:c:` ...).
    pub excluded: BTreeSet<String>,
    /// An accent colour picked in the window (`#RRGGBB`); None follows rustyfiles' look.
    pub accent: Option<String>,
    /// Use the administrator fast scan for Usage when Windows grants it. Off unless picked.
    pub admin_scan: bool,
    /// Use the administrator fast scan for the Disk caches too: their sizes come from the file
    /// table instead of a walk when Windows grants it. Off unless picked.
    pub disk_admin: bool,
    /// Plain look: no glows, shadows or motion, for machines short on memory. Off unless picked.
    pub reduced: bool,
    /// Window look picked here: None follows rustyfiles' look file; else dark, light or hyperglass.
    pub theme: Option<String>,
    /// Language picked here: None follows rustyfiles' look file.
    pub language: Option<String>,
    /// Start RustySweep with Windows (HKCU Run entry).
    pub autostart: bool,
    /// Show a summary box when the weekly clean finishes.
    pub notify: bool,
    /// Animations: None/full, balanced (motion, no shadows) or off.
    pub anim: Option<String>,
    /// Day of the weekly clean: 1 Monday .. 7 Sunday (None = 7).
    pub schedule_day: Option<u8>,
    /// Hour of the weekly clean, 0..23 (None = 12).
    pub schedule_hour: Option<u8>,
    /// Check GitHub for a newer release when the window opens.
    pub update_check: bool,
    /// Version this profile last opened; a change shows the update log once.
    pub last_version: Option<String>,
    /// Folder names typed into the Usage filter box before, newest first: shown beside the box
    /// so a search that worked before is one click away.
    pub recent_filters: Vec<String>,
}

impl Settings {
    /// Reads the file at `path`. Anything wrong with it (missing, unreadable, not ours) means no
    /// exclusions; the next save writes a clean file.
    pub fn load(path: &Path) -> Settings {
        fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Settings>(&t).ok()).unwrap_or_default()
    }

    /// Writes the file through a temp file beside it, so a crash mid-write leaves the old file
    /// whole instead of half of one.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        text.push('\n');
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }

    pub fn is_excluded(&self, id: &str) -> bool {
        self.excluded.contains(id)
    }

    /// Sets whether `id` is never cleaned. Returns whether the set changed.
    pub fn set_excluded(&mut self, id: &str, on: bool) -> bool {
        if on { self.excluded.insert(id.to_string()) } else { self.excluded.remove(id) }
    }

    /// Remembers a folder filter the person typed, newest first, at most three, no duplicates
    /// apart from case. Blank text is ignored; returns whether the list changed.
    pub fn remember_filter(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        if self.recent_filters.first().is_some_and(|f| f.eq_ignore_ascii_case(text)) {
            return false;
        }
        self.recent_filters.retain(|f| !f.eq_ignore_ascii_case(text));
        self.recent_filters.insert(0, text.to_string());
        self.recent_filters.truncate(3);
        true
    }
}

/// The items a clean may touch: ticked, not running, and not set to never clean. The window's
/// selection and the "Recommended" total both go through this, so an excluded cache is never
/// counted and never handed to `clean()`.
pub fn cleanable(founds: &[Found], ticked: &HashSet<String>, settings: &Settings) -> Vec<Found> {
    founds
        .iter()
        .filter(|f| f.running.is_none() && ticked.contains(&f.item.id) && !settings.is_excluded(&f.item.id))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_filters_keep_the_last_three_newest_first_and_ignore_case_and_blanks() {
        let mut s = Settings::default();
        assert!(!s.remember_filter("   "));
        assert!(s.remember_filter(" cache "));
        assert!(s.remember_filter("Temp"));
        assert!(!s.remember_filter("TEMP"), "same word in other case changes nothing");
        assert!(s.remember_filter("logs"));
        assert!(s.remember_filter("Steam"));
        assert_eq!(s.recent_filters, vec!["Steam".to_string(), "logs".to_string(), "Temp".to_string()]);
        // saved with the rest of the settings and read back whole
        let path = std::env::temp_dir().join(format!("rustysweep-settings-{}.json", std::process::id()));
        s.save(&path).unwrap();
        let back = Settings::load(&path);
        assert_eq!(back.recent_filters, s.recent_filters);
        let _ = std::fs::remove_file(&path);
    }
}
