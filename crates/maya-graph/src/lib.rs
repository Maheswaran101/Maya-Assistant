use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Paper,
    Model,
    Concept,
    Framework,
    Project,
    Experiment,
    Problem,
    Solution,
    Insight,
}

/// Node in Maya's Personal Research Knowledge Graph (separate from Graphify code AST graphs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeNode {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    pub summary: String,
}

/// Traced relationship with source, confidence `[0.0, 1.0]`, and ISO date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
    pub source: String,
    pub confidence: f32,
    pub date: String,
}

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("node not found: '{0}'")]
    MissingNode(String),
    #[error("graph IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("graph serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Lightweight persistent Personal Research Knowledge Graph stored as JSON.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResearchGraph {
    nodes: HashMap<String, KnowledgeNode>,
    edges: Vec<KnowledgeEdge>,
}

impl ResearchGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    pub fn upsert_node(&mut self, node: KnowledgeNode) {
        self.nodes.insert(node.id.clone(), node);
    }

    pub fn connect(&mut self, mut edge: KnowledgeEdge) -> Result<(), GraphError> {
        if !self.nodes.contains_key(&edge.from) {
            return Err(GraphError::MissingNode(edge.from));
        }
        if !self.nodes.contains_key(&edge.to) {
            return Err(GraphError::MissingNode(edge.to));
        }
        edge.confidence = edge.confidence.clamp(0.0, 1.0);
        self.edges.push(edge);
        Ok(())
    }

    pub fn neighbors(&self, node_id: &str) -> Vec<(&KnowledgeEdge, &KnowledgeNode)> {
        self.edges
            .iter()
            .filter(|e| e.from == node_id)
            .filter_map(|e| self.nodes.get(&e.to).map(|n| (e, n)))
            .collect()
    }

    pub fn save_json(&self, path: impl AsRef<Path>) -> Result<(), GraphError> {
        let target = path.as_ref();
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(target, json)?;
        Ok(())
    }

    pub fn load_json(path: impl AsRef<Path>) -> Result<Self, GraphError> {
        let raw = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn load_or_new(path: impl AsRef<Path>) -> Self {
        let target = path.as_ref();
        if target.exists() {
            Self::load_json(target).unwrap_or_default()
        } else {
            Self::new()
        }
    }

    /// Connects a research discovery (`paper`/`model`) to a `concept` and `project:maya`.
    pub fn record_research_discovery(
        &mut self,
        topic: &str,
        title: &str,
        summary: &str,
        source_url: &str,
        is_paper: bool,
        date: &str,
    ) {
        let concept_id = format!("concept:{}", slugify(topic));
        let item_prefix = if is_paper { "paper" } else { "repo" };
        let item_id = format!("{item_prefix}:{}", slugify(title));
        let project_id = "project:maya".to_string();

        self.upsert_node(KnowledgeNode {
            id: concept_id.clone(),
            kind: NodeKind::Concept,
            label: topic.trim().to_string(),
            summary: format!("Research topic tracked by Maya: {}", topic.trim()),
        });
        self.upsert_node(KnowledgeNode {
            id: item_id.clone(),
            kind: if is_paper {
                NodeKind::Paper
            } else {
                NodeKind::Framework
            },
            label: title.trim().to_string(),
            summary: summary.trim().to_string(),
        });
        self.upsert_node(KnowledgeNode {
            id: project_id.clone(),
            kind: NodeKind::Project,
            label: "Maya Assistant".to_string(),
            summary: "Mahes's personal AI research & work companion.".to_string(),
        });

        let already_linked = self
            .edges
            .iter()
            .any(|e| e.from == item_id && e.to == concept_id);
        if !already_linked {
            let _ = self.connect(KnowledgeEdge {
                from: item_id,
                to: concept_id.clone(),
                relation: if is_paper { "studies" } else { "implements" }.to_string(),
                source: source_url.to_string(),
                confidence: if is_paper { 0.85 } else { 0.7 },
                date: date.to_string(),
            });
        }
        let topic_linked = self
            .edges
            .iter()
            .any(|e| e.from == concept_id && e.to == project_id);
        if !topic_linked {
            let _ = self.connect(KnowledgeEdge {
                from: concept_id,
                to: project_id,
                relation: "relevant_to".to_string(),
                source: "maya-research".to_string(),
                confidence: 0.75,
                date: date.to_string(),
            });
        }
    }
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in input.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_end_matches('-').chars().take(48).collect()
}

/// Thin wrapper around the Graphify Labs CLI (`graphifyy`) for codebase AST graphs.
#[derive(Debug, Clone)]
pub struct GraphifyCli {
    binary: String,
}

impl GraphifyCli {
    pub fn new(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    pub fn is_installed(&self) -> bool {
        Command::new(&self.binary)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn build_command_args(repo_path: &Path) -> Vec<String> {
        vec!["index".to_string(), repo_path.to_string_lossy().into_owned()]
    }
}

impl Default for GraphifyCli {
    fn default() -> Self {
        Self::new("graphify")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connects_paper_concept_project_and_insight() {
        let mut graph = ResearchGraph::new();
        graph.upsert_node(KnowledgeNode {
            id: "paper:attention".to_string(),
            kind: NodeKind::Paper,
            label: "Attention Is All You Need".to_string(),
            summary: "Introduces Transformer self-attention.".to_string(),
        });
        graph.upsert_node(KnowledgeNode {
            id: "concept:attention".to_string(),
            kind: NodeKind::Concept,
            label: "Attention Mechanism".to_string(),
            summary: "Scaled dot-product weighting across tokens.".to_string(),
        });
        graph.upsert_node(KnowledgeNode {
            id: "project:maya".to_string(),
            kind: NodeKind::Project,
            label: "Maya Assistant".to_string(),
            summary: "Personal AI research & work companion.".to_string(),
        });

        graph
            .connect(KnowledgeEdge {
                from: "paper:attention".to_string(),
                to: "concept:attention".to_string(),
                relation: "introduces".to_string(),
                source: "https://arxiv.org/abs/1706.03762".to_string(),
                confidence: 0.99,
                date: "2027-01-01".to_string(),
            })
            .unwrap();
        graph
            .connect(KnowledgeEdge {
                from: "concept:attention".to_string(),
                to: "project:maya".to_string(),
                relation: "relevant_to".to_string(),
                source: "maya-research".to_string(),
                confidence: 0.85,
                date: "2027-01-01".to_string(),
            })
            .unwrap();

        let next = graph.neighbors("paper:attention");
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].1.label, "Attention Mechanism");
        assert_eq!(graph.node_count(), 3);
        assert_eq!(graph.edge_count(), 2);
    }

    #[test]
    fn rejects_edge_with_missing_node() {
        let mut graph = ResearchGraph::new();
        let err = graph
            .connect(KnowledgeEdge {
                from: "missing:a".to_string(),
                to: "missing:b".to_string(),
                relation: "links".to_string(),
                source: "test".to_string(),
                confidence: 0.5,
                date: "2027-01-01".to_string(),
            })
            .unwrap_err();
        assert!(matches!(err, GraphError::MissingNode(_)));
    }
}
