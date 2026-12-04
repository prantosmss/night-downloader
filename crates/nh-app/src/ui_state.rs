//! Turns the option schema and saved settings into rows for the generated
//! settings screen. Pure data logic: no Slint calls, so it is easy to test.
//!
//! General rows never contain technical words. The Advanced group is the only
//! place where option names, "pieces", TLS and similar terms may appear.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::platform;
use crate::settings::{self, Choice, OptionDef, OptionKind, Scope, Settings, ThemeChoice};
use crate::{GroupRow, SettingRow, StorageSnapshot};

pub const DOWNLOADS: &str = "Downloads";
pub const SAVING: &str = "Saving";
pub const NETWORK: &str = "Network";
pub const BROWSER: &str = "Browser & pop-ups";
pub const APPEARANCE: &str = "Appearance";
pub const ADVANCED: &str = "Advanced";

/// App-level rows. They use names no schema option can have.
pub const THEME_OPTION: &str = "app.theme";
pub const MOTION_OPTION: &str = "app.reduce-motion";
pub const SHOW_SAVED_OPTION: &str = "app.show-saved";
pub const SHOW_ADD_OPTION: &str = "app.show-add-window";
pub const SHOW_PROGRESS_OPTION: &str = "app.show-progress-window";
pub const SHOW_DONE_OPTION: &str = "app.show-done-window";
pub const BROWSER_OPTION: &str = "app.browser-extension";
pub const SHOW_ADVANCED_OPTION: &str = "app.show-advanced-settings";
pub const KEEP_FREE_SYSTEM: &str = "app.keep-free-system";
pub const KEEP_FREE_SYSTEM_PERCENT: &str = "app.keep-free-system-percent";
pub const KEEP_FREE_OTHER: &str = "app.keep-free-other";
pub const KEEP_FREE_OTHER_PERCENT: &str = "app.keep-free-other-percent";
pub const RESUME_BUFFER: &str = "app.resume-buffer";
pub const PARTIAL_FOLDER: &str = "app.partial-folder";
pub const SHOW_UNSAFE: &str = "app.show-unsafe";
pub const FOLDER_PREFIX: &str = "folder.";

const THEME_LABELS: [&str; 3] = ["Follow system", "Dark", "Light"];
const THEME_VALUES: [&str; 3] = ["system", "dark", "light"];
/// The Windows drive result that earns an amber warning, never a block.
const WINDOWS_FLOOR_WARNING: u64 = 2 * 1024 * 1024 * 1024;
const WINDOWS_FLOOR_WARNING_TEXT: &str =
    "Windows may slow down or fail to update if this drive gets this full.";

const SWITCH: i32 = 0;
const TEXT: i32 = 1;
const CHOICES: i32 = 2;
const HEADING: i32 = 3;
const ACTION: i32 = 4;
const NUMBER: i32 = 5;
const PATH: i32 = 6;
const PAIR: i32 = 7;
const TOGGLE_NUMBER: i32 = 8;
const NUMBER_ADJUST: i32 = 9;

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// What changed after a value was applied, so the caller knows what to refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub changed: bool,
    /// The download component accepts this while running.
    pub instant: bool,
    /// The colour theme changed; the window must resolve it again.
    pub theme: bool,
    /// The reduce-motion preference changed.
    pub motion: bool,
}

impl Applied {
    fn none() -> Self {
        Self {
            changed: false,
            instant: false,
            theme: false,
            motion: false,
        }
    }
}

pub struct SettingsView {
    pub schema: Vec<OptionDef>,
    pub settings: Settings,
    /// Values at startup, used to decide whether the restart banner is needed.
    pub startup_restart: BTreeMap<String, String>,
    pub search: String,
    pub changed_only: bool,
    pub advanced: bool,
    /// Selected nav group.
    pub group: String,
    /// Live reading of the Windows drive, filled in by the app.
    pub storage_system: StorageSnapshot,
    /// Live reading of the drive downloads are saved on.
    pub storage_other: StorageSnapshot,
    /// Inline validation messages, keyed by row name.
    errors: BTreeMap<String, String>,
    system_dark: bool,
    system_animations: bool,
}

impl SettingsView {
    pub fn new(
        schema: Vec<OptionDef>,
        settings: Settings,
        system_dark: bool,
        system_animations: bool,
    ) -> Self {
        let startup_restart = schema
            .iter()
            .filter(|option| option.scope == Scope::AfterRestart && !option.is_composite())
            .map(|option| (option.name.clone(), settings.value(option).to_owned()))
            .collect();
        let advanced = settings.show_advanced;
        Self {
            schema,
            settings,
            startup_restart,
            search: String::new(),
            changed_only: false,
            advanced,
            group: DOWNLOADS.to_owned(),
            storage_system: empty_snapshot(),
            storage_other: empty_snapshot(),
            errors: BTreeMap::new(),
            system_dark,
            system_animations,
        }
    }

    /// Store the two drive readings that feed the disk-space rows.
    pub fn set_storage(&mut self, system: StorageSnapshot, other: StorageSnapshot) {
        self.storage_system = system;
        self.storage_other = other;
    }

    /// Resolve the saved choice against the system preference.
    pub fn dark(&self) -> bool {
        match self.settings.theme {
            ThemeChoice::System => self.system_dark,
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
        }
    }

    /// Motion is on only when the user allows it and Windows does too.
    pub fn motion(&self) -> bool {
        !self.settings.reduce_motion && self.system_animations
    }

    pub fn categories(&self) -> Vec<crate::CategoryRow> {
        self.settings
            .categories
            .iter()
            .map(|category| crate::CategoryRow {
                name: category.name.clone().into(),
                folder: category.folder.display().to_string().into(),
                count: 0,
            })
            .collect()
    }

    pub fn restart_needed(&self) -> bool {
        self.settings
            .restart_needed(&self.schema, &self.startup_restart)
    }

    /// True while the Advanced group is on screen.
    pub fn advanced_view(&self) -> bool {
        self.advanced && self.group == ADVANCED
    }

    /// The extension card belongs to the Browser group, not to a settings
    /// row, and it is hidden by the Changed filter.
    pub fn browser_card_visible(&self) -> bool {
        self.group == BROWSER
            && !self.changed_only
            && self.matches_search(
                "Browser extension",
                "Send downloads from Chrome, Edge, Brave or Firefox to NH Downloader.",
                "browser chrome edge brave firefox add-on addon set up connect",
            )
    }

