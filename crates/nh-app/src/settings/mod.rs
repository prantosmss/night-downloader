//! Option schema that drives the generated settings screens.
//! Every option has a friendly label and description; internal names are never shown by default.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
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
}

/// When a change takes effect.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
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
    #[serde(default)]
    pub choices: Vec<Choice>,
}

pub fn load_embedded() -> anyhow::Result<Vec<OptionDef>> {
    let raw = include_str!("../../../../data/aria2-options.json");
    Ok(serde_json::from_str(raw)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_parses() {
        assert!(!load_embedded().expect("schema should parse").is_empty());
    }

    #[test]
    fn enum_defaults_are_one_of_the_choices() {
        for option in load_embedded().expect("schema should parse") {
            if option.kind == OptionKind::Enum {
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
    fn labels_are_friendly() {
        for o in load_embedded().expect("schema should parse") {
            assert!(!o.label.trim().is_empty(), "{} has no label", o.name);
            assert!(
                !o.description.trim().is_empty(),
                "{} has no description",
                o.name
            );
            assert!(
                !o.label.starts_with("--"),
                "{} label looks technical",
                o.name
            );
            let lower = o.label.to_lowercase();
            let description = o.description.to_lowercase();
            for banned in [
                "aria2",
                "rpc",
                "falloc",
                "prealloc",
                "sidecar",
                "split",
                "segment",
                "daemon",
                "native messaging",
            ] {
                assert!(
                    !lower.contains(banned),
                    "{} label contains '{}'",
                    o.name,
                    banned
                );
                assert!(
                    !description.contains(banned),
                    "{} description contains '{}'",
                    o.name,
                    banned
                );
            }
        }
    }
}
