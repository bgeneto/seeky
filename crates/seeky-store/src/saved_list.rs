//! A list of texts that the user edits, saved as a JSON array (ADR-0101).

/// A saved list, or the fact that it cannot be read. A damaged list never
/// reads as an empty one: that would index what the user excluded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SavedList {
    /// The entries, in the saved order.
    Entries(Vec<String>),
    /// The saved value is not a JSON array of strings.
    Unreadable,
}

impl SavedList {
    /// Read a saved value; no value is an empty list.
    #[must_use]
    pub fn from_saved(value: Option<&str>) -> Self {
        value.map_or_else(
            || Self::Entries(Vec::new()),
            |text| serde_json::from_str(text).map_or(Self::Unreadable, Self::Entries),
        )
    }

    /// The value to save for `entries`.
    #[must_use]
    pub fn to_saved(entries: &[String]) -> String {
        serde_json::Value::from(entries).to_string()
    }
}
