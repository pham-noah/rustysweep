//! The rule table: the caches a folder layout does not reveal, named in one small TOML file that
//! is embedded in the program. A rule that names a protected folder is refused when the table is
//! read, before it can ever be shown to anyone.

use std::path::PathBuf;

use serde::Deserialize;

use crate::{Group, Roots, safety};

/// The table shipped in the program.
pub const EMBEDDED: &str = include_str!("../rules.toml");

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub group: String,
    pub title: String,
    pub path: String,
    #[serde(default = "yes")]
    pub checked: bool,
    /// Files changed more recently than this many days are left alone: a running installer, an
    /// update or an unpacked archive still needs them (Temporary files says 7).
    #[serde(default)]
    pub min_age_days: Option<u32>,
    /// Folder names inside the rule's folder that are never counted or cleaned (Temporary files
    /// leaves rustyfiles' own `rustyfiles-arsiv` alone).
    #[serde(default)]
    pub keep: Vec<String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    rule: Vec<Rule>,
}

/// Reads and checks a rule table against `roots`.
pub fn parse(text: &str, roots: &Roots) -> Result<Vec<Rule>, String> {
    let table: Table = toml::from_str(text).map_err(|e| format!("rules: {e}"))?;
    let mut seen = std::collections::HashSet::new();
    for r in &table.rule {
        if r.id.is_empty() || !r.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("rule id {:?} is not a plain name", r.id));
        }
        if !seen.insert(r.id.clone()) {
            return Err(format!("rule {} appears twice", r.id));
        }
        match Group::from_id(&r.group) {
            None | Some(Group::Recycle) => return Err(format!("rule {} names group {:?}", r.id, r.group)),
            Some(_) => {}
        }
        if r.title.trim().is_empty() {
            return Err(format!("rule {} has no title", r.id));
        }
        if r.min_age_days == Some(0) {
            return Err(format!("rule {}: min_age_days 0 would keep nothing older than now", r.id));
        }
        for k in &r.keep {
            if k.is_empty() || k.contains(['/', '\\']) {
                return Err(format!("rule {}: keep name {k:?} is not a plain folder name", r.id));
            }
        }
        let p = expand(&r.path, roots)?;
        if !p.is_absolute() {
            return Err(format!("rule {}: {} is not a full path", r.id, p.display()));
        }
        if safety::is_protected(&p, roots) {
            return Err(format!("rule {}: {} is a protected path", r.id, p.display()));
        }
        if p.file_name().is_none() {
            return Err(format!("rule {}: {} is a drive, not a folder in one", r.id, p.display()));
        }
    }
    Ok(table.rule)
}

/// The table embedded in the program, checked against `roots`.
pub fn embedded(roots: &Roots) -> Result<Vec<Rule>, String> {
    parse(EMBEDDED, roots)
}

/// Replaces `%LOCALAPPDATA%`, `%APPDATA%`, `%USERPROFILE%` and `%SYSTEMDRIVE%`. Anything else is an error.
pub fn expand(s: &str, roots: &Roots) -> Result<PathBuf, String> {
    let val = |name: &str| -> Option<PathBuf> {
        match name.to_ascii_uppercase().as_str() {
            "LOCALAPPDATA" => Some(roots.local_app_data.clone()),
            "APPDATA" => Some(roots.app_data.clone()),
            "USERPROFILE" => Some(roots.user_profile.clone()),
            "SYSTEMDRIVE" => Some(roots.system_drive.clone()),
            _ => None,
        }
        .filter(|p| !p.as_os_str().is_empty())
    };
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(j) = after.find('%') else {
            return Err(format!("rules: unclosed % in {s:?}"));
        };
        let name = &after[..j];
        let Some(v) = val(name) else {
            return Err(format!("rules: %{name}% is not a folder this program knows (in {s:?})"));
        };
        out.push_str(&v.to_string_lossy());
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    let text = if cfg!(windows) { out.replace('/', "\\") } else { out };
    Ok(PathBuf::from(text))
}
