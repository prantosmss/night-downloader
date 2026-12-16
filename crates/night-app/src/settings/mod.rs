//! Option schema and saved settings.
//!
//! The schema drives the generated settings screen. Every visible option has a
//! friendly label and one plain sentence; the raw option names only appear in
//! the advanced area, which the user has to turn on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tracing::warn;

mod categories;
pub use categories::CATEGORY_NAMES;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OptionKind {
    Bool,
    Int,
    Enum,
    Size,
    Path,
    List,
    Url,
    Text,
    /// One friendly choice that writes several underlying options.
    ChoiceMap,
    /// One number written to several underlying options.
    SharedInt,
    /// A switch plus a number; off writes zero.
    ZeroToggle,
}

/// Who may see a row, and whether its wording may use technical terms.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OptionMode {
    #[default]
    General,
    Advanced,
}

/// When a change takes effect.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Applies immediately while running.
    Instant,
    /// Set per download (global default plus per-download override).
    EachDownload,
    /// Needs the app to restart the background component.
    AfterRestart,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
    /// Underlying option values written by this choice.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// Hidden until the user turns on unsafe options.
    #[serde(default, rename = "unsafe")]
    pub unsafe_choice: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OptionDef {
    /// Internal name. Only shown in the Advanced area.
    pub name: String,
    /// Friendly label shown to users.
    pub label: String,
    /// One plain sentence.
    pub description: String,
    #[serde(rename = "type")]
    pub kind: OptionKind,
    pub default: String,
    /// Friendly group name.
    pub category: String,
    pub scope: Scope,
    /// General rows never show technical words. Advanced rows may.
    #[serde(default)]
    pub mode: OptionMode,
    /// The technical option name shown as a caption in Advanced mode.
    #[serde(default)]
    pub technical: Option<String>,
    /// Inline unit for a number, such as "s", "%" or "KB/s".
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    #[serde(default)]
    pub step: Option<i64>,
    /// Text shown instead of zero when zero means "off" or "no limit".
    #[serde(default)]
    pub zero_label: Option<String>,
    /// Underlying options for a composite row.
    #[serde(default)]
    pub options: Vec<String>,
    /// Underlying switch for a shared number, or the value written when a
    /// zero-toggle row is switched on.
    #[serde(default)]
    pub adjust: Option<String>,
    #[serde(default)]
    pub adjust_label: Option<String>,
    #[serde(default)]
    pub on_value: Option<String>,
    #[serde(default)]
    pub choices: Vec<Choice>,
    /// "caution" marks an option that can overwrite files or weaken safety.
    #[serde(default)]
    pub risk: Option<String>,
    /// One plain sentence shown when the option is risky.
    #[serde(default)]
    pub warning: String,
}

impl OptionDef {
    pub fn is_advanced(&self) -> bool {
        self.mode == OptionMode::Advanced
    }

    pub fn is_composite(&self) -> bool {
        matches!(
            self.kind,
            OptionKind::ChoiceMap | OptionKind::SharedInt | OptionKind::ZeroToggle
        )
    }
}

pub fn load_embedded() -> Result<Vec<OptionDef>> {
    let raw = include_str!("../../../../data/aria2-options.json");
    Ok(serde_json::from_str(raw)?)
}

/// Find one schema entry by its internal name.
pub fn find<'a>(schema: &'a [OptionDef], name: &str) -> Option<&'a OptionDef> {
    schema.iter().find(|option| option.name == name)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    pub folder: PathBuf,
}

