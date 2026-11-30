pub mod build;
pub mod config;
pub mod error;
pub mod hydrate;
pub mod model;

pub use build::{BuildOptions, build_graph, discover_artifacts, verify_graph};
pub use config::{
    DatabaseSection, DiscoveryConfig, ProjectConfig, ProjectMeta, ProjectPaths, config_path,
    find_project_root, graph_path, keel_dir, mask_config_path, rules_path,
};
pub use error::GraphError;
pub use hydrate::{ProjectContext, resolve_project_db};
pub use model::{
    DataGraph, GRAPH_SCHEMA_VERSION, GraphArtifacts, GraphInferredEdge, GraphPiiColumn,
    GraphVerifyReport, NormalizationTransform, NormalizationWarning,
};
