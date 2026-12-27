use serde::{Deserialize, Serialize};

/// A tab's label and accent follow the tab, independent of its current location.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabAppearance {
    #[serde(deserialize_with = "read_name")]
    pub name: String,
    pub color: Option<[u8; 3]>,
}

impl TabAppearance {
    pub const MAX_NAME_CHARS: usize = 80;

    pub fn is_default(&self) -> bool {
        self.name.is_empty() && self.color.is_none()
    }

    pub fn title<'a>(&'a self, automatic: &'a str) -> &'a str {
        if self.name.is_empty() {
            automatic
        } else {
            &self.name
        }
    }

    pub fn normalized_name(input: &str) -> String {
        input
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(Self::MAX_NAME_CHARS)
            .collect::<String>()
            .trim_end()
            .to_owned()
    }
}

fn read_name<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    String::deserialize(input).map(|name| TabAppearance::normalized_name(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_single_line_and_limited_by_characters() {
        let text = format!("  \tA\n{}\r", "色".repeat(100));
        let appearance: TabAppearance =
            serde_json::from_value(serde_json::json!({ "name": text })).unwrap();
        assert_eq!(appearance.name, format!("A{}", "色".repeat(79)));
        assert_eq!(appearance.color, None);
        assert!(TabAppearance::normalized_name(" \r\t ").is_empty());
        let color_only: TabAppearance = serde_json::from_str(r#"{"color":[10,20,30]}"#).unwrap();
        assert_eq!(color_only.title("Auto"), "Auto");
        assert!(!color_only.is_default());
    }
}
