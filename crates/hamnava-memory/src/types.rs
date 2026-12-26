//! Public domain types for the memory graph.
use serde::{Deserialize, Serialize};

/// The kind of entity a [`Node`] represents in the memory graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum NodeKind {
    /// A person the user has mentioned or interacted with.
    Person,
    /// A software application.
    Application,
    /// A project the user is working on.
    Project,
    /// A stated user preference.
    Preference,
    /// A standalone fact not otherwise categorized.
    Fact,
    /// A task or to-do item.
    Task,
    /// A resource such as a file, URL, or document.
    Resource,
    /// A procedure or set of steps.
    Procedure,
}

impl NodeKind {
    /// SQL-side `CHECK` list, kept next to the enum so the two never drift.
    pub const SQL_VALUES: [&'static str; 8] = [
        "Person",
        "Application",
        "Project",
        "Preference",
        "Fact",
        "Task",
        "Resource",
        "Procedure",
    ];

    /// The exact string this variant is stored as in `SQLite`.
    #[must_use]
    pub const fn as_sql(&self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Application => "Application",
            Self::Project => "Project",
            Self::Preference => "Preference",
            Self::Fact => "Fact",
            Self::Task => "Task",
            Self::Resource => "Resource",
            Self::Procedure => "Procedure",
        }
    }

    /// Parses the SQL-stored string back into a [`NodeKind`].
    ///
    /// Returns `None` if `s` does not match any known variant.
    #[must_use]
    pub fn from_sql(s: &str) -> Option<Self> {
        Some(match s {
            "Person" => Self::Person,
            "Application" => Self::Application,
            "Project" => Self::Project,
            "Preference" => Self::Preference,
            "Fact" => Self::Fact,
            "Task" => Self::Task,
            "Resource" => Self::Resource,
            "Procedure" => Self::Procedure,
            _ => return None,
        })
    }
}

/// The kind of relationship an [`Edge`] represents between two nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EdgeKind {
    /// The subject uses the object.
    Uses,
    /// The subject works on the object.
    WorksOn,
    /// The subject prefers the object.
    Prefers,
    /// The subject knows the object.
    Knows,
    /// The subject is related to the object in some other way.
    RelatedTo,
    /// The subject is part of the object.
    PartOf,
    /// The subject was mentioned in the object.
    MentionedIn,
    /// The subject depends on the object.
    DependsOn,
    /// The subject was learned from the object.
    LearnedFrom,
}

impl EdgeKind {
    /// The exact string this variant is stored as in `SQLite`.
    #[must_use]
    pub const fn as_sql(&self) -> &'static str {
        match self {
            Self::Uses => "USES",
            Self::WorksOn => "WORKS_ON",
            Self::Prefers => "PREFERS",
            Self::Knows => "KNOWS",
            Self::RelatedTo => "RELATED_TO",
            Self::PartOf => "PART_OF",
            Self::MentionedIn => "MENTIONED_IN",
            Self::DependsOn => "DEPENDS_ON",
            Self::LearnedFrom => "LEARNED_FROM",
        }
    }

    /// Parses the SQL-stored string back into an [`EdgeKind`].
    ///
    /// Returns `None` if `s` does not match any known variant.
    #[must_use]
    pub fn from_sql(s: &str) -> Option<Self> {
        Some(match s {
            "USES" => Self::Uses,
            "WORKS_ON" => Self::WorksOn,
            "PREFERS" => Self::Prefers,
            "KNOWS" => Self::Knows,
            "RELATED_TO" => Self::RelatedTo,
            "PART_OF" => Self::PartOf,
            "MENTIONED_IN" => Self::MentionedIn,
            "DEPENDS_ON" => Self::DependsOn,
            "LEARNED_FROM" => Self::LearnedFrom,
            _ => return None,
        })
    }
}

/// A node in the memory graph: a person, fact, project, preference, etc.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    /// Unique identifier (UUID string).
    pub id: String,
    /// The kind of entity this node represents.
    pub kind: NodeKind,
    /// A short human-readable name.
    pub name: String,
    /// Free-form structured attributes.
    pub attrs: serde_json::Value,
    /// Importance score, higher means more likely to be retrieved.
    pub salience: f64,
    /// Unix timestamp (seconds) this node was created.
    pub created_at: i64,
    /// Unix timestamp (seconds) this node was last updated.
    pub updated_at: i64,
    /// Whether the user has pinned this node against decay/deletion.
    pub pinned: bool,
    /// Where this node came from, e.g. `"extractor:qwen3-8b"` or `"import"`.
    pub source: String,
}

/// A directed, typed relationship between two [`Node`]s.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edge {
    /// Unique identifier (UUID string).
    pub id: String,
    /// The source node's id.
    pub src: String,
    /// The destination node's id.
    pub dst: String,
    /// The kind of relationship.
    pub kind: EdgeKind,
    /// Edge weight, used in one-hop expansion scoring.
    pub weight: f64,
    /// Free-form structured attributes.
    pub attrs: serde_json::Value,
    /// Unix timestamp (seconds) this edge was created.
    pub created_at: i64,
    /// Where this edge came from, e.g. `"extractor:qwen3-8b"` or `"import"`.
    pub provenance: String,
}

/// A candidate subject-predicate-object tuple proposed by the extraction
/// pass, not yet written to the graph.
#[derive(Debug, Clone)]
pub struct CandidateTuple {
    /// The subject's name.
    pub subject: String,
    /// The relationship kind.
    pub predicate: EdgeKind,
    /// The object's name.
    pub object: String,
    /// Extractor-reported confidence in `[0.0, 1.0]`. `>= 0.75` is written
    /// normally, `0.50..0.75` is written tentative, `< 0.50` is dropped.
    pub confidence: f64,
    /// The verbatim text span this candidate was extracted from.
    pub evidence_span: String,
}

/// The result of a memory retrieval: the selected nodes and a
/// pre-formatted, trust-tagged block ready to splice into a prompt.
#[derive(Debug, Clone)]
pub struct RetrievalResult {
    /// The nodes selected by scoring and one-hop expansion.
    pub nodes: Vec<Node>,
    /// The rendered `<data trust="data">...</data>`-style block.
    pub rendered_block: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_kind_sql_roundtrip() {
        for &s in &NodeKind::SQL_VALUES {
            let k = NodeKind::from_sql(s).expect("known value");
            assert_eq!(k.as_sql(), s);
        }
    }

    #[test]
    fn edge_kind_sql_roundtrip() {
        let all = [
            EdgeKind::Uses,
            EdgeKind::WorksOn,
            EdgeKind::Prefers,
            EdgeKind::Knows,
            EdgeKind::RelatedTo,
            EdgeKind::PartOf,
            EdgeKind::MentionedIn,
            EdgeKind::DependsOn,
            EdgeKind::LearnedFrom,
        ];
        for k in all {
            assert_eq!(EdgeKind::from_sql(k.as_sql()), Some(k));
        }
    }
}