/// Settings that belong to the app rather than to the download component.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Turn every animation off, including system-driven ones.
    pub reduce_motion: bool,
    /// Show raw option names in the settings screen.
    pub show_advanced: bool,
    /// Briefly show a Saved confirmation after a change is stored.
    pub show_saved: bool,
    /// Reveal options that can make a large download reserve its whole size.
    pub show_unsafe: bool,
    /// Folder paths per category.
    pub categories: Vec<Category>,
    /// Bytes kept free on the Windows drive before downloads stop.
    pub keep_free_system: u64,
    /// Bytes kept free on every other drive before downloads stop.
    pub keep_free_other: u64,
    /// Room that must come back before a stopped download may resume.
    pub resume_buffer: u64,
    /// Where unfinished files are written. Empty uses a hidden `unfinished`
    /// folder beside the finished file, which keeps finishing an instant
    /// rename on the same drive.
    pub partial_folder: PathBuf,
    /// Ask before a link captured in the browser starts.
    pub show_add_window: bool,
    /// Open a small progress window for each new download.
    pub show_progress_window: bool,
    /// Open a window with Open and Open folder when a file finishes.
    pub show_done_window: bool,
    /// Look for a newer version when the app starts. The prompt is always the
    /// user's choice; nothing installs without it.
    pub check_for_updates: bool,
    /// The one-time browser add-on offer was answered or dismissed. It never
    /// appears again after this is set.
    pub browser_prompt_seen: bool,
    /// Only values that differ from the schema default.
    pub values: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            reduce_motion: false,
            show_advanced: false,
            show_saved: true,
            show_unsafe: false,
            categories: default_categories(&crate::platform::default_download_dir()),
            keep_free_system: crate::disk::DEFAULT_SYSTEM_FLOOR,
            keep_free_other: crate::disk::DEFAULT_OTHER_FLOOR,
            resume_buffer: crate::disk::DEFAULT_RESUME_BUFFER,
            partial_folder: PathBuf::new(),
            show_add_window: true,
            show_progress_window: true,
            show_done_window: true,
            check_for_updates: true,
            browser_prompt_seen: false,
            values: BTreeMap::new(),
        }
    }
}

pub fn default_categories(base: &Path) -> Vec<Category> {
    CATEGORY_NAMES
        .iter()
        .map(|name| Category {
            name: (*name).to_owned(),
            // Other stays in the main folder so plain downloads keep the
            // familiar location; the rest get their own folder.
            folder: if *name == "Other" {
                base.to_path_buf()
            } else {
                base.join(name)
            },
        })
        .collect()
}

