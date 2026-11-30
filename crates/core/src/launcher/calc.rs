//! The answer card the search field shows for arithmetic.

/// One evaluated query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalcResult {
    pub expression: String,
    pub source_badge: Option<String>,
    pub target_badge: Option<String>,
    pub payload: Payload,
    /// False when the answer cannot be typed back in as the start of the next calculation.
    pub can_chain: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    Value { display: String, copy_text: String },
    Error(String),
}

impl CalcResult {
    /// An error card is shown but has nothing to copy.
    pub fn is_actionable(&self) -> bool {
        matches!(self.payload, Payload::Value { .. })
    }
}

/// The card for a query, or `None` when the query is not a calculation.
pub fn evaluate(_raw: &str) -> Option<CalcResult> {
    None
}