    /// The fixed nav order. Advanced is last and only exists when switched on.
    pub fn group_names(&self) -> Vec<&'static str> {
        let mut names = vec![DOWNLOADS, SAVING, NETWORK, BROWSER, APPEARANCE];
        if self.advanced {
            names.push(ADVANCED);
        }
        names
    }

    /// How many settings differ from their defaults. Hidden advanced rows do
    /// not count until the switch is on.
    pub fn changed_count(&self) -> usize {
        let mut count = self
            .schema
            .iter()
            .filter(|option| !option.is_advanced() || self.advanced)
            .filter(|option| self.is_option_changed(option))
            .count();
        count += usize::from(self.settings.theme != ThemeChoice::System);
        count += usize::from(self.settings.reduce_motion);
        count += usize::from(self.settings.show_unsafe);
        count += usize::from(!self.settings.show_saved);
        count += usize::from(!self.settings.show_add_window);
        count += usize::from(!self.settings.show_progress_window);
        count += usize::from(!self.settings.show_done_window);
        count += usize::from(self.settings.keep_free_system != crate::disk::DEFAULT_SYSTEM_FLOOR);
        count += usize::from(
            self.settings.keep_free_system_percent != crate::disk::DEFAULT_SYSTEM_PERCENT,
        );
        count += usize::from(self.settings.keep_free_other != crate::disk::DEFAULT_OTHER_FLOOR);
        count += usize::from(
            self.settings.keep_free_other_percent != crate::disk::DEFAULT_OTHER_PERCENT,
        );
        count += usize::from(self.settings.resume_buffer != crate::disk::DEFAULT_RESUME_BUFFER);
        count += usize::from(!self.settings.partial_folder.as_os_str().is_empty());
        count += self
            .settings
            .categories
            .iter()
            .filter(|category| category.folder != default_folder(&category.name))
            .count();
        count
    }

    /// Row list for the selected group, or every match while searching.
    pub fn rows(&self) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        if self.search.trim().is_empty() {
            rows.extend(self.rows_for_group(self.group.as_str()));
        } else {
            for group in self.group_names() {
                let mut matches = self.rows_for_group(group);
                matches.retain(|row| row.kind != HEADING);
                if matches.is_empty() {
                    continue;
                }
                rows.push(heading(group));
                rows.extend(matches);
            }
            if !self.advanced && self.hidden_advanced_matches() {
                rows.push(self.advanced_hint_row());
            }
        }
        rows
    }

    /// Rail entries with the number of visible settings in each group.
    pub fn groups(&self) -> Vec<GroupRow> {
        self.group_names()
            .into_iter()
            .map(|name| GroupRow {
                name: name.into(),
                count: self.group_count(name) as i32,
            })
            .collect()
    }

    fn group_count(&self, name: &str) -> usize {
        match name {
            DOWNLOADS | NETWORK => self
                .schema
                .iter()
                .filter(|option| option.category == name)
                .filter(|option| !option.is_advanced() || self.advanced)
                .count(),
            ADVANCED => {
                self.schema
                    .iter()
                    .filter(|option| option.category == name)
                    .filter(|option| !option.is_advanced() || self.advanced)
                    .count()
                    + self.unsafe_rows().len()
            }
            SAVING => {
                self.schema
                    .iter()
                    .filter(|option| option.category == SAVING)
                    .filter(|option| !option.is_advanced() || self.advanced)
                    .count()
                    + self.settings.categories.len()
                    + 1
                    + 3
            }
            BROWSER => 3,
            APPEARANCE => 3,
            _ => 0,
        }
    }

    /// Pick a group by its rail index.
    pub fn select_group(&mut self, groups: &[GroupRow], index: i32) {
        if index < 0 {
            self.group = DOWNLOADS.to_owned();
            return;
        }
        if let Some(group) = groups.get(index as usize) {
            self.group = group.name.to_string();
        }
    }

    /// Fall back to the first group when the current one is no longer listed.
    pub fn normalize_group(&mut self, groups: &[GroupRow]) {
        if !groups.iter().any(|group| group.name == self.group) {
            self.group = DOWNLOADS.to_owned();
        }
    }

    /// Empty-state action: drop every filter so the list has content again.
    pub fn clear_filters(&mut self) {
        self.search.clear();
        self.changed_only = false;
        self.group = DOWNLOADS.to_owned();
    }

    /// The selected rail index, always valid for `groups`.
    pub fn selected_group(&self, groups: &[GroupRow]) -> i32 {
        groups
            .iter()
            .position(|group| group.name == self.group)
            .map(|index| index as i32)
            .unwrap_or(0)
    }

    /// Apply one committed value. An invalid value returns a plain message,
    /// which the screen shows under the row.
    pub fn try_set_value(&mut self, name: &str, value: &str) -> Result<Applied, String> {
        let result = self.try_set_value_inner(name, value);
        if result.is_ok() {
            self.errors.remove(name);
            if let Some(base) = name.strip_suffix(".enabled") {
                self.errors.remove(base);
            }
        }
        result
    }

    fn try_set_value_inner(&mut self, name: &str, value: &str) -> Result<Applied, String> {
        let value = value.trim();
        if name == THEME_OPTION {
            let theme = match value {
                "system" => ThemeChoice::System,
                "dark" => ThemeChoice::Dark,
                "light" => ThemeChoice::Light,
                _ => return Err("Choose Follow system, Dark or Light.".into()),
            };
            let changed = self.settings.theme != theme;
            self.settings.theme = theme;
            return Ok(Applied {
                changed,
                theme: changed,
                ..Applied::none()
            });
        }
        if name == MOTION_OPTION {
            let reduce = parse_bool(value)?;
            let changed = self.settings.reduce_motion != reduce;
            self.settings.reduce_motion = reduce;
            return Ok(Applied {
                changed,
                motion: changed,
                ..Applied::none()
            });
        }
        if name == SHOW_SAVED_OPTION {
            let show = parse_bool(value)?;
            let changed = self.settings.show_saved != show;
            self.settings.show_saved = show;
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == SHOW_ADD_OPTION || name == SHOW_PROGRESS_OPTION || name == SHOW_DONE_OPTION {
            let show = parse_bool(value)?;
            let target = if name == SHOW_ADD_OPTION {
                &mut self.settings.show_add_window
            } else if name == SHOW_PROGRESS_OPTION {
                &mut self.settings.show_progress_window
            } else {
                &mut self.settings.show_done_window
            };
            let changed = *target != show;
            *target = show;
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if let Some(category) = name.strip_prefix(FOLDER_PREFIX) {
            if value.is_empty() {
                return Err("Choose a folder.".into());
            }
            self.settings
                .category(category)
                .ok_or_else(|| "That folder setting isn't available.".to_owned())?;
            let folder = PathBuf::from(value);
            check_writable_folder(&folder)?;
            let changed = self.settings.folder_for(category) != folder;
            self.settings.set_category_folder(category, folder);
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_SYSTEM || name == KEEP_FREE_OTHER {
            let bytes = parse_storage_amount(value)?;
            let changed = if name == KEEP_FREE_SYSTEM {
                let changed = self.settings.keep_free_system != bytes;
                self.settings.keep_free_system = bytes;
                changed
            } else {
                let changed = self.settings.keep_free_other != bytes;
                self.settings.keep_free_other = bytes;
                changed
            };
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_SYSTEM_PERCENT || name == KEEP_FREE_OTHER_PERCENT {
            let percent = parse_percent(value)
                .ok_or_else(|| "Enter a whole number from 0 to 50.".to_owned())?;
            let changed = if name == KEEP_FREE_SYSTEM_PERCENT {
                let changed = self.settings.keep_free_system_percent != percent;
                self.settings.keep_free_system_percent = percent;
                changed
            } else {
                let changed = self.settings.keep_free_other_percent != percent;
                self.settings.keep_free_other_percent = percent;
                changed
            };
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == RESUME_BUFFER {
            let bytes = parse_storage_amount(value)?;
            let changed = self.settings.resume_buffer != bytes;
            self.settings.resume_buffer = bytes;
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == SHOW_UNSAFE {
            let show = match value {
                "true" => true,
                "false" => false,
                _ => return Err("Choose on or off.".into()),
            };
            let changed = self.settings.show_unsafe != show;
            self.settings.set_show_unsafe(show, &self.schema);
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == PARTIAL_FOLDER {
            if value.is_empty() {
                let changed = !self.settings.partial_folder.as_os_str().is_empty();
                self.settings.partial_folder = PathBuf::new();
                return Ok(Applied {
                    changed,
                    ..Applied::none()
                });
            }
            let folder = PathBuf::from(value);
            check_writable_folder(&folder)?;
            let changed = self.settings.partial_folder != folder;
            self.settings.partial_folder = folder;
            return Ok(Applied {
                changed,
                ..Applied::none()
            });
        }
        if let Some(base) = name.strip_suffix(".enabled") {
            return self.set_enabled(base, parse_bool(value)?);
        }

        let def = settings::find(&self.schema, name)
            .cloned()
            .ok_or_else(|| "That setting isn't available.".to_owned())?;
        if def.is_composite() {
            self.set_composite(&def, value)
        } else {
            self.set_option(&def, value)
        }
    }

    /// Discard-errors wrapper for preview code and editing while typing.
    pub fn set_value(&mut self, name: &str, value: &str) -> Option<Applied> {
        self.try_set_value(name, value).ok()
    }

    /// Put a value back to its default. Returns None for unknown rows.
    pub fn reset_value(&mut self, name: &str) -> Option<Applied> {
        if name == THEME_OPTION {
            let changed = self.settings.theme != ThemeChoice::System;
            self.settings.theme = ThemeChoice::System;
            return Some(Applied {
                changed,
                theme: changed,
                ..Applied::none()
            });
        }
        if name == MOTION_OPTION {
            let changed = self.settings.reduce_motion;
            self.settings.reduce_motion = false;
            return Some(Applied {
                changed,
                motion: changed,
                ..Applied::none()
            });
        }
        if name == SHOW_SAVED_OPTION {
            let changed = !self.settings.show_saved;
            self.settings.show_saved = true;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == SHOW_ADD_OPTION || name == SHOW_PROGRESS_OPTION || name == SHOW_DONE_OPTION {
            let target = if name == SHOW_ADD_OPTION {
                &mut self.settings.show_add_window
            } else if name == SHOW_PROGRESS_OPTION {
                &mut self.settings.show_progress_window
            } else {
                &mut self.settings.show_done_window
            };
            let changed = !*target;
            *target = true;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if let Some(category) = name.strip_prefix(FOLDER_PREFIX) {
            let folder = default_folder(category);
            let _ = std::fs::create_dir_all(&folder);
            let changed = self.settings.folder_for(category) != folder;
            self.settings.set_category_folder(category, folder);
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_SYSTEM {
            let changed = self.settings.keep_free_system != crate::disk::DEFAULT_SYSTEM_FLOOR;
            self.settings.keep_free_system = crate::disk::DEFAULT_SYSTEM_FLOOR;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_OTHER {
            let changed = self.settings.keep_free_other != crate::disk::DEFAULT_OTHER_FLOOR;
            self.settings.keep_free_other = crate::disk::DEFAULT_OTHER_FLOOR;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_SYSTEM_PERCENT {
            let changed =
                self.settings.keep_free_system_percent != crate::disk::DEFAULT_SYSTEM_PERCENT;
            self.settings.keep_free_system_percent = crate::disk::DEFAULT_SYSTEM_PERCENT;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_OTHER_PERCENT {
            let changed =
                self.settings.keep_free_other_percent != crate::disk::DEFAULT_OTHER_PERCENT;
            self.settings.keep_free_other_percent = crate::disk::DEFAULT_OTHER_PERCENT;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == RESUME_BUFFER {
            let changed = self.settings.resume_buffer != crate::disk::DEFAULT_RESUME_BUFFER;
            self.settings.resume_buffer = crate::disk::DEFAULT_RESUME_BUFFER;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == SHOW_UNSAFE {
            let changed = self.settings.show_unsafe;
            self.settings.set_show_unsafe(false, &self.schema);
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == PARTIAL_FOLDER {
            let changed = !self.settings.partial_folder.as_os_str().is_empty();
            self.settings.partial_folder = PathBuf::new();
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }

        let def = settings::find(&self.schema, name)?.clone();
        let changed = self.is_option_changed(&def);
        if def.kind == OptionKind::ChoiceMap {
            let default = def.default.clone();
            let _ = self.set_composite(&def, &default);
        } else if def.is_composite() {
            for option in def.options.iter().chain(def.adjust.iter()) {
                if let Some(underlying) = settings::find(&self.schema, option) {
                    self.settings.reset(underlying);
                }
            }
        } else {
            self.settings.reset(&def);
        }
        self.errors.remove(name);
        Some(Applied {
            changed,
            instant: def.scope == Scope::Instant,
            ..Applied::none()
        })
    }

    /// Store an inline error for the next paint.
    pub fn report_error(&mut self, name: &str, message: impl Into<String>) {
        self.errors.insert(name.to_string(), message.into());
    }

    #[cfg(test)]
    fn row_error(&self, name: &str) -> Option<&str> {
        self.errors.get(name).map(String::as_str)
    }

    fn rows_for_group(&self, group: &str) -> Vec<SettingRow> {
        match group {
            DOWNLOADS => self.def_rows(DOWNLOADS),
            SAVING => self.saving_rows(),
            NETWORK => self.def_rows(NETWORK),
            BROWSER => self.window_rows(),
            APPEARANCE => self.appearance_rows(),
            ADVANCED if self.advanced => {
                let mut rows = self.def_rows(ADVANCED);
                rows.extend(self.unsafe_rows());
                rows
            }
            _ => Vec::new(),
        }
    }

    fn def_rows(&self, category: &str) -> Vec<SettingRow> {
        self.schema
            .iter()
            .filter(|option| option.category == category)
            .filter(|option| !option.is_advanced() || self.advanced)
            .filter(|option| {
                let changed = self.is_option_changed(option);
                if self.changed_only && !changed {
                    return false;
                }
                let extra = if option.is_advanced() {
                    format!(
                        "{} {}",
                        option.name,
                        option.technical.as_deref().unwrap_or_default()
                    )
                } else {
                    option.category.clone()
                };
                self.matches_search(&option.label, &option.description, &extra)
            })
            .map(|option| self.def_row(option))
            .collect()
    }

    fn saving_rows(&self) -> Vec<SettingRow> {
        let mut rows = self.def_rows(SAVING);
        push_section(&mut rows, "Folders", self.folder_rows());
        push_section(&mut rows, "Space safety", self.storage_rows());
        rows
    }

    fn appearance_rows(&self) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        let theme_changed = self.settings.theme != ThemeChoice::System;
        if self.row_visible(
            theme_changed,
            "Theme",
            "Use the Windows setting, or always use dark or light.",
            "appearance colours colors theme follow system windows",
        ) {
            rows.push(SettingRow {
                name: THEME_OPTION.into(),
                label: "Theme".into(),
                description: "Use the Windows setting, or always use dark or light.".into(),
                kind: CHOICES,
                value: match self.settings.theme {
                    ThemeChoice::System => "system",
                    ThemeChoice::Dark => "dark",
                    ThemeChoice::Light => "light",
                }
                .into(),
                choices: strings(THEME_LABELS),
                choice_values: strings(THEME_VALUES),
                changed: theme_changed,
                default: "Follow system".into(),
                error: self.row_error_text(THEME_OPTION),
                ..row_base()
            });
        }

        let motion_changed = self.settings.reduce_motion;
        if self.row_visible(
            motion_changed,
            "Reduce motion",
            "Turn off animated transitions.",
            "appearance animation movement accessible",
        ) {
            rows.push(SettingRow {
                name: MOTION_OPTION.into(),
                label: "Reduce motion".into(),
                description: "Turn off animated transitions.".into(),
                kind: SWITCH,
                value: self.settings.reduce_motion.to_string().into(),
                changed: motion_changed,
                default: "Off".into(),
                error: self.row_error_text(MOTION_OPTION),
                ..row_base()
            });
        }

        let saved_changed = !self.settings.show_saved;
        if self.row_visible(
            saved_changed,
            "Show Saved confirmation",
            "Briefly show Saved after a change is stored.",
            "appearance saved confirmation toast notice",
        ) {
            rows.push(SettingRow {
                name: SHOW_SAVED_OPTION.into(),
                label: "Show Saved confirmation".into(),
                description: "Briefly show Saved after a change is stored.".into(),
                kind: SWITCH,
                value: self.settings.show_saved.to_string().into(),
                changed: saved_changed,
                default: "On".into(),
                error: self.row_error_text(SHOW_SAVED_OPTION),
                ..row_base()
            });
        }
        rows
    }

    fn window_rows(&self) -> Vec<SettingRow> {
        let controls: [(&str, &str, &str, bool, &str); 3] = [
            (
                SHOW_ADD_OPTION,
                "Show the Add window for browser downloads",
                "Ask before a browser download starts.",
                self.settings.show_add_window,
                "window dialog browser add confirm",
            ),
            (
                SHOW_PROGRESS_OPTION,
                "Show the progress window",
                "Open a small window for each new download.",
                self.settings.show_progress_window,
                "window dialog progress download",
            ),
            (
                SHOW_DONE_OPTION,
                "Show a window when a download finishes",
                "Offer Open and Open folder when a file is done.",
                self.settings.show_done_window,
                "window dialog done finished complete",
            ),
        ];
        let mut rows = Vec::new();
        for (name, label, description, value, extra) in controls {
            let changed = !value;
            if !self.row_visible(changed, label, description, extra) {
                continue;
            }
            rows.push(SettingRow {
                name: name.into(),
                label: label.into(),
                description: description.into(),
                kind: SWITCH,
                value: value.to_string().into(),
                changed,
                default: "On".into(),
                error: self.row_error_text(name),
                ..row_base()
            });
        }
        rows
    }

    /// The second confirmation for options that can reserve a whole file.
    /// It lives in Advanced and is off by default.
    fn unsafe_rows(&self) -> Vec<SettingRow> {
        if !self.advanced {
            return Vec::new();
        }
        if self.changed_only && !self.settings.show_unsafe {
            return Vec::new();
        }
        if !self.matches_search(
            "Show unsafe options",
            "Reveal options that can reserve a whole file and freeze your PC while they work.",
            "unsafe danger reserve full file allocation",
        ) {
            return Vec::new();
        }
        vec![SettingRow {
            name: SHOW_UNSAFE.into(),
            label: "Show unsafe options".into(),
            description:
                "Reveal options that can reserve a whole file and freeze your PC while they work."
                    .into(),
            kind: 0,
            value: if self.settings.show_unsafe {
                "true"
            } else {
                "false"
            }
            .into(),
            choices: empty_strings(),
            choice_values: empty_strings(),
            changed: self.settings.show_unsafe,
            default: "Off".into(),
            advanced: false,
            restart: false,
            caution: self.settings.show_unsafe,
            warning: if self.settings.show_unsafe {
                "Unsafe options can make large downloads freeze your PC. Turn them off when you are done."
                    .into()
            } else {
                "".into()
            },
            wide: false,
            ..row_base()
        }]
    }

    fn folder_rows(&self) -> Vec<SettingRow> {
        self.settings
            .categories
            .iter()
            .filter_map(|category| {
                let default = default_folder(&category.name);
                let changed = category.folder != default;
                let folder = category.folder.display().to_string();
                if !self.row_visible(
                    changed,
                    &category.name,
                    "New downloads of this type are saved here.",
                    &format!("folder {folder}"),
                ) {
                    return None;
                }
                Some(SettingRow {
                    name: format!("{FOLDER_PREFIX}{}", category.name).into(),
                    label: category.name.clone().into(),
                    description: "New downloads of this type are saved here.".into(),
                    kind: PATH,
                    value: middle_path(&category.folder).into(),
                    full_value: folder.into(),
                    placeholder: "Choose a folder".into(),
                    changed,
                    default: default.display().to_string().into(),
                    wide: true,
                    error: self.row_error_text(&format!("{FOLDER_PREFIX}{}", category.name)),
                    ..row_base()
                })
            })
            .collect()
    }

    fn partial_folder_row(&self) -> Vec<SettingRow> {
        let changed = !self.settings.partial_folder.as_os_str().is_empty();
        if !self.row_visible(
            changed,
            "Folder for unfinished files",
            "Where files are written until they finish. Empty keeps them in a hidden folder beside the finished file.",
            "unfinished partial temporary storage folder",
        ) {
            return Vec::new();
        }
        let full = self.settings.partial_folder.display().to_string();
        vec![SettingRow {
            name: PARTIAL_FOLDER.into(),
            label: "Folder for unfinished files".into(),
            description:
                "Where files are written until they finish, or in a hidden folder beside the finished file when empty."
                    .into(),
            kind: PATH,
            value: if full.is_empty() {
                "".into()
            } else {
                middle_path(&self.settings.partial_folder).into()
            },
            full_value: full.into(),
            placeholder: "Hidden folder beside the finished file".into(),
            changed,
            default: "Hidden folder beside the finished file".into(),
            wide: true,
            error: self.row_error_text(PARTIAL_FOLDER),
            ..row_base()
        }]
    }

    fn storage_rows(&self) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        if let Some(row) = self.space_row(true) {
            rows.push(row);
        }
        if let Some(row) = self.space_row(false) {
            rows.push(row);
        }
        if let Some(row) = self.resume_buffer_row() {
            rows.push(row);
        }
        rows.extend(self.partial_folder_row());
        rows
    }

    fn space_row(&self, system: bool) -> Option<SettingRow> {
        let drive = self.system_drive_label();
        let (name, percent_name, amount, percent, extra) = if system {
            (
                KEEP_FREE_SYSTEM,
                KEEP_FREE_SYSTEM_PERCENT,
                self.settings.keep_free_system,
                self.settings.keep_free_system_percent,
                "disk storage system free space C: windows size share",
            )
        } else {
            (
                KEEP_FREE_OTHER,
                KEEP_FREE_OTHER_PERCENT,
                self.settings.keep_free_other,
                self.settings.keep_free_other_percent,
                "disk storage free space other drives size share",
            )
        };
        let label = if system {
            format!("On the Windows drive ({drive})")
        } else {
            "On other drives".to_owned()
        };
        let changed = if system {
            amount != crate::disk::DEFAULT_SYSTEM_FLOOR
                || percent != crate::disk::DEFAULT_SYSTEM_PERCENT
        } else {
            amount != crate::disk::DEFAULT_OTHER_FLOOR
                || percent != crate::disk::DEFAULT_OTHER_PERCENT
        };
        if !self.row_visible(
            changed,
            &label,
            "Downloading stops when free space drops below either limit.",
            extra,
        ) {
            return None;
        }
        let warning = system && self.system_floor_warning();
        let first_error = self.row_error_text(name);
        let error = if first_error.is_empty() {
            self.row_error_text(percent_name)
        } else {
            first_error
        };
        Some(SettingRow {
            name: name.into(),
            label: label.into(),
            description: "Downloading stops when free space drops below either limit.".into(),
            kind: PAIR,
            value: format_decimal(amount as f64 / GB).into(),
            unit: "GB".into(),
            second_name: percent_name.into(),
            second_value: percent.to_string().into(),
            second_unit: "%".into(),
            second_min: 0,
            second_max: crate::disk::MAX_KEEP_FREE_PERCENT as i32,
            second_step: 1,
            min: 0,
            max: 1000,
            step: 1,
            changed,
            default: if system {
                "10 GB or 10%".into()
            } else {
                "1 GB or 2%".into()
            },
            caution: warning,
            warning: if warning {
                WINDOWS_FLOOR_WARNING_TEXT.into()
            } else {
                "".into()
            },
            hint: if system {
                self.system_storage_hint().into()
            } else {
                self.other_storage_hint().into()
            },
            error,
            ..row_base()
        })
    }

    fn resume_buffer_row(&self) -> Option<SettingRow> {
        let changed = self.settings.resume_buffer != crate::disk::DEFAULT_RESUME_BUFFER;
        if !self.row_visible(
            changed,
            "Space needed before resuming",
            "A stopped download waits until this much free space comes back.",
            "resume stopped continue free space buffer",
        ) {
            return None;
        }
        Some(SettingRow {
            name: RESUME_BUFFER.into(),
            label: "Space needed before resuming".into(),
            description: "A stopped download waits until this much free space comes back.".into(),
            kind: NUMBER,
            value: format_decimal(self.settings.resume_buffer as f64 / GB).into(),
            unit: "GB".into(),
            min: 0,
            max: 1000,
            step: 1,
            changed,
            default: format!(
                "{} GB",
                format_decimal(crate::disk::DEFAULT_RESUME_BUFFER as f64 / GB)
            )
            .into(),
            error: self.row_error_text(RESUME_BUFFER),
            ..row_base()
        })
    }

    /// The live line under the Windows-drive row.
    pub fn system_storage_hint(&self) -> String {
        self.live_storage_hint(&self.storage_system, true)
    }

    /// The live line under the other-drive row. When downloads are on the
    /// Windows drive, the other-drive rule does not apply to them.
    pub fn other_storage_hint(&self) -> String {
        let system = self.system_drive_label();
        if self.storage_other.read
            && self
                .storage_other
                .drive
                .as_str()
                .eq_ignore_ascii_case(&system)
        {
            return "Downloads are on the Windows drive, so the Windows rule above applies."
                .to_owned();
        }
        self.live_storage_hint(&self.storage_other, false)
    }

    /// True when the Windows drive would keep less than 2 GB free.
    pub fn system_floor_warning(&self) -> bool {
        if !self.storage_system.read {
            return false;
        }
        let total = self.storage_system.total.max(0.0) as u64;
        self.settings.disk_policy().system_floor_for(total) < WINDOWS_FLOOR_WARNING
    }

    fn live_storage_hint(&self, snapshot: &StorageSnapshot, system: bool) -> String {
        if !snapshot.read {
            return "Free space couldn't be read right now.".to_owned();
        }
        let total = snapshot.total.max(0.0) as u64;
        let free = snapshot.free.max(0.0) as u64;
        let policy = self.settings.disk_policy();
        let floor = if system {
            policy.system_floor_for(total)
        } else {
            policy.other_floor_for(total)
        };
        format!(
            "On {} ({}) this keeps {} free · {} free now",
            snapshot.drive,
            crate::model::human_bytes(total),
            crate::model::human_bytes(floor),
            crate::model::human_bytes(free),
        )
    }

    fn system_drive_label(&self) -> String {
        if self.storage_system.read && !self.storage_system.drive.is_empty() {
            self.storage_system.drive.to_string()
        } else {
            crate::disk::drive_label(&crate::disk::system_drive_root())
        }
    }

    fn def_row(&self, option: &OptionDef) -> SettingRow {
        let raw = self.settings.value(option).to_owned();
        let changed = self.is_option_changed(option);
        let technical = if option.is_advanced() {
            option
                .technical
                .clone()
                .unwrap_or_else(|| option.name.clone())
        } else {
            String::new()
        };

        if option.kind == OptionKind::ChoiceMap {
            let value = self.composite_choice(option);
            let caution = value == "replace";
            return SettingRow {
                name: option.name.clone().into(),
                label: option.label.clone().into(),
                description: option.description.clone().into(),
                kind: CHOICES,
                value: value.into(),
                choices: strings(option.choices.iter().map(|choice| choice.label.as_str())),
                choice_values: strings(option.choices.iter().map(|choice| choice.value.as_str())),
                changed,
                default: self.composite_default(option).into(),
                advanced: option.is_advanced(),
                restart: option.scope == Scope::AfterRestart,
                technical: technical.into(),
                caution,
                warning: if caution {
                    "This can replace a file you already have.".into()
                } else {
                    "".into()
                },
                error: self.row_error_text(&option.name),
                hint: "".into(),
                ..row_base()
            };
        }

        if option.kind == OptionKind::SharedInt {
            let raw_value = self.composite_raw(option);
            let adjust = option
                .adjust
                .as_deref()
                .and_then(|name| settings::find(&self.schema, name))
                .map(|def| self.settings.value(def) == "true")
                .unwrap_or(false);
            return SettingRow {
                name: option.name.clone().into(),
                label: option.label.clone().into(),
                description: option.description.clone().into(),
                kind: NUMBER_ADJUST,
                value: raw_value.into(),
                unit: option.unit.clone().unwrap_or_default().into(),
                min: option.min.unwrap_or(1) as i32,
                max: option.max.unwrap_or(999_999) as i32,
                step: option.step.unwrap_or(1) as i32,
                toggle: adjust,
                toggle_name: option.adjust.clone().unwrap_or_default().into(),
                toggle_label: option
                    .adjust_label
                    .clone()
                    .unwrap_or_else(|| "Adjust automatically".to_owned())
                    .into(),
                changed,
                default: self.composite_default(option).into(),
                advanced: option.is_advanced(),
                restart: option.scope == Scope::AfterRestart,
                technical: technical.into(),
                error: self.row_error_text(&option.name),
                hint: "".into(),
                ..row_base()
            };
        }

        if option.kind == OptionKind::ZeroToggle || self.is_zero_toggle(option) {
            let raw_value = self.composite_raw(option);
            let bytes = parse_engine_size(&raw_value).unwrap_or(0);
            let on = bytes > 0;
            let shown = if on {
                raw_value.as_str()
            } else {
                option.on_value.as_deref().unwrap_or("500K")
            };
            let (value, unit) = self.size_display(option, shown);
            return SettingRow {
                name: option.name.clone().into(),
                label: option.label.clone().into(),
                description: option.description.clone().into(),
                kind: TOGGLE_NUMBER,
                value: value.into(),
                unit: unit.into(),
                min: option.min.unwrap_or(0) as i32,
                max: option.max.unwrap_or(1_000_000) as i32,
                step: option.step.unwrap_or(10) as i32,
                toggle: on,
                toggle_name: format!("{}.enabled", option.name).into(),
                changed,
                default: self.composite_default(option).into(),
                advanced: option.is_advanced(),
                restart: option.scope == Scope::AfterRestart,
                technical: technical.into(),
                error: self.row_error_text(&option.name),
                hint: "".into(),
                ..row_base()
            };
        }

        let (kind, display_value, unit, placeholder) = match option.kind {
            OptionKind::Bool => (SWITCH, raw.clone(), String::new(), String::new()),
            OptionKind::Enum => (CHOICES, raw.clone(), String::new(), String::new()),
            OptionKind::Int => {
                let zero = option.zero_label.clone().unwrap_or_default();
                if raw == "0" && !zero.is_empty() {
                    (NUMBER, String::new(), String::new(), zero)
                } else {
                    (
                        NUMBER,
                        raw.clone(),
                        option.unit.clone().unwrap_or_default(),
                        String::new(),
                    )
                }
            }
            OptionKind::Size => {
                let (value, unit) = self.size_display(option, &raw);
                (
                    NUMBER,
                    value,
                    unit,
                    option.zero_label.clone().unwrap_or_default(),
                )
            }
            OptionKind::Path | OptionKind::List | OptionKind::Url | OptionKind::Text => {
                (TEXT, raw.clone(), String::new(), String::new())
            }
            OptionKind::ChoiceMap | OptionKind::SharedInt | OptionKind::ZeroToggle => {
                unreachable!("composites are handled above")
            }
        };
        let raw_value = self.settings.value(option);
        let choices: Vec<&Choice> = option
            .choices
            .iter()
            .filter(|choice| {
                !choice.unsafe_choice || self.settings.show_unsafe || choice.value == raw_value
            })
            .collect();
        let reserving = option.name == "file-allocation" && raw_value != "none";
        let warning = if reserving {
            "Can make large downloads freeze your PC. Leave on None unless you know why you need this."
                .to_owned()
        } else {
            option.warning.clone()
        };
        SettingRow {
            name: option.name.clone().into(),
            label: option.label.clone().into(),
            description: option.description.clone().into(),
            kind,
            value: display_value.into(),
            unit: unit.into(),
            placeholder: placeholder.into(),
            choices: strings(choices.iter().map(|choice| choice.label.as_str())),
            choice_values: strings(choices.iter().map(|choice| choice.value.as_str())),
            changed,
            default: display_default(option).into(),
            advanced: option.is_advanced(),
            restart: option.scope == Scope::AfterRestart,
            technical: technical.into(),
            caution: reserving || self.risk_active(option, &raw),
            warning: if reserving {
                warning.into()
            } else if self.risk_active(option, &raw) {
                option.warning.clone().into()
            } else {
                "".into()
            },
            hint: "".into(),
            wide: matches!(
                option.kind,
                OptionKind::Path | OptionKind::List | OptionKind::Url | OptionKind::Text
            ),
            min: option.min.unwrap_or(0) as i32,
            max: option.max.unwrap_or(999_999_999) as i32,
            step: option.step.unwrap_or(1) as i32,
            error: self.row_error_text(&option.name),
            ..row_base()
        }
    }

    fn is_zero_toggle(&self, option: &OptionDef) -> bool {
        option.zero_label.is_some()
            && option.kind == OptionKind::Size
            && option.unit.as_deref() == Some("KB/s")
    }

    fn set_option(&mut self, def: &OptionDef, value: &str) -> Result<Applied, String> {
        let raw = match def.kind {
            OptionKind::Bool => parse_bool(value)?.to_string(),
            OptionKind::Int => parse_int(def, value)?,
            OptionKind::Size => parse_size_input(def, self.settings.value(def), value)?,
            OptionKind::Enum => def
                .choices
                .iter()
                .find(|choice| choice.value == value || choice.label == value)
                .map(|choice| choice.value.clone())
                .ok_or_else(|| "Choose one of the listed values.".to_owned())?,
            OptionKind::Path | OptionKind::List | OptionKind::Url | OptionKind::Text => {
                if rejected_text(value) {
                    return Err("That value contains a character the app can't use.".into());
                }
                value.to_owned()
            }
            OptionKind::ChoiceMap | OptionKind::SharedInt | OptionKind::ZeroToggle => {
                return Err("That setting isn't available.".into())
            }
        };
        let changed = self.settings.value(def) != raw;
        self.settings.set_value(def, raw);
        Ok(Applied {
            changed,
            instant: def.scope == Scope::Instant,
            ..Applied::none()
        })
    }

    fn set_composite(&mut self, def: &OptionDef, value: &str) -> Result<Applied, String> {
        match def.kind {
            OptionKind::ChoiceMap => {
                let before = self.composite_choice(def);
                let choice = def
                    .choices
                    .iter()
                    .find(|choice| choice.value == value)
                    .ok_or_else(|| "Choose one of the listed values.".to_owned())?;
                for (name, raw) in &choice.values {
                    let underlying = settings::find(&self.schema, name)
                        .cloned()
                        .ok_or_else(|| "That setting isn't available.".to_owned())?;
                    self.settings.set_value(&underlying, raw.clone());
                }
                Ok(Applied {
                    changed: self.composite_choice(def) != before,
                    instant: def.scope == Scope::Instant,
                    ..Applied::none()
                })
            }
            OptionKind::SharedInt => {
                let before = self.composite_raw(def);
                let parsed = parse_composite_int(def, value)?;
                for name in &def.options {
                    let underlying = settings::find(&self.schema, name)
                        .cloned()
                        .ok_or_else(|| "That setting isn't available.".to_owned())?;
                    self.settings.set_value(&underlying, parsed.clone());
                }
                Ok(Applied {
                    changed: self.composite_raw(def) != before,
                    instant: def.scope == Scope::Instant,
                    ..Applied::none()
                })
            }
            OptionKind::ZeroToggle => {
                let before = self.composite_raw(def);
                let underlying = def
                    .options
                    .first()
                    .and_then(|name| settings::find(&self.schema, name))
                    .cloned()
                    .ok_or_else(|| "That setting isn't available.".to_owned())?;
                let raw = parse_composite_size(def, value)?;
                self.settings.set_value(&underlying, raw);
                Ok(Applied {
                    changed: self.composite_raw(def) != before,
                    instant: def.scope == Scope::Instant,
                    ..Applied::none()
                })
            }
            _ => Err("That setting isn't available.".into()),
        }
    }

    fn set_enabled(&mut self, base: &str, on: bool) -> Result<Applied, String> {
        let def = settings::find(&self.schema, base)
            .cloned()
            .ok_or_else(|| "That setting isn't available.".to_owned())?;
        let changed_before = self.is_option_changed(&def);
        let raw = if on {
            def.on_value.clone().unwrap_or_else(|| "500K".to_owned())
        } else {
            "0".to_owned()
        };
        if def.kind == OptionKind::ZeroToggle {
            let underlying = def
                .options
                .first()
                .and_then(|name| settings::find(&self.schema, name))
                .cloned()
                .ok_or_else(|| "That setting isn't available.".to_owned())?;
            self.settings.set_value(&underlying, raw);
        } else if def.kind == OptionKind::Size && def.zero_label.is_some() {
            self.settings.set_value(&def, raw);
        } else {
            return Err("That setting isn't available.".into());
        }
        Ok(Applied {
            changed: changed_before != self.is_option_changed(&def),
            instant: def.scope == Scope::Instant,
            ..Applied::none()
        })
    }

    fn is_option_changed(&self, option: &OptionDef) -> bool {
        match option.kind {
            OptionKind::ChoiceMap => self.composite_choice(option) != option.default,
            OptionKind::SharedInt | OptionKind::ZeroToggle => option
                .options
                .iter()
                .chain(option.adjust.iter())
                .any(|name| {
                    settings::find(&self.schema, name)
                        .is_some_and(|def| self.settings.is_changed(def))
                }),
            _ => self.settings.is_changed(option),
        }
    }

    fn composite_choice(&self, _option: &OptionDef) -> String {
        let value = |name: &str| {
            settings::find(&self.schema, name)
                .map(|def| self.settings.value(def) == "true")
                .unwrap_or(false)
        };
        let overwrite = value("allow-overwrite");
        let rename = value("auto-file-renaming");
        if overwrite {
            "replace".to_owned()
        } else if rename {
            "rename".to_owned()
        } else {
            "ask".to_owned()
        }
    }

    fn composite_raw(&self, option: &OptionDef) -> String {
        if let Some(def) = option
            .options
            .first()
            .and_then(|name| settings::find(&self.schema, name))
        {
            self.settings.value(def).to_owned()
        } else {
            self.settings.value(option).to_owned()
        }
    }

    fn composite_default(&self, option: &OptionDef) -> String {
        match option.kind {
            OptionKind::ChoiceMap => option
                .choices
                .iter()
                .find(|choice| choice.value == option.default)
                .map(|choice| choice.label.clone())
                .unwrap_or_else(|| option.default.clone()),
            OptionKind::SharedInt => option.default.clone(),
            OptionKind::ZeroToggle => {
                let bytes = parse_engine_size(&option.default).unwrap_or(0);
                if bytes == 0 {
                    "Off".to_owned()
                } else {
                    let (value, unit) = self.size_display(option, &option.default);
                    format!("{value} {unit}")
                }
            }
            _ => option.default.clone(),
        }
    }

    fn size_display(&self, option: &OptionDef, raw: &str) -> (String, String) {
        let bytes = parse_engine_size(raw).unwrap_or(0);
        match option.unit.as_deref() {
            Some("KB/s") => (format_decimal(bytes as f64 / 1024.0), "KB/s".to_owned()),
            Some(unit @ ("KB" | "MB" | "GB" | "TB")) => {
                let factor = unit_factor(unit).unwrap_or(1.0);
                (format_decimal(bytes as f64 / factor), unit.to_owned())
            }
            Some(unit) => (format_decimal(bytes as f64), unit.to_owned()),
            None => human_size_parts(bytes),
        }
    }

    fn risk_active(&self, option: &OptionDef, raw: &str) -> bool {
        if option.risk.as_deref() != Some("caution") {
            return false;
        }
        match option.name.as_str() {
            "check-certificate" => raw == "false",
            "allow-overwrite" => raw == "true",
            "min-tls-version" => !matches!(raw, "TLSv1.2" | "TLSv1.3"),
            _ => false,
        }
    }

    fn hidden_advanced_matches(&self) -> bool {
        if self.advanced || self.search.trim().is_empty() {
            return false;
        }
        self.schema
            .iter()
            .filter(|option| option.is_advanced())
            .any(|option| {
                self.matches_search(
                    &option.label,
                    &option.description,
                    &format!(
                        "{} {}",
                        option.name,
                        option.technical.as_deref().unwrap_or_default()
                    ),
                )
            })
    }

    fn advanced_hint_row(&self) -> SettingRow {
        SettingRow {
            name: SHOW_ADVANCED_OPTION.into(),
            label: "Found in Advanced settings".into(),
            description: "Turn on Show advanced settings to see this option.".into(),
            kind: ACTION,
            action_label: "Show".into(),
            ..row_base()
        }
    }

    fn row_visible(&self, changed: bool, label: &str, description: &str, extra: &str) -> bool {
        if self.changed_only && !changed {
            return false;
        }
        self.matches_search(label, description, extra)
    }

    fn matches_search(&self, label: &str, description: &str, extra: &str) -> bool {
        let query = self.search.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        label.to_lowercase().contains(&query)
            || description.to_lowercase().contains(&query)
            || extra.to_lowercase().contains(&query)
    }

    fn row_error_text(&self, name: &str) -> slint::SharedString {
        self.errors.get(name).cloned().unwrap_or_default().into()
    }
}

fn empty_snapshot() -> StorageSnapshot {
    StorageSnapshot {
        drive: "".into(),
        total: 0.0,
        free: 0.0,
        read: false,
    }
}

fn push_section(rows: &mut Vec<SettingRow>, name: &str, items: Vec<SettingRow>) {
    if items.is_empty() {
        return;
    }
    rows.push(heading(name));
    rows.extend(items);
}

fn parse_bool(text: &str) -> Result<bool, String> {
    match text.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err("Choose on or off.".into()),
    }
}

fn parse_int(def: &OptionDef, text: &str) -> Result<String, String> {
    let value: i64 = text.trim().parse().map_err(|_| number_range_message(def))?;
    if def.min.is_some_and(|min| value < min) || def.max.is_some_and(|max| value > max) {
        return Err(number_range_message(def));
    }
    Ok(value.to_string())
}

fn parse_composite_int(def: &OptionDef, text: &str) -> Result<String, String> {
    parse_int(def, text)
}

fn parse_size_input(def: &OptionDef, current: &str, text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(size_message(def));
    }
    let (display_value, factor) = if has_size_suffix(text) {
        let bytes = crate::disk::parse_size(text).ok_or_else(|| size_message(def))?;
        (bytes as f64 / 1024.0_f64.max(1.0), 1024.0)
    } else {
        let value: f64 = text.parse().map_err(|_| size_message(def))?;
        let factor = display_factor(def, current);
        (value, factor)
    };
    if def.min.is_some_and(|min| display_value < min as f64)
        || def.max.is_some_and(|max| display_value > max as f64)
    {
        return Err(size_message(def));
    }
    let bytes = (display_value * factor).round().max(0.0) as u64;
    Ok(engine_size(bytes))
}

fn parse_composite_size(def: &OptionDef, text: &str) -> Result<String, String> {
    let current = "0";
    parse_size_input(def, current, text)
}

fn has_size_suffix(text: &str) -> bool {
    text.chars()
        .any(|character| character.is_ascii_alphabetic())
}

fn display_factor(def: &OptionDef, current: &str) -> f64 {
    if let Some(unit) = def.unit.as_deref() {
        return unit_factor(unit).unwrap_or(1.0);
    }
    let bytes = parse_engine_size(current).unwrap_or(0);
    let (_, unit) = human_size_parts(bytes);
    unit_factor(&unit).unwrap_or(1.0)
}

fn unit_factor(unit: &str) -> Option<f64> {
    match unit {
        "B" => Some(1.0),
        "KB" | "KB/s" => Some(1024.0),
        "MB" | "MB/s" => Some(1024.0 * 1024.0),
        "GB" | "GB/s" => Some(1024.0 * 1024.0 * 1024.0),
        "TB" => Some(1024.0 * 1024.0 * 1024.0 * 1024.0),
        _ => None,
    }
}

fn number_range_message(def: &OptionDef) -> String {
    match (def.min, def.max) {
        (Some(min), Some(max)) => format!("Enter a whole number from {min} to {max}."),
        (Some(min), None) => format!("Enter a whole number of {min} or more."),
        (None, Some(max)) => format!("Enter a whole number up to {max}."),
        (None, None) => "Enter a whole number.".to_owned(),
    }
}

fn size_message(def: &OptionDef) -> String {
    let unit = def.unit.as_deref().unwrap_or("");
    let suffix = if unit.is_empty() {
        String::new()
    } else {
        format!(" {unit}")
    };
    match (def.min, def.max) {
        (Some(min), Some(max)) => format!("Enter a number from {min} to {max}{suffix}."),
        (Some(min), None) => format!("Enter a number of {min}{suffix} or more."),
        (None, Some(max)) => format!("Enter a number up to {max}{suffix}."),
        (None, None) => "Enter a number.".to_owned(),
    }
}

fn parse_storage_amount(text: &str) -> Result<u64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Enter a size in GB.".into());
    }
    let bytes = if has_size_suffix(text) {
        crate::disk::parse_size(text).ok_or_else(|| "Enter a size in GB.".to_owned())?
    } else {
        let value: f64 = text.parse().map_err(|_| "Enter a size in GB.".to_owned())?;
        if !value.is_finite() || value < 0.0 {
            return Err("Enter a size in GB.".into());
        }
        (value * GB).round() as u64
    };
    Ok(bytes)
}

/// A whole percentage from 0 to 50. A trailing percent sign is optional.
fn parse_percent(text: &str) -> Option<u8> {
    let text = text.trim();
    let digits = text.strip_suffix('%').unwrap_or(text).trim();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: u8 = digits.parse().ok()?;
    (value <= crate::disk::MAX_KEEP_FREE_PERCENT).then_some(value)
}

fn parse_engine_size(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text == "0" {
        return Some(0);
    }
    crate::disk::parse_size(text)
}

fn engine_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0".to_owned();
    }
    for (factor, suffix) in [
        (1024_u64 * 1024 * 1024, "G"),
        (1024 * 1024, "M"),
        (1024, "K"),
    ] {
        if bytes.is_multiple_of(factor) {
            return format!("{}{suffix}", bytes / factor);
        }
    }
    bytes.to_string()
}

fn human_size_parts(bytes: u64) -> (String, String) {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if value >= 1024.0 {
            value /= 1024.0;
            unit = next;
        } else {
            break;
        }
    }
    (format_decimal(value), unit.to_owned())
}

fn format_decimal(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let rounded = (value * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 0.05 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    }
}

fn check_writable_folder(path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err("That folder isn't there. Choose another one.".into());
    }
    let probe = path.join(format!(".nh-write-{}.tmp", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(probe);
            Ok(())
        }
        Err(_) => Err("That folder can't be written to. Choose another one.".into()),
    }
}

fn middle_path(path: &Path) -> String {
    let text = path.display().to_string();
    let characters: Vec<char> = text.chars().collect();
    // The path field leaves room for about 34 narrow characters after the
    // Browse button, so keep the drive and the last folder visible and let
    // the tooltip carry the full path.
    if characters.len() <= 34 {
        return text;
    }
    let head: String = characters.iter().take(13).collect();
    let tail: String = characters.iter().skip(characters.len() - 20).collect();
    format!("{head}…{tail}")
}

fn heading(name: &str) -> SettingRow {
    SettingRow {
        label: name.to_ascii_uppercase().into(),
        kind: HEADING,
        ..row_base()
    }
}

fn row_base() -> SettingRow {
    SettingRow {
        name: "".into(),
        label: "".into(),
        description: "".into(),
        kind: TEXT,
        value: "".into(),
        choices: empty_strings(),
        choice_values: empty_strings(),
        changed: false,
        default: "".into(),
        advanced: false,
        restart: false,
        caution: false,
        warning: "".into(),
        hint: "".into(),
        wide: false,
        unit: "".into(),
        full_value: "".into(),
        placeholder: "".into(),
        min: 0,
        max: 0,
        step: 1,
        error: "".into(),
        technical: "".into(),
        toggle: false,
        toggle_label: "".into(),
        toggle_name: "".into(),
        action_label: "".into(),
        second_name: "".into(),
        second_value: "".into(),
        second_unit: "".into(),
        second_min: 0,
        second_max: 0,
        second_step: 1,
    }
}

fn strings<I, S>(values: I) -> slint::ModelRc<slint::SharedString>
where
    I: IntoIterator<Item = S>,
    S: Into<slint::SharedString>,
{
    slint::ModelRc::new(slint::VecModel::from(
        values.into_iter().map(Into::into).collect::<Vec<_>>(),
    ))
}

fn empty_strings() -> slint::ModelRc<slint::SharedString> {
    strings(Vec::<&str>::new())
}

fn display_default(option: &OptionDef) -> String {
    match option.kind {
        OptionKind::Bool => {
            if option.default == "true" {
                "On".to_owned()
            } else {
                "Off".to_owned()
            }
        }
        OptionKind::Enum => option
            .choices
            .iter()
            .find(|choice| choice.value == option.default)
            .map(|choice| choice.label.clone())
            .unwrap_or_else(|| option.default.clone()),
        OptionKind::Size => {
            let bytes = parse_engine_size(&option.default).unwrap_or(0);
            match option.unit.as_deref() {
                Some("KB/s") => format!("{} KB/s", format_decimal(bytes as f64 / 1024.0)),
                Some(unit @ ("KB" | "MB" | "GB" | "TB")) => {
                    let factor = unit_factor(unit).unwrap_or(1.0);
                    format!("{} {unit}", format_decimal(bytes as f64 / factor))
                }
                Some(unit) => format!("{} {unit}", format_decimal(bytes as f64)),
                None => {
                    let (value, unit) = human_size_parts(bytes);
                    format!("{value} {unit}")
                }
            }
        }
        _ => option.default.clone(),
    }
}

/// Default folder for a category, mirrored from the settings defaults.
pub fn default_folder(category: &str) -> PathBuf {
    let base = platform::default_download_dir();
    if category == "Other" {
        base
    } else {
        base.join(category)
    }
}

fn rejected_text(value: &str) -> bool {
    value.contains(['\0', '\n', '\r'])
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    fn view() -> SettingsView {
        SettingsView::new(
            settings::load_embedded().expect("schema"),
            Settings::default(),
            true,
            true,
        )
    }

    fn has_banned_term(text: &str) -> bool {
        crate::settings::has_banned_term(text)
    }

    fn every_row(view: &SettingsView) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        for group in view.group_names() {
            rows.extend(view.rows_for_group(group));
        }
        rows
    }

    fn find_row<'a>(rows: &'a [SettingRow], name: &str) -> &'a SettingRow {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("{name} should be listed"))
    }

    fn option<'a>(view: &'a SettingsView, name: &str) -> &'a OptionDef {
        settings::find(&view.schema, name).expect("option")
    }

    #[test]
    fn groups_are_the_six_planned_sections() {
        let view = view();
        let groups: Vec<_> = view
            .groups()
            .into_iter()
            .map(|group| group.name.to_string())
            .collect();
        assert_eq!(
            groups,
            vec![DOWNLOADS, SAVING, NETWORK, BROWSER, APPEARANCE]
        );
        assert!(view.groups().iter().all(|group| group.count as usize >= 3));
        let mut advanced = view;
        advanced.advanced = true;
        let groups = advanced.groups();
        assert_eq!(groups.last().expect("last group").name, ADVANCED);
        assert!(groups.last().expect("advanced").count > 100);
    }

    #[test]
    fn general_mode_hides_advanced_rows_and_terms() {
        let view = view();
        let rows = every_row(&view);
        assert!(rows.iter().all(|row| !row.advanced));
        assert!(rows.iter().all(|row| row.technical.is_empty()));
        for row in &rows {
            for text in [
                row.label.as_str(),
                row.description.as_str(),
                row.warning.as_str(),
                row.hint.as_str(),
                row.default.as_str(),
                row.placeholder.as_str(),
                row.error.as_str(),
                row.action_label.as_str(),
                row.toggle_label.as_str(),
            ] {
                assert!(
                    !has_banned_term(text),
                    "{} shows a technical term: {text}",
                    row.name
                );
            }
            for index in 0..row.choices.row_count() {
                let text = row.choices.row_data(index).expect("choice");
                assert!(
                    !has_banned_term(text.as_str()),
                    "{} shows a technical choice: {text}",
                    row.name
                );
            }
        }
        assert!(!rows.iter().any(|row| row.name == "async-dns"));
        assert!(!rows.iter().any(|row| row.name == "min-tls-version"));
    }

    #[test]
    fn the_advanced_group_has_one_unsafe_switch() {
        let mut view = view();
        view.advanced = true;
        view.group = ADVANCED.into();
        let rows = view.rows();
        assert_eq!(rows.iter().filter(|row| row.name == SHOW_UNSAFE).count(), 1);
        assert!(rows.iter().any(|row| row.name == "file-allocation"));
    }

    #[test]
    fn advanced_mode_lists_every_engine_option_with_a_technical_caption() {
        let mut view = view();
        view.advanced = true;
        view.group = ADVANCED.into();
        let rows = view.rows();
        for option in view.schema.iter().filter(|option| option.is_advanced()) {
            let row = find_row(&rows, &option.name);
            assert!(row.advanced);
            assert_eq!(
                row.technical.as_str(),
                option.technical.as_deref().unwrap_or(&option.name)
            );
        }
    }

    #[test]
    fn search_finds_every_advanced_option_by_name() {
        let mut view = view();
        view.advanced = true;
        for option in view
            .schema
            .iter()
            .filter(|option| option.is_advanced())
            .map(|option| option.name.clone())
            .collect::<Vec<_>>()
        {
            view.search = option.clone();
            let rows = view.rows();
            assert!(
                rows.iter().any(|row| row.name == option),
                "search did not find {option}"
            );
        }
    }

    #[test]
    fn searching_a_technical_term_offers_to_show_advanced() {
        let mut view = view();
        view.search = "TLS".into();
        let rows = view.rows();
        assert!(rows.iter().any(|row| row.name == SHOW_ADVANCED_OPTION));
        assert!(rows
            .iter()
            .all(|row| row.kind == HEADING || row.kind == ACTION));
        for row in rows.iter().filter(|row| row.kind == ACTION) {
            assert!(!has_banned_term(row.label.as_str()));
            assert!(!has_banned_term(row.description.as_str()));
        }

        view.search = "async dns".into();
        assert!(view
            .rows()
            .iter()
            .any(|row| row.name == SHOW_ADVANCED_OPTION));

        view.search = "Downloads at once".into();
        let rows = view.rows();
        assert!(rows
            .iter()
            .any(|row| row.name == "max-concurrent-downloads"));
    }

    #[test]
    fn advanced_switch_controls_the_nav_count_and_rows() {
        let mut view = view();
        assert!(!view.groups().iter().any(|group| group.name == ADVANCED));
        view.advanced = true;
        let advanced_group = view
            .groups()
            .into_iter()
            .find(|group| group.name == ADVANCED)
            .expect("advanced group");
        assert_eq!(
            advanced_group.count as usize,
            view.schema
                .iter()
                .filter(|option| option.is_advanced())
                .count()
                + 1 // the "Show unsafe options" switch
        );
    }

    #[test]
    fn file_exists_choice_maps_to_the_underlying_options() {
        let mut view = view();
        assert!(
            view.set_value("app.if-file-exists", "replace")
                .expect("choice")
                .changed
        );
        assert_eq!(
            view.settings.values.get("allow-overwrite"),
            Some(&"true".to_owned())
        );
        assert_eq!(
            view.settings.values.get("auto-file-renaming"),
            Some(&"false".to_owned())
        );
        assert!(
            view.set_value("app.if-file-exists", "ask")
                .expect("choice")
                .changed
        );
        assert_eq!(
            view.settings.value(option(&view, "allow-overwrite")),
            "false"
        );
        assert_eq!(
            view.settings.values.get("auto-file-renaming"),
            Some(&"false".to_owned())
        );
        view.reset_value("app.if-file-exists").expect("reset");
        assert!(!view.settings.values.contains_key("allow-overwrite"));
        assert!(!view.settings.values.contains_key("auto-file-renaming"));
        assert_eq!(
            view.composite_choice(option(&view, "app.if-file-exists")),
            "rename"
        );
    }

    #[test]
    fn connections_and_automatic_adjustment_share_one_row() {
        let mut view = view();
        assert!(
            view.set_value("app.connections", "8")
                .expect("number")
                .changed
        );
        assert_eq!(view.settings.values.get("split"), Some(&"8".to_owned()));
        assert_eq!(
            view.settings.values.get("max-connection-per-server"),
            Some(&"8".to_owned())
        );
        assert!(
            view.set_value("optimize-concurrent-downloads", "true")
                .expect("switch")
                .changed
        );
        view.group = DOWNLOADS.into();
        let rows = view.rows();
        let row = find_row(&rows, "app.connections");
        assert!(row.toggle);
        assert_eq!(row.toggle_label.as_str(), "Adjust automatically");
        assert_eq!(row.value.as_str(), "8");
        assert_eq!(view.changed_count(), 1);
        view.reset_value("app.connections").expect("reset");
        assert!(!view.settings.values.contains_key("split"));
        assert!(!view
            .settings
            .values
            .contains_key("max-connection-per-server"));
    }

    #[test]
    fn speed_limit_toggles_between_zero_and_a_plain_unit() {
        let mut view = view();
        view.group = DOWNLOADS.into();
        let rows = view.rows();
        let row = find_row(&rows, "app.speed-limit");
        assert!(!row.toggle);
        assert_eq!(row.value.as_str(), "500");
        assert_eq!(row.unit.as_str(), "KB/s");

        assert!(
            view.set_value("app.speed-limit.enabled", "true")
                .expect("toggle")
                .changed
        );
        assert_eq!(
            view.settings.values.get("max-overall-download-limit"),
            Some(&"500K".to_owned())
        );
        let rows = view.rows();
        let row = find_row(&rows, "app.speed-limit");
        assert!(row.toggle);
        assert_eq!(row.value.as_str(), "500");

        assert!(
            view.set_value("app.speed-limit", "1500")
                .expect("number")
                .changed
        );
        assert_eq!(
            view.settings.values.get("max-overall-download-limit"),
            Some(&"1500K".to_owned())
        );
        assert!(
            view.set_value("app.speed-limit.enabled", "false")
                .expect("toggle")
                .changed
        );
        assert_eq!(
            view.settings
                .value(option(&view, "max-overall-download-limit")),
            "0"
        );
    }

    #[test]
    fn units_display_engine_sizes_in_plain_words() {
        let schema = settings::load_embedded().expect("schema");
        let size = settings::find(&schema, "min-split-size").expect("size");
        assert_eq!(engine_size(2 * 1024 * 1024), "2M");
        assert_eq!(format_decimal(20.0), "20");
        assert_eq!(format_decimal(1.5), "1.5");
        assert_eq!(
            parse_size_input(size, "2M", "2").expect("two megabytes"),
            "2M"
        );
        assert_eq!(parse_size_input(size, "0", "512").expect("512 MB"), "512M");

        let speed = settings::find(&schema, "lowest-speed-limit").expect("speed");
        assert_eq!(parse_size_input(speed, "0", "500").expect("speed"), "500K");
        assert_eq!(parse_engine_size("20M"), Some(20 * 1024 * 1024));
        assert_eq!(engine_size(20 * 1024 * 1024), "20M");
    }

    #[test]
    fn invalid_numbers_show_a_plain_inline_message() {
        let mut view = view();
        assert!(view.set_value("max-tries", "many").is_none());
        assert!(view.set_value("max-tries", "999").is_none());
        assert!(view.set_value("max-tries", "7").expect("number").changed);
        assert!(view.set_value("min-split-size", "2MB").is_some());
        assert!(view.set_value("min-split-size", "2 MB").is_some());
        assert!(view.set_value("min-split-size", "2.5M").is_some());
        let message = view
            .try_set_value("timeout", "0")
            .expect_err("zero is below the minimum");
        assert!(message.contains("1"), "{message}");
        assert!(message.contains("600"), "{message}");
    }

    #[test]
    fn changed_filter_and_count_only_use_visible_settings() {
        let mut view = view();
        assert_eq!(view.changed_count(), 0);
        view.set_value("max-tries", "9").expect("number");
        view.set_value("min-tls-version", "TLSv1.1").expect("tls");
        assert_eq!(view.changed_count(), 1);
        view.changed_only = true;
        view.group = NETWORK.into();
        let rows = view.rows();
        assert!(rows.iter().any(|row| row.name == "max-tries"));
        assert!(!rows.iter().any(|row| row.name == "min-tls-version"));
        view.advanced = true;
        assert_eq!(view.changed_count(), 2);
    }

    #[test]
    fn every_group_has_at_least_three_rows_except_the_browser_card() {
        for group in [DOWNLOADS, SAVING, NETWORK, BROWSER, APPEARANCE] {
            let mut view = view();
            view.group = group.to_owned();
            let count = view
                .rows()
                .iter()
                .filter(|row| row.kind != HEADING && row.kind != ACTION)
                .count();
            assert!(
                count >= 3 || (group == BROWSER && view.browser_card_visible()),
                "{group} only has {count} rows"
            );
        }
    }

    #[test]
    fn hiding_unsafe_options_clears_a_whole_file_reservation() {
        let mut view = view();
        view.settings.show_unsafe = true;
        view.set_value("file-allocation", "trunc")
            .expect("unsafe choice");
        let def = settings::find(&view.schema, "file-allocation")
            .expect("option")
            .clone();
        assert_eq!(view.settings.value(&def), "trunc");
        view.set_value(SHOW_UNSAFE, "false").expect("toggle");
        assert_eq!(view.settings.value(&def), "none");

        view.settings.show_unsafe = true;
        view.settings.set_value(&def, "trunc");
        view.reset_value(SHOW_UNSAFE).expect("reset");
        assert_eq!(view.settings.value(&def), "none");
    }

    #[test]
    fn theme_is_one_single_line_choice_row() {
        let mut view = view();
        view.group = APPEARANCE.into();
        let rows = view.rows();
        let row = find_row(&rows, THEME_OPTION);
        assert_eq!(row.kind, CHOICES);
        assert_eq!(row.choices.row_count(), 3);
        assert_eq!(
            row.choices.row_data(0).expect("first").as_str(),
            "Follow system"
        );
        assert_eq!(row.default.as_str(), "Follow system");
        assert!(
            view.set_value(THEME_OPTION, "light")
                .expect("theme")
                .changed
        );
        assert!(!view.dark());
        assert!(view.set_value(THEME_OPTION, "purple").is_none());
    }

    #[test]
    fn certificate_warning_only_shows_while_it_is_off() {
        let mut view = view();
        view.group = NETWORK.into();
        let rows = view.rows();
        let row = find_row(&rows, "check-certificate");
        assert!(!row.caution);
        assert!(row.warning.is_empty());
        view.set_value("check-certificate", "false").expect("off");
        let rows = view.rows();
        let row = find_row(&rows, "check-certificate");
        assert!(row.caution);
        assert!(row.warning.contains("invalid certificate"));
        view.reset_value("check-certificate").expect("reset");
        let rows = view.rows();
        let row = find_row(&rows, "check-certificate");
        assert!(!row.caution);
    }

    #[test]
    fn free_space_rows_pair_amount_and_share_with_a_live_preview() {
        let mut view = view();
        view.set_storage(storage("C:", 500, 37), storage("D:", 2000, 1024));
        view.group = SAVING.into();
        let rows = view.rows();
        let row = find_row(&rows, KEEP_FREE_SYSTEM);
        assert_eq!(row.kind, PAIR);
        assert!(row.label.as_str().contains("(C:)"));
        assert_eq!(row.value.as_str(), "10");
        assert_eq!(row.unit.as_str(), "GB");
        assert_eq!(row.second_value.as_str(), "10");
        assert_eq!(row.second_unit.as_str(), "%");
        assert_eq!(
            row.hint.as_str(),
            "On C: (500 GB) this keeps 50 GB free · 37 GB free now"
        );

        let applied = view.set_value(KEEP_FREE_SYSTEM, "20").expect("size");
        assert!(applied.changed);
        assert_eq!(view.settings.keep_free_system, 20 * 1024 * 1024 * 1024);
        assert!(
            view.set_value(KEEP_FREE_SYSTEM_PERCENT, "20")
                .expect("percent")
                .changed
        );
        assert_eq!(view.settings.keep_free_system_percent, 20);
        assert!(view.try_set_value(KEEP_FREE_SYSTEM_PERCENT, "51").is_err());
        let rows = view.rows();
        let row = find_row(&rows, KEEP_FREE_SYSTEM);
        assert_eq!(row.value.as_str(), "20");
        assert_eq!(row.second_value.as_str(), "20");
    }

    #[test]
    fn tiny_windows_floor_warns_but_is_allowed() {
        let mut view = view();
        view.set_storage(storage("C:", 500, 37), storage("D:", 2000, 1000));
        assert!(view.set_value(KEEP_FREE_SYSTEM, "1").is_some());
        assert!(view.set_value(KEEP_FREE_SYSTEM_PERCENT, "0").is_some());
        assert!(view.system_floor_warning());
        view.group = SAVING.into();
        let rows = view.rows();
        let row = find_row(&rows, KEEP_FREE_SYSTEM);
        assert!(row.caution);
        assert_eq!(row.warning.as_str(), WINDOWS_FLOOR_WARNING_TEXT);
        assert_eq!(view.settings.keep_free_system_percent, 0);
    }

    #[test]
    fn folders_are_browsable_resettable_and_validated() {
        let mut view = view();
        let new_folder = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join("docs");
        std::fs::create_dir_all(&new_folder).expect("test folder");
        let value = new_folder.display().to_string();
        let applied = view
            .set_value(&format!("{FOLDER_PREFIX}Documents"), &value)
            .expect("folder");
        assert!(applied.changed);
        assert_eq!(view.settings.folder_for("Documents"), new_folder);
        view.group = SAVING.into();
        let rows = view.rows();
        let row = find_row(&rows, &format!("{FOLDER_PREFIX}Documents"));
        assert_eq!(row.kind, PATH);
        assert_eq!(row.full_value.as_str(), value);
        assert!(row.changed);

        let missing = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join("not-created-yet");
        let error = view
            .try_set_value(
                &format!("{FOLDER_PREFIX}Documents"),
                &missing.display().to_string(),
            )
            .expect_err("missing folder");
        assert!(error.contains("isn't there"));
        assert!(
            view.reset_value(&format!("{FOLDER_PREFIX}Documents"))
                .expect("reset")
                .changed
        );
        assert_eq!(
            view.settings.folder_for("Documents"),
            default_folder("Documents")
        );
    }

    #[test]
    fn long_paths_keep_the_start_and_last_folder() {
        let path = std::path::Path::new(r"C:\Users\Sadik Pranto\Downloads\NH Downloader\Documents");
        let text = middle_path(path);
        assert!(text.contains('…'));
        assert!(text.starts_with("C:\\Users"));
        assert!(text.ends_with("Documents"));
        assert!(text.chars().count() <= 34);
        let short = std::path::Path::new(r"C:\Downloads");
        assert_eq!(middle_path(short), r"C:\Downloads");
    }

    #[test]
    fn inline_errors_are_attached_to_the_row_and_cleared_after_a_good_value() {
        let mut view = view();
        let message = view.try_set_value("max-tries", "0").expect_err("bad");
        view.report_error("max-tries", message);
        view.group = NETWORK.into();
        let rows = view.rows();
        let row = find_row(&rows, "max-tries");
        assert!(!row.error.is_empty());
        assert!(view.set_value("max-tries", "8").is_some());
        assert!(view.row_error("max-tries").is_none());
    }

    #[test]
    fn restart_rows_show_a_tag_and_the_banner() {
        let mut view = view();
        assert!(!view.restart_needed());
        view.set_value("min-tls-version", "TLSv1.3").expect("valid");
        assert!(view.restart_needed());
        view.advanced = true;
        view.group = ADVANCED.into();
        let rows = view.rows();
        let row = find_row(&rows, "min-tls-version");
        assert!(row.restart);
        assert_eq!(row.label.as_str(), "Minimum TLS version");
        view.reset_value("min-tls-version").expect("reset");
        assert!(!view.restart_needed());
    }

    #[test]
    fn advanced_risk_warning_only_shows_while_the_risky_value_is_active() {
        let mut view = view();
        view.advanced = true;
        view.group = ADVANCED.into();
        let rows = view.rows();
        let row = find_row(&rows, "min-tls-version");
        assert!(!row.caution);
        view.set_value("min-tls-version", "TLSv1.1").expect("old");
        let rows = view.rows();
        let row = find_row(&rows, "min-tls-version");
        assert!(row.caution);
        assert!(row.warning.contains("less safe"));
        view.set_value("min-tls-version", "TLSv1.2").expect("safe");
        let rows = view.rows();
        assert!(!find_row(&rows, "min-tls-version").caution);
    }

    #[test]
    fn engine_option_lists_skip_composites_but_keep_advanced_choices() {
        let view = view();
        let instant = view.settings.instant_options(&view.schema);
        assert!(instant
            .iter()
            .any(|(name, _)| name == "max-overall-download-limit"));
        assert!(!instant.iter().any(|(name, _)| name.starts_with("app.")));
        let per_download = view.settings.each_download_options(&view.schema);
        assert!(per_download.iter().any(|(name, _)| name == "split"));
        assert!(!per_download
            .iter()
            .any(|(name, _)| name.starts_with("app.")));
        assert!(!per_download
            .iter()
            .any(|(name, _)| name == "file-allocation"));
    }

    #[test]
    fn all_defaults_are_valid_and_the_ten_theme_is_the_system_choice() {
        let view = view();
        assert_eq!(view.settings.theme, ThemeChoice::System);
        assert!(view.settings.show_saved);
        assert_eq!(view.settings.show_advanced, view.advanced);
    }

    fn storage(drive: &str, total_gb: u64, free_gb: u64) -> StorageSnapshot {
        const GIB: u64 = 1024 * 1024 * 1024;
        StorageSnapshot {
            drive: drive.into(),
            total: (total_gb * GIB) as f32,
            free: (free_gb * GIB) as f32,
            read: true,
        }
    }
}