impl Settings {
    pub fn load(path: &Path, schema: &[OptionDef]) -> Self {
        let mut settings = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                warn!(%error, "saved settings could not be read; using defaults");
                Self::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                warn!(%error, "saved settings could not be opened; using defaults");
                Self::default()
            }
        };
        settings.normalize(schema);
        settings
    }

    /// Save atomically enough for a small user file: write next to the target
    /// and replace it in one step.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text)?;
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        std::fs::rename(temporary, path)?;
        Ok(())
    }

    /// Drop unknown names and invalid values, and make sure every category is
    /// present exactly once.
    pub fn normalize(&mut self, schema: &[OptionDef]) {
        self.values.retain(|name, _| find(schema, name).is_some());
        for (name, value) in std::mem::take(&mut self.values) {
            if let Some(def) = find(schema, &name) {
                if def.kind == OptionKind::Enum
                    && !def.choices.iter().any(|choice| choice.value == value)
                {
                    continue;
                }
                self.values.insert(name, value);
            }
        }

        if self.categories.is_empty() {
            self.categories = default_categories(&crate::platform::default_download_dir());
        }
        let base = crate::platform::default_download_dir();
        for name in CATEGORY_NAMES {
            if !self.categories.iter().any(|category| category.name == name) {
                let folder = if name == "Other" {
                    base.clone()
                } else {
                    base.join(name)
                };
                self.categories.push(Category {
                    name: name.to_owned(),
                    folder,
                });
            }
        }
        self.categories
            .retain(|category| !category.name.trim().is_empty());
        let mut seen = Vec::new();
        self.categories.retain(|category| {
            if seen.contains(&category.name) {
                false
            } else {
                seen.push(category.name.clone());
                true
            }
        });
        // Canonical order first; custom categories keep their relative order
        // after the built-ins (a stable sort keeps ties in place).
        self.categories.sort_by_key(|category| {
            CATEGORY_NAMES
                .iter()
                .position(|name| *name == category.name)
                .unwrap_or(CATEGORY_NAMES.len())
        });

        // The unsafe switch must gate the whole-file reservation even when an
        // old or hand-edited settings file disagrees.
        if !self.show_unsafe {
            self.set_show_unsafe(false, schema);
        }
    }

    /// Turn the unsafe area on or off. Turning it off also replaces an active
    /// whole-file reservation, so the hidden choice cannot stay in effect.
    pub fn set_show_unsafe(&mut self, show: bool, schema: &[OptionDef]) {
        self.show_unsafe = show;
        if show {
            return;
        }
        if let Some(def) = find(schema, "file-allocation") {
            if self.value(def) == crate::allocation::MODE_RESERVE_FULL {
                self.set_value(def, crate::allocation::MODE_NONE);
            }
        }
    }

    pub fn value<'a>(&'a self, def: &'a OptionDef) -> &'a str {
        self.values
            .get(&def.name)
            .map(String::as_str)
            .unwrap_or(&def.default)
    }

    /// Store a value. The default is removed so "Changed" and the saved file
    /// only contain real changes.
    pub fn set_value(&mut self, def: &OptionDef, value: impl Into<String>) {
        let value = value.into();
        if value == def.default {
            self.values.remove(&def.name);
        } else {
            self.values.insert(def.name.clone(), value);
        }
    }

    pub fn reset(&mut self, def: &OptionDef) {
        self.values.remove(&def.name);
    }

    pub fn is_changed(&self, def: &OptionDef) -> bool {
        self.values.contains_key(&def.name)
    }

    pub fn category(&self, name: &str) -> Option<&Category> {
        self.categories
            .iter()
            .find(|category| category.name == name)
    }

    pub fn set_category_folder(&mut self, name: &str, folder: PathBuf) {
        if let Some(category) = self
            .categories
            .iter_mut()
            .find(|category| category.name == name)
        {
            category.folder = folder;
        }
    }

    pub fn folder_for(&self, name: &str) -> PathBuf {
        self.category(name)
            .map(|category| category.folder.clone())
            .unwrap_or_else(crate::platform::default_download_dir)
    }

    /// Pick a category from the file extension. A category the user removed
    /// falls back to Other rather than a folder that no longer exists.
    pub fn category_for_filename(&self, filename: &str) -> &str {
        let found = categories::detect(filename);
        if self.category(found).is_some() {
            found
        } else {
            "Other"
        }
    }

    /// Options that can be changed while the app is running.
    pub fn instant_options(&self, schema: &[OptionDef]) -> Vec<(String, String)> {
        schema
            .iter()
            .filter(|def| {
                def.scope == Scope::Instant && !def.is_composite() && is_safe_option_name(&def.name)
            })
            .map(|def| (def.name.clone(), self.value(def).to_owned()))
            .collect()
    }

    /// Defaults used for every new download.  File allocation is handled by
    /// the guarded per-download policy, never as an unguarded saved value.
    pub fn each_download_options(&self, schema: &[OptionDef]) -> Vec<(String, String)> {
        schema
            .iter()
            .filter(|def| {
                def.scope == Scope::EachDownload
                    && !def.is_composite()
                    && def.name != "file-allocation"
            })
            .map(|def| (def.name.clone(), self.value(def).to_owned()))
            .collect()
    }

    /// Where bytes for a download that finishes in `finished` are written.
    /// With no separate folder configured this is a hidden folder beside the
    /// finished file, on the same drive, so finishing is a rename.
    pub fn staging_folder(&self, finished: &Path) -> PathBuf {
        if self.partial_folder.as_os_str().is_empty() {
            finished.join(crate::allocation::UNFINISHED_FOLDER)
        } else {
            self.partial_folder.clone()
        }
    }

    /// Start-up options that the user actually changed. Passing only changes
    /// keeps the command line short and avoids clashing with the app's own
    /// defaults.
    pub fn restart_options(&self, schema: &[OptionDef]) -> Vec<(String, String)> {
        schema
            .iter()
            .filter(|def| {
                def.scope == Scope::AfterRestart && !def.is_composite() && self.is_changed(def)
            })
            .map(|def| (def.name.clone(), self.value(def).to_owned()))
            .collect()
    }

    pub fn restart_needed(
        &self,
        schema: &[OptionDef],
        at_start: &BTreeMap<String, String>,
    ) -> bool {
        schema.iter().any(|def| {
            def.scope == Scope::AfterRestart
                && !def.is_composite()
                && self.value(def)
                    != at_start
                        .get(&def.name)
                        .map(String::as_str)
                        .unwrap_or(&def.default)
        })
    }

    /// Space rules for the watchdog and the preflight check.
    pub fn disk_policy(&self) -> crate::disk::DiskPolicy {
        crate::disk::DiskPolicy {
            system_floor: self.keep_free_system,
            other_floor: self.keep_free_other,
            resume_buffer: self.resume_buffer,
        }
    }
}

