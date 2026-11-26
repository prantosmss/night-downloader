//! Turns the option schema and saved settings into rows for the generated
//! settings screen. Pure data logic: no Slint calls, so it is easy to test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::platform;
use crate::settings::{self, OptionDef, OptionKind, Scope, Settings, ThemeChoice};
use crate::{GroupRow, SettingRow};

/// The first group in the rail: every visible row, grouped by section.
pub const ALL: &str = "All settings";
pub const APPEARANCE: &str = "Appearance";
pub const BROWSER: &str = "Browser";
pub const FOLDERS: &str = "Folders";
pub const STORAGE: &str = "Storage";
/// App-level rows. They use names no schema option can have.
pub const THEME_OPTION: &str = "app.theme";
pub const MOTION_OPTION: &str = "app.reduce-motion";
pub const BROWSER_OPTION: &str = "app.browser-extension";
pub const KEEP_FREE_SYSTEM: &str = "app.keep-free-system";
pub const KEEP_FREE_OTHER: &str = "app.keep-free-other";
pub const PARTIAL_FOLDER: &str = "app.partial-folder";
pub const FOLDER_PREFIX: &str = "folder.";

const THEME_LABELS: [&str; 3] = ["Like Windows", "Dark", "Light"];
const THEME_VALUES: [&str; 3] = ["system", "dark", "light"];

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
    /// Selected rail group name, or [`ALL`].
    pub group: String,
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
            .filter(|option| option.scope == Scope::AfterRestart)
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
            group: ALL.to_owned(),
            system_dark,
            system_animations,
        }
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

    /// How many settings differ from their defaults. Used by the Changed chip.
    pub fn changed_count(&self) -> usize {
        self.schema
            .iter()
            .filter(|option| self.settings.is_changed(option))
            .count()
            + usize::from(self.settings.theme != ThemeChoice::System)
            + usize::from(self.settings.reduce_motion)
            + usize::from(
                self.settings.keep_free_system != crate::disk::DEFAULT_SYSTEM_FLOOR
                    || self.settings.keep_free_other != crate::disk::DEFAULT_OTHER_FLOOR,
            )
            + usize::from(!self.settings.partial_folder.as_os_str().is_empty())
            + self
                .settings
                .categories
                .iter()
                .filter(|category| category.folder != default_folder(&category.name))
                .count()
    }

    /// Row list for the selected group. In the "all" view each section starts
    /// with a heading row.
    pub fn rows(&self) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        if self.group == ALL {
            for category in self.schema_categories() {
                let defs = self.visible_defs(Some(category.as_str()));
                if defs.is_empty() {
                    continue;
                }
                rows.push(heading(&category));
                rows.extend(defs.into_iter().map(|def| self.def_row(def)));
            }
            let appearance = self.appearance_rows();
            if !appearance.is_empty() {
                rows.push(heading(APPEARANCE));
                rows.extend(appearance);
            }
            let browser = self.browser_rows();
            if !browser.is_empty() {
                rows.push(heading(BROWSER));
                rows.extend(browser);
            }
            let storage = self.storage_rows();
            if !storage.is_empty() {
                rows.push(heading(STORAGE));
                rows.extend(storage);
            }
            let folders = self.folder_rows();
            if !folders.is_empty() {
                rows.push(heading(FOLDERS));
                rows.extend(folders);
            }
        } else if self.group == APPEARANCE {
            rows.extend(self.appearance_rows());
        } else if self.group == BROWSER {
            rows.extend(self.browser_rows());
        } else if self.group == STORAGE {
            rows.extend(self.storage_rows());
        } else if self.group == FOLDERS {
            rows.extend(self.folder_rows());
        } else {
            rows.extend(
                self.visible_defs(Some(self.group.as_str()))
                    .into_iter()
                    .map(|def| self.def_row(def)),
            );
        }
        rows
    }

    /// Rail entries with the number of visible rows in each group. Empty
    /// groups are hidden so search and the "Changed" filter stay tidy.
    pub fn groups(&self) -> Vec<GroupRow> {
        let mut groups = Vec::new();
        let all_count = self
            .schema_categories()
            .iter()
            .map(|category| self.visible_defs(Some(category.as_str())).len())
            .sum::<usize>()
            + self.appearance_rows().len()
            + self.browser_rows().len()
            + self.storage_rows().len()
            + self.folder_rows().len();
        groups.push(GroupRow {
            name: ALL.into(),
            count: all_count as i32,
        });
        for category in self.schema_categories() {
            let count = self.visible_defs(Some(category.as_str())).len();
            if count > 0 {
                groups.push(GroupRow {
                    name: category.into(),
                    count: count as i32,
                });
            }
        }
        let appearance = self.appearance_rows().len();
        if appearance > 0 {
            groups.push(GroupRow {
                name: APPEARANCE.into(),
                count: appearance as i32,
            });
        }
        let browser = self.browser_rows().len();
        if browser > 0 {
            groups.push(GroupRow {
                name: BROWSER.into(),
                count: browser as i32,
            });
        }
        let storage = self.storage_rows().len();
        if storage > 0 {
            groups.push(GroupRow {
                name: STORAGE.into(),
                count: storage as i32,
            });
        }
        let folders = self.folder_rows().len();
        if folders > 0 {
            groups.push(GroupRow {
                name: FOLDERS.into(),
                count: folders as i32,
            });
        }
        groups
    }

    /// Pick a group by its rail index. `-1` means the all view.
    pub fn select_group(&mut self, groups: &[GroupRow], index: i32) {
        if index < 0 {
            self.group = ALL.to_owned();
            return;
        }
        if let Some(group) = groups.get(index as usize) {
            self.group = group.name.to_string();
        }
    }

    /// Fall back to the all view when the current group is no longer listed.
    pub fn normalize_group(&mut self, groups: &[GroupRow]) {
        if !groups.iter().any(|group| group.name == self.group) {
            self.group = ALL.to_owned();
        }
    }

    /// Empty-state action: drop every filter so the list has content again.
    pub fn clear_filters(&mut self) {
        self.search.clear();
        self.changed_only = false;
        self.group = ALL.to_owned();
    }

    /// The selected rail index, always valid for `groups`.
    pub fn selected_group(&self, groups: &[GroupRow]) -> i32 {
        groups
            .iter()
            .position(|group| group.name == self.group)
            .map(|index| index as i32)
            .unwrap_or(0)
    }

    /// Apply one edited value. Returns None when the value is not acceptable.
    pub fn set_value(&mut self, name: &str, value: &str) -> Option<Applied> {
        let value = value.trim();
        if name == THEME_OPTION {
            let theme = match value {
                "system" => ThemeChoice::System,
                "dark" => ThemeChoice::Dark,
                "light" => ThemeChoice::Light,
                _ => return None,
            };
            let changed = self.settings.theme != theme;
            self.settings.theme = theme;
            return Some(Applied {
                changed,
                theme: changed,
                ..Applied::none()
            });
        }
        if name == MOTION_OPTION {
            let reduce = match value {
                "true" => true,
                "false" => false,
                _ => return None,
            };
            let changed = self.settings.reduce_motion != reduce;
            self.settings.reduce_motion = reduce;
            return Some(Applied {
                changed,
                motion: changed,
                ..Applied::none()
            });
        }
        if let Some(category) = name.strip_prefix(FOLDER_PREFIX) {
            if value.is_empty() || rejected_text(value) {
                return None;
            }
            self.settings.category(category)?;
            let folder = PathBuf::from(value);
            if std::fs::create_dir_all(&folder).is_err() {
                return None;
            }
            let changed = self.settings.folder_for(category) != folder;
            self.settings.set_category_folder(category, folder);
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == KEEP_FREE_SYSTEM || name == KEEP_FREE_OTHER {
            let bytes = crate::disk::parse_size(value)?;
            if bytes == 0 {
                return None;
            }
            let changed = if name == KEEP_FREE_SYSTEM {
                let changed = self.settings.keep_free_system != bytes;
                self.settings.keep_free_system = bytes;
                changed
            } else {
                let changed = self.settings.keep_free_other != bytes;
                self.settings.keep_free_other = bytes;
                changed
            };
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        if name == PARTIAL_FOLDER {
            if value.is_empty() {
                let changed = !self.settings.partial_folder.as_os_str().is_empty();
                self.settings.partial_folder = PathBuf::new();
                return Some(Applied {
                    changed,
                    ..Applied::none()
                });
            }
            if rejected_text(value) {
                return None;
            }
            let folder = PathBuf::from(value);
            if std::fs::create_dir_all(&folder).is_err() {
                return None;
            }
            let changed = self.settings.partial_folder != folder;
            self.settings.partial_folder = folder;
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }

        let def = settings::find(&self.schema, name)?.clone();
        if !valid_value(&def, value) {
            return None;
        }
        let changed = self.settings.value(&def) != value;
        self.settings.set_value(&def, value);
        Some(Applied {
            changed,
            instant: def.scope == Scope::Instant,
            ..Applied::none()
        })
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
        if let Some(category) = name.strip_prefix(FOLDER_PREFIX) {
            self.settings.category(category)?;
            let folder = default_folder(category);
            if std::fs::create_dir_all(&folder).is_err() {
                return None;
            }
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
        if name == PARTIAL_FOLDER {
            let changed = !self.settings.partial_folder.as_os_str().is_empty();
            self.settings.partial_folder = PathBuf::new();
            return Some(Applied {
                changed,
                ..Applied::none()
            });
        }
        let def = settings::find(&self.schema, name)?.clone();
        let changed = self.settings.is_changed(&def);
        self.settings.reset(&def);
        Some(Applied {
            changed,
            instant: def.scope == Scope::Instant,
            ..Applied::none()
        })
    }

    fn schema_categories(&self) -> Vec<String> {
        let mut categories = Vec::new();
        for option in &self.schema {
            if !categories.iter().any(|known| known == &option.category) {
                categories.push(option.category.clone());
            }
        }
        categories
    }

    fn visible_defs(&self, category: Option<&str>) -> Vec<&OptionDef> {
        self.schema
            .iter()
            .filter(|option| category.is_none_or(|name| option.category.as_str() == name))
            .filter(|option| self.def_visible(option))
            .collect()
    }

    fn def_visible(&self, option: &OptionDef) -> bool {
        if option.advanced && !self.advanced {
            return false;
        }
        if self.changed_only && !self.settings.is_changed(option) {
            return false;
        }
        let mut extra = option.category.clone();
        if self.advanced {
            extra.push(' ');
            extra.push_str(&option.name);
        }
        self.matches_search(&option.label, &option.description, &extra)
    }

    fn appearance_rows(&self) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        let theme_changed = self.settings.theme != ThemeChoice::System;
        if (!self.changed_only || theme_changed)
            && self.matches_search(
                "Theme",
                "Match Windows or always use dark or light.",
                "appearance colours colors",
            )
        {
            rows.push(SettingRow {
                name: THEME_OPTION.into(),
                label: "Theme".into(),
                description: "Match Windows or always use dark or light.".into(),
                kind: 2,
                value: match self.settings.theme {
                    ThemeChoice::System => "system",
                    ThemeChoice::Dark => "dark",
                    ThemeChoice::Light => "light",
                }
                .into(),
                choices: strings(THEME_LABELS),
                choice_values: strings(THEME_VALUES),
                changed: theme_changed,
                default: "Like Windows".into(),
                advanced: false,
                restart: false,
                caution: false,
                warning: "".into(),
                wide: false,
            });
        }
        if (!self.changed_only || self.settings.reduce_motion)
            && self.matches_search("Reduce motion", "Turn off animated transitions.", "")
        {
            rows.push(SettingRow {
                name: MOTION_OPTION.into(),
                label: "Reduce motion".into(),
                description: "Turn off animated transitions.".into(),
                kind: 0,
                value: if self.settings.reduce_motion {
                    "true"
                } else {
                    "false"
                }
                .into(),
                choices: empty_strings(),
                choice_values: empty_strings(),
                changed: self.settings.reduce_motion,
                default: "Off".into(),
                advanced: false,
                restart: false,
                caution: false,
                warning: "".into(),
                wide: false,
            });
        }
        rows
    }

    fn browser_rows(&self) -> Vec<SettingRow> {
        if self.changed_only {
            return Vec::new();
        }
        if !self.matches_search(
            "Browser extension",
            "Send downloads from Chrome, Edge, Brave or Firefox to NH Downloader.",
            "browser chrome edge brave firefox connect add-on addon",
        ) {
            return Vec::new();
        }
        vec![SettingRow {
            name: BROWSER_OPTION.into(),
            label: "Browser extension".into(),
            description: "Send downloads from Chrome, Edge, Brave or Firefox to NH Downloader."
                .into(),
            kind: 4,
            value: "".into(),
            choices: empty_strings(),
            choice_values: empty_strings(),
            changed: false,
            default: "".into(),
            advanced: false,
            restart: false,
            caution: false,
            warning: "".into(),
            wide: false,
        }]
    }

    fn storage_rows(&self) -> Vec<SettingRow> {
        let mut rows = Vec::new();
        let system_changed = self.settings.keep_free_system != crate::disk::DEFAULT_SYSTEM_FLOOR;
        if (!self.changed_only || system_changed)
            && self.matches_search(
                "Space kept free on the Windows drive",
                "The larger of this and 10% of the drive stays free.",
                "disk storage system free space C:",
            )
        {
            rows.push(SettingRow {
                name: KEEP_FREE_SYSTEM.into(),
                label: "Space kept free on the Windows drive".into(),
                description: "The larger of this and 10% of the drive stays free.".into(),
                kind: 1,
                value: crate::disk::size_text(self.settings.keep_free_system).into(),
                choices: empty_strings(),
                choice_values: empty_strings(),
                changed: system_changed,
                default: crate::disk::size_text(crate::disk::DEFAULT_SYSTEM_FLOOR).into(),
                advanced: false,
                restart: false,
                caution: false,
                warning: "".into(),
                wide: false,
            });
        }
        let other_changed = self.settings.keep_free_other != crate::disk::DEFAULT_OTHER_FLOOR;
        if (!self.changed_only || other_changed)
            && self.matches_search(
                "Space kept free on other drives",
                "The larger of this and 2% of the drive stays free.",
                "disk storage free space other drives",
            )
        {
            rows.push(SettingRow {
                name: KEEP_FREE_OTHER.into(),
                label: "Space kept free on other drives".into(),
                description: "The larger of this and 2% of the drive stays free.".into(),
                kind: 1,
                value: crate::disk::size_text(self.settings.keep_free_other).into(),
                choices: empty_strings(),
                choice_values: empty_strings(),
                changed: other_changed,
                default: crate::disk::size_text(crate::disk::DEFAULT_OTHER_FLOOR).into(),
                advanced: false,
                restart: false,
                caution: false,
                warning: "".into(),
                wide: false,
            });
        }
        let partial_changed = !self.settings.partial_folder.as_os_str().is_empty();
        if (!self.changed_only || partial_changed)
            && self.matches_search(
                "Folder for unfinished files",
                "Where files are written until they finish. Empty keeps them beside the finished file.",
                "unfinished partial temporary storage folder",
            )
        {
            rows.push(SettingRow {
                name: PARTIAL_FOLDER.into(),
                label: "Folder for unfinished files".into(),
                description:
                    "Where files are written until they finish. Empty keeps them beside the finished file."
                        .into(),
                kind: 1,
                value: self.settings.partial_folder.display().to_string().into(),
                choices: empty_strings(),
                choice_values: empty_strings(),
                changed: partial_changed,
                default: "Same folder as the finished file".into(),
                advanced: false,
                restart: false,
                caution: false,
                warning: "".into(),
                wide: true,
            });
        }
        rows
    }

    fn folder_rows(&self) -> Vec<SettingRow> {
        self.settings
            .categories
            .iter()
            .filter(|category| {
                let changed = category.folder != default_folder(&category.name);
                if self.changed_only && !changed {
                    return false;
                }
                let folder = category.folder.display().to_string();
                self.matches_search(
                    &category.name,
                    "New downloads of this type are saved here.",
                    &folder,
                )
            })
            .map(|category| SettingRow {
                name: format!("{FOLDER_PREFIX}{}", category.name).into(),
                label: category.name.clone().into(),
                description: "New downloads of this type are saved here.".into(),
                kind: 1,
                value: category.folder.display().to_string().into(),
                choices: empty_strings(),
                choice_values: empty_strings(),
                changed: category.folder != default_folder(&category.name),
                default: default_folder(&category.name).display().to_string().into(),
                advanced: false,
                restart: false,
                caution: false,
                warning: "".into(),
                wide: true,
            })
            .collect()
    }

    fn def_row(&self, option: &OptionDef) -> SettingRow {
        let kind = match option.kind {
            OptionKind::Bool => 0,
            OptionKind::Enum if !option.choices.is_empty() => 2,
            _ => 1,
        };
        SettingRow {
            name: option.name.clone().into(),
            label: option.label.clone().into(),
            description: option.description.clone().into(),
            kind,
            value: self.settings.value(option).to_owned().into(),
            choices: strings(option.choices.iter().map(|choice| choice.label.as_str())),
            choice_values: strings(option.choices.iter().map(|choice| choice.value.as_str())),
            changed: self.settings.is_changed(option),
            default: display_default(option).into(),
            advanced: option.advanced,
            restart: option.scope == Scope::AfterRestart,
            caution: option.risk.as_deref() == Some("caution"),
            warning: option.warning.clone().into(),
            wide: matches!(
                option.kind,
                OptionKind::Path | OptionKind::List | OptionKind::Url | OptionKind::Text
            ),
        }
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
}

fn heading(name: &str) -> SettingRow {
    SettingRow {
        name: "".into(),
        label: name.to_ascii_uppercase().into(),
        description: "".into(),
        kind: 3,
        value: "".into(),
        choices: empty_strings(),
        choice_values: empty_strings(),
        changed: false,
        default: "".into(),
        advanced: false,
        restart: false,
        caution: false,
        warning: "".into(),
        wide: false,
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

/// Values the download component can accept without surprising it. Text,
/// links, paths and lists are only checked for control characters.
pub fn valid_value(option: &OptionDef, value: &str) -> bool {
    if rejected_text(value) {
        return false;
    }
    match option.kind {
        OptionKind::Bool => value == "true" || value == "false",
        OptionKind::Int => {
            !value.is_empty()
                && value.bytes().all(|byte| byte.is_ascii_digit())
                && value.parse::<u64>().is_ok()
        }
        OptionKind::Size => valid_size(value),
        OptionKind::Enum => {
            option.choices.iter().any(|choice| choice.value == value)
                || (option.choices.is_empty() && !value.is_empty())
        }
        OptionKind::Path | OptionKind::List | OptionKind::Url | OptionKind::Text => true,
    }
}

fn valid_size(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    let digits = value
        .strip_suffix(['K', 'M', 'G'])
        .or_else(|| value.strip_suffix(['k', 'm', 'g']))
        .unwrap_or(value);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn rejected_text(value: &str) -> bool {
    value.contains(['\0', '\n', '\r'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> SettingsView {
        SettingsView::new(
            settings::load_embedded().expect("schema"),
            Settings::default(),
            true,
            true,
        )
    }

    fn kinds(rows: &[SettingRow]) -> Vec<(String, i32)> {
        rows.iter()
            .filter(|row| row.kind != 3)
            .map(|row| (row.name.to_string(), row.kind))
            .collect()
    }

    #[test]
    fn default_view_hides_advanced_options() {
        let view = view();
        let rows = view.rows();
        assert!(rows.iter().all(|row| !row.advanced));
        assert!(!rows.iter().any(|row| row.name == "async-dns"));
        let mut advanced = view;
        advanced.advanced = true;
        let rows = advanced.rows();
        assert!(rows.iter().any(|row| row.name == "async-dns"));
    }

    #[test]
    fn technical_names_are_only_searchable_in_advanced_mode() {
        let mut view = view();
        view.search = "async-dns".into();
        assert!(view.rows().is_empty());
        view.advanced = true;
        assert!(!view.rows().is_empty());
    }

    #[test]
    fn groups_list_every_visible_section() {
        let view = view();
        let groups = view.groups();
        assert_eq!(groups[0].name, ALL);
        assert!(groups
            .iter()
            .any(|group| group.name == "Speed & connections"));
        assert!(groups.iter().any(|group| group.name == APPEARANCE));
        assert!(groups.iter().any(|group| group.name == BROWSER));
        assert!(groups.iter().any(|group| group.name == STORAGE));
        assert!(groups.iter().any(|group| group.name == FOLDERS));
        assert!(groups.iter().all(|group| group.count >= 0));
    }

    #[test]
    fn browser_extension_is_an_action_row() {
        let mut view = view();
        view.group = BROWSER.into();
        let rows = view.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, BROWSER_OPTION);
        assert_eq!(rows[0].kind, 4);
        view.changed_only = true;
        assert!(view.rows().is_empty());
    }

    #[test]
    fn rows_use_a_control_for_each_value_type() {
        let mut view = view();
        view.group = "Speed & connections".into();
        let rows = view.rows();
        let by_name: Vec<_> = kinds(&rows);
        assert!(by_name
            .iter()
            .any(|(name, kind)| name == "max-concurrent-downloads" && *kind == 1));
        assert!(by_name
            .iter()
            .any(|(name, kind)| name == "optimize-concurrent-downloads" && *kind == 0));
        view.group = "Disk space".into();
        let rows = view.rows();
        assert!(kinds(&rows)
            .iter()
            .any(|(name, kind)| name == "disk-cache" && *kind == 1));
    }

    #[test]
    fn changed_count_matches_the_visible_kind_of_change() {
        let mut view = view();
        assert_eq!(view.changed_count(), 0);
        view.set_value("max-tries", "9").expect("number");
        view.set_value(THEME_OPTION, "light").expect("theme");
        assert_eq!(view.changed_count(), 2);
        view.reset_value("max-tries").expect("reset");
        assert_eq!(view.changed_count(), 1);
    }

    #[test]
    fn changed_filter_keeps_only_real_changes() {
        let mut view = view();
        view.changed_only = true;
        assert!(view.rows().is_empty());
        let def = settings::find(&view.schema, "max-tries")
            .expect("option")
            .clone();
        view.settings.set_value(&def, "9");
        let rows = view.rows();
        assert!(rows.iter().any(|row| row.name == "max-tries"));
        assert!(rows
            .iter()
            .all(|row| row.name == "max-tries" || row.kind == 3));
    }

    #[test]
    fn theme_follows_the_system_until_changed() {
        let mut view = view();
        assert!(view.dark());
        assert!(view.motion());
        assert!(
            view.set_value(THEME_OPTION, "light")
                .expect("theme")
                .changed
        );
        assert!(!view.dark());
        assert!(view.set_value(THEME_OPTION, "purple").is_none());
        assert!(
            view.set_value(MOTION_OPTION, "true")
                .expect("motion")
                .motion
        );
        assert!(!view.motion());
    }

    #[test]
    fn invalid_numbers_are_rejected() {
        let mut view = view();
        assert!(view.set_value("max-tries", "many").is_none());
        assert!(view.set_value("max-tries", "").is_none());
        assert!(view.set_value("max-tries", "7").expect("number").changed);
        assert!(view.set_value("min-split-size", "2M").is_some());
        assert!(view.set_value("min-split-size", "2MB").is_none());
    }

    #[test]
    fn reset_restores_the_schema_default() {
        let mut view = view();
        view.set_value("max-tries", "12").expect("valid");
        assert!(view
            .settings
            .is_changed(settings::find(&view.schema, "max-tries").expect("option")));
        let applied = view.reset_value("max-tries").expect("reset");
        assert!(applied.changed);
        assert!(!view
            .settings
            .is_changed(settings::find(&view.schema, "max-tries").expect("option")));
    }

    #[test]
    fn folders_are_editable_and_resettable() {
        let mut view = view();
        let new_folder = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join("docs");
        let value = new_folder.display().to_string();
        let applied = view
            .set_value(&format!("{FOLDER_PREFIX}Documents"), &value)
            .expect("folder");
        assert!(applied.changed);
        assert_eq!(view.settings.folder_for("Documents"), new_folder);
        let applied = view
            .reset_value(&format!("{FOLDER_PREFIX}Documents"))
            .expect("reset");
        assert!(applied.changed);
        assert_eq!(
            view.settings.folder_for("Documents"),
            default_folder("Documents")
        );
        assert!(view
            .set_value(&format!("{FOLDER_PREFIX}Nope"), &value)
            .is_none());
    }

    #[test]
    fn restart_options_raise_the_banner_until_reverted() {
        let mut view = view();
        assert!(!view.restart_needed());
        view.set_value("min-tls-version", "TLSv1.3").expect("valid");
        assert!(view.restart_needed());
        view.reset_value("min-tls-version").expect("reset");
        assert!(!view.restart_needed());
    }

    #[test]
    fn default_labels_are_friendly() {
        let schema = settings::load_embedded().expect("schema");
        let bool_option = settings::find(&schema, "check-certificate").expect("bool");
        assert_eq!(display_default(bool_option), "On");
        let number = settings::find(&schema, "max-concurrent-downloads").expect("number");
        assert_eq!(display_default(number), "5");
    }

    #[test]
    fn storage_rows_control_the_floors_and_the_unfinished_folder() {
        let mut view = view();
        view.group = STORAGE.into();
        let rows = view.rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, KEEP_FREE_SYSTEM);
        assert_eq!(rows[0].value, "10 GB");
        assert_eq!(rows[1].name, KEEP_FREE_OTHER);
        assert_eq!(rows[2].name, PARTIAL_FOLDER);

        let applied = view.set_value(KEEP_FREE_SYSTEM, "20 GB").expect("size");
        assert!(applied.changed);
        assert_eq!(view.settings.keep_free_system, 20 * 1024 * 1024 * 1024);
        assert!(view.set_value(KEEP_FREE_SYSTEM, "none").is_none());
        assert!(view.set_value(KEEP_FREE_SYSTEM, "0").is_none());
        view.reset_value(KEEP_FREE_SYSTEM).expect("reset");
        assert_eq!(
            view.settings.keep_free_system,
            crate::disk::DEFAULT_SYSTEM_FLOOR
        );

        let folder = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join("unfinished");
        let value = folder.display().to_string();
        assert!(
            view.set_value(PARTIAL_FOLDER, &value)
                .expect("folder")
                .changed
        );
        assert_eq!(view.settings.partial_folder, folder);
        assert!(view.set_value(PARTIAL_FOLDER, "").expect("reset").changed);
        assert!(view.settings.partial_folder.as_os_str().is_empty());
    }

    #[test]
    fn defaults_are_valid_values() {
        for option in settings::load_embedded().expect("schema") {
            assert!(
                valid_value(&option, &option.default),
                "{} has an invalid default",
                option.name
            );
        }
    }
}
