#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub directory: String,
    pub updated_ms: i64,
    pub created_ms: i64,
    pub parent_id: Option<String>,
    pub busy: bool,
    pub agent: String,
    pub model: String,
    pub cost: f64,
    pub tokens_input: i64,
    pub tokens_output: i64,
    pub tokens_reasoning: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageItem {
    pub id: String,
    pub seq: i64,
    pub role: String,
    pub created_ms: i64,
    pub parts: Vec<PartItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartItem {
    pub ordinal: i64,
    pub kind: String,
    pub editable: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextTarget {
    UserMessage { message_id: String },
    AssistantPart { message_id: String, ordinal: i64 },
    CompactionSummary { message_id: String },
}