/// True when an option name is safe to turn into a command line flag.
pub fn is_safe_option_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Technical words that must never reach the general settings screen.
#[cfg(test)]
pub fn banned_terms() -> Vec<String> {
    let raw = include_str!("../../../../data/banned-terms.json");
    serde_json::from_str(raw).expect("banned terms should parse")
}

/// Match a banned word as a whole word, so "confirmation" is not mistaken for
/// the engine's `conf` term and "Pieces" still matches "piece".
#[cfg(test)]
fn contains_whole_term(text: &str, term: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = text[start..].find(term) {
        let begin = start + offset;
        let end = begin + term.len();
        let before_ok = text[..begin]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_alphanumeric());
        let mut after = text[end..].chars();
        let after_ok = match after.next() {
            None => true,
            Some('s') => after
                .next()
                .is_none_or(|character| !character.is_alphanumeric()),
            Some(character) => !character.is_alphanumeric(),
        };
        if before_ok && after_ok {
            return true;
        }
        start = end;
    }
    false
}

#[cfg(test)]
pub fn has_banned_term(text: &str) -> bool {
    let text = text.to_lowercase();
    banned_terms()
        .iter()
        .any(|term| contains_whole_term(&text, &term.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Vec<OptionDef> {
        load_embedded().expect("schema should parse")
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join("night-downloader-tests")
            .join(name)
            .join("settings.json")
    }

    #[test]
    fn schema_parses_and_names_are_unique() {
        let schema = schema();
        assert!(schema.len() > 100);
        let mut names = std::collections::BTreeSet::new();
        for option in &schema {
            assert!(
                names.insert(option.name.clone()),
                "{} appears twice",
                option.name
            );
            if option.is_composite() {
                assert!(
                    option.name.starts_with("app."),
                    "{} is not an app-level composite",
                    option.name
                );
            } else {
                assert!(
                    is_safe_option_name(&option.name),
                    "{} is not a safe flag",
                    option.name
                );
            }
        }
    }

    #[test]
    fn enum_defaults_are_one_of_the_choices() {
        for option in schema() {
            if option.kind == OptionKind::Enum && !option.choices.is_empty() {
                assert!(
                    option
                        .choices
                        .iter()
                        .any(|choice| choice.value == option.default),
                    "{} has a default outside its choices",
                    option.name
                );
            }
        }
    }

    #[test]
    fn general_labels_have_no_technical_words() {
        for option in schema().into_iter().filter(|option| !option.is_advanced()) {
            assert!(
                !option.label.trim().is_empty(),
                "{} has no label",
                option.name
            );
            assert!(
                !option.description.trim().is_empty(),
                "{} has no description",
                option.name
            );
            assert!(
                !option.is_composite() || option.name.starts_with("app."),
                "{} is not an app composite",
                option.name
            );
            assert!(
                option.technical.is_none(),
                "{} is visible in general mode but has a technical caption",
                option.name
            );
            for text in
                [option.label.as_str(), option.description.as_str()]
                    .into_iter()
                    .chain(std::iter::once(option.warning.as_str()))
                    .chain(option.choices.iter().flat_map(|choice| {
                        [choice.label.as_str(), choice.value.as_str()].into_iter()
                    }))
            {
                assert!(
                    !has_banned_term(text),
                    "{} shows a technical term in general mode: {text}",
                    option.name
                );
            }
        }
    }

    #[test]
    fn every_technical_option_is_marked_advanced() {
        let terms = banned_terms();
        for option in schema() {
            let haystack = format!(
                "{} {} {} {}",
                option.name,
                option.label,
                option.description,
                option.technical.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            if terms
                .iter()
                .any(|term| haystack.contains(&term.to_lowercase()))
            {
                assert!(
                    option.is_advanced(),
                    "{} needs an advanced marker",
                    option.name
                );
            }
        }
    }

    #[test]
    fn advanced_options_keep_a_technical_name() {
        for option in schema().into_iter().filter(OptionDef::is_advanced) {
            assert!(
                option
                    .technical
                    .as_deref()
                    .is_some_and(|name| !name.trim().is_empty()),
                "{} has no technical caption",
                option.name
            );
        }
    }

    #[test]
    fn friendly_options_cover_each_scope() {
        let schema = schema();
        for scope in [Scope::Instant, Scope::EachDownload, Scope::AfterRestart] {
            assert!(
                schema
                    .iter()
                    .any(|option| !option.is_advanced() && option.scope == scope),
                "{scope:?} has no friendly options"
            );
        }
    }

    #[test]
    fn defaults_are_categorized_without_an_unguarded_allocation_default() {
        let schema = schema();
        let settings = Settings::default();
        let allocation = find(&schema, "file-allocation").expect("allocation option");
        assert_eq!(allocation.default, "none");
        assert!(allocation.is_advanced());
        assert_eq!(allocation.scope, Scope::EachDownload);
        assert!(allocation
            .choices
            .iter()
            .all(|choice| choice.value != "prealloc"));
        assert!(allocation.choices.iter().any(|choice| choice.unsafe_choice));
        // The guarded policy supplies allocation per download, so a saved
        // value must never be forwarded blindly with every add.
        assert!(!settings
            .each_download_options(&schema)
            .iter()
            .any(|(name, _)| name == "file-allocation"));
        assert_eq!(settings.category_for_filename("film.mkv"), "Video");
        assert_eq!(settings.category_for_filename("song.flac"), "Music");
        assert_eq!(settings.category_for_filename("app.exe"), "Programs");
        assert_eq!(settings.category_for_filename("note.pdf"), "Documents");
        assert_eq!(settings.category_for_filename("photo.jpg"), "Images");
        assert_eq!(settings.category_for_filename("archive.7z"), "Compressed");
        assert_eq!(settings.category_for_filename("pokemon.gba"), "Games");
        assert_eq!(settings.category_for_filename("blob.xyz"), "Other");
    }

    #[test]
    fn default_categories_are_the_eight_built_ins_in_order() {
        let categories = default_categories(Path::new("D:\\Stuff"));
        let names: Vec<&str> = categories.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, CATEGORY_NAMES.to_vec());
        // Other stays in the base folder; the rest get their own folder.
        assert_eq!(
            categories[0].folder,
            Path::new("D:\\Stuff").join("Documents")
        );
        assert_eq!(categories[7].folder, PathBuf::from("D:\\Stuff"));
    }

    #[test]
    fn normalize_migrates_old_categories_to_the_eight_built_ins() {
        let schema = schema();
        let old_five = ["Documents", "Music", "Video", "Programs", "Other"];
        let mut settings = Settings {
            categories: old_five
                .iter()
                .map(|name| Category {
                    name: (*name).to_owned(),
                    folder: if *name == "Other" {
                        PathBuf::from("D:\\Stuff")
                    } else if *name == "Documents" {
                        PathBuf::from("E:\\Docs")
                    } else {
                        PathBuf::from("D:\\Stuff").join(name)
                    },
                })
                .collect(),
            ..Settings::default()
        };
        settings.normalize(&schema);

        let names: Vec<&str> = settings
            .categories
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, CATEGORY_NAMES.to_vec());
        assert_eq!(names.last(), Some(&"Other"));
        assert_eq!(
            settings.category("Documents").map(|c| c.folder.clone()),
            Some(PathBuf::from("E:\\Docs"))
        );
        assert_eq!(
            settings.category("Other").map(|c| c.folder.clone()),
            Some(PathBuf::from("D:\\Stuff"))
        );
        let base = crate::platform::default_download_dir();
        assert_eq!(
            settings.category("Images").map(|c| c.folder.clone()),
            Some(base.join("Images"))
        );
        assert_eq!(
            settings.category("Compressed").map(|c| c.folder.clone()),
            Some(base.join("Compressed"))
        );
        assert_eq!(
            settings.category("Games").map(|c| c.folder.clone()),
            Some(base.join("Games"))
        );
    }

    #[test]
    fn a_removed_category_falls_back_to_other() {
        let mut settings = Settings::default();
        settings
            .categories
            .retain(|category| category.name == "Documents" || category.name == "Other");
        assert_eq!(settings.category_for_filename("film.mkv"), "Other");
        assert_eq!(settings.category_for_filename("note.pdf"), "Documents");
    }

    #[test]
    fn unsafe_allocation_is_disabled_without_the_unsafe_switch() {
        let schema = schema();
        let def = find(&schema, "file-allocation").expect("allocation option");
        let mut settings = Settings::default();
        settings.set_value(def, crate::allocation::MODE_RESERVE_FULL);
        settings.normalize(&schema);
        assert_eq!(settings.value(def), crate::allocation::MODE_NONE);

        settings.set_show_unsafe(true, &schema);
        settings.set_value(def, crate::allocation::MODE_RESERVE_FULL);
        settings.normalize(&schema);
        assert_eq!(settings.value(def), crate::allocation::MODE_RESERVE_FULL);

        settings.set_show_unsafe(false, &schema);
        assert_eq!(settings.value(def), crate::allocation::MODE_NONE);
    }

    #[test]
    fn unfinished_files_default_to_a_hidden_folder_beside_the_file() {
        let mut settings = Settings::default();
        let finished = Path::new("D:\\Downloads\\Video");
        assert_eq!(
            settings.staging_folder(finished),
            finished.join(crate::allocation::UNFINISHED_FOLDER)
        );
        let custom = PathBuf::from("E:\\Scratch");
        settings.partial_folder = custom.clone();
        assert_eq!(settings.staging_folder(finished), custom);
    }

    #[test]
    fn values_are_only_saved_when_they_differ_from_the_default() {
        let schema = schema();
        let mut settings = Settings::default();
        let def = find(&schema, "max-concurrent-downloads").expect("option");
        settings.set_value(def, def.default.clone());
        assert!(!settings.is_changed(def));
        settings.set_value(def, "2");
        assert!(settings.is_changed(def));
        assert_eq!(settings.value(def), "2");
        settings.reset(def);
        assert_eq!(settings.value(def), def.default);
    }

    #[test]
    fn restart_options_only_contain_real_changes() {
        let schema = schema();
        let mut settings = Settings::default();
        assert!(settings.restart_options(&schema).is_empty());
        let def = find(&schema, "min-tls-version").expect("option");
        settings.set_value(def, "TLSv1.3");
        assert_eq!(
            settings.restart_options(&schema),
            vec![("min-tls-version".to_owned(), "TLSv1.3".to_owned())]
        );
        assert!(settings.restart_needed(&schema, &BTreeMap::new()));
    }

    #[test]
    fn saved_settings_round_trip() {
        let schema = schema();
        let path = temp_path("round-trip");
        let _ = std::fs::remove_file(&path);
        let mut settings = Settings {
            theme: ThemeChoice::Light,
            reduce_motion: true,
            ..Settings::default()
        };
        let def = find(&schema, "max-tries").expect("option");
        settings.set_value(def, "9");
        settings.save(&path).expect("save should work");

        let loaded = Settings::load(&path, &schema);
        assert_eq!(loaded, settings);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unknown_saved_options_are_dropped() {
        let schema = schema();
        let path = temp_path("unknown");
        let _ = std::fs::remove_file(&path);
        let mut settings = Settings::default();
        settings
            .values
            .insert("not-a-real-option".to_owned(), "1".to_owned());
        settings.save(&path).expect("save should work");
        let loaded = Settings::load(&path, &schema);
        assert!(!loaded.values.contains_key("not-a-real-option"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn zero_storage_values_round_trip() {
        let schema = schema();
        let path = temp_path("zero-floor");
        let _ = std::fs::remove_file(&path);
        let settings = Settings {
            keep_free_system: 0,
            keep_free_other: 0,
            ..Settings::default()
        };
        settings.save(&path).expect("save should work");
        let loaded = Settings::load(&path, &schema);
        assert_eq!(loaded.keep_free_system, 0);
        assert_eq!(loaded.keep_free_other, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn old_settings_files_get_the_new_defaults() {
        let schema = schema();
        let path = temp_path("old-settings");
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(&path, r#"{"theme":"dark"}"#).expect("old file");
        let loaded = Settings::load(&path, &schema);
        assert_eq!(loaded.keep_free_system, crate::disk::DEFAULT_SYSTEM_FLOOR);
        assert_eq!(loaded.keep_free_other, crate::disk::DEFAULT_OTHER_FLOOR);
        assert_eq!(loaded.resume_buffer, crate::disk::DEFAULT_RESUME_BUFFER);
        assert!(loaded.show_add_window);
        assert!(loaded.show_progress_window);
        assert!(loaded.show_done_window);
        assert!(loaded.check_for_updates);
        assert!(!loaded.browser_prompt_seen);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn window_choices_round_trip() {
        let schema = schema();
        let path = temp_path("window-choices");
        let _ = std::fs::remove_file(&path);
        let settings = Settings {
            show_add_window: false,
            show_progress_window: true,
            show_done_window: false,
            check_for_updates: false,
            ..Settings::default()
        };
        settings.save(&path).expect("save should work");
        let loaded = Settings::load(&path, &schema);
        assert!(!loaded.show_add_window);
        assert!(loaded.show_progress_window);
        assert!(!loaded.show_done_window);
        assert!(!loaded.check_for_updates);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_browser_prompt_is_remembered() {
        let schema = schema();
        let path = temp_path("browser-prompt");
        let _ = std::fs::remove_file(&path);
        let settings = Settings {
            browser_prompt_seen: true,
            ..Settings::default()
        };
        settings.save(&path).expect("save should work");
        let loaded = Settings::load(&path, &schema);
        assert!(loaded.browser_prompt_seen);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn old_percentage_fields_are_ignored() {
        let schema = schema();
        let path = temp_path("old-percent");
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(
            &path,
            r#"{"keep_free_system":21474836480,"keep_free_system_percent":50,"keep_free_other":1073741824,"keep_free_other_percent":25}"#,
        )
        .expect("old file");
        let loaded = Settings::load(&path, &schema);
        assert_eq!(loaded.keep_free_system, 20 * 1024 * 1024 * 1024);
        assert_eq!(loaded.keep_free_other, 1024 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_disk_policy_carries_every_storage_setting() {
        let settings = Settings {
            keep_free_system: 11,
            keep_free_other: 13,
            resume_buffer: 15,
            ..Settings::default()
        };
        let policy = settings.disk_policy();
        assert_eq!(policy.system_floor, 11);
        assert_eq!(policy.other_floor, 13);
        assert_eq!(policy.resume_buffer, 15);
    }
}
