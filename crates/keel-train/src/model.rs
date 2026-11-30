use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrainObjective {
    Binary,
    Regression,
}

impl TrainObjective {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Binary => "binary",
            Self::Regression => "regression",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "binary" | "classification" | "logloss" => Some(Self::Binary),
            "regression" | "l2" | "mse" | "rmse" => Some(Self::Regression),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TrainOptions {
    pub input: PathBuf,
    pub valid_input: Option<PathBuf>,
    pub target: String,
    pub objective: TrainObjective,
    pub output: PathBuf,
    pub receipt_html: Option<PathBuf>,
    pub drop_columns: Vec<String>,
    pub num_trees: usize,
    pub learning_rate: f64,
    pub max_depth: usize,
    pub num_leaves: usize,
    pub min_child_samples: usize,
    pub l2_reg: f64,
    pub min_split_gain: f64,
    pub valid_split: f64,
    pub early_stopping: Option<usize>,
    pub seed: u64,
}

impl TrainOptions {
    pub fn new(
        input: impl Into<PathBuf>,
        target: impl Into<String>,
        output: impl Into<PathBuf>,
    ) -> Self {
        Self {
            input: input.into(),
            valid_input: None,
            target: target.into(),
            objective: TrainObjective::Binary,
            output: output.into(),
            receipt_html: None,
            drop_columns: Vec::new(),
            num_trees: 50,
            learning_rate: 0.1,
            max_depth: 4,
            num_leaves: 15,
            min_child_samples: 5,
            l2_reg: 1.0,
            min_split_gain: 0.0,
            valid_split: 0.2,
            early_stopping: None,
            seed: 42,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureImportance {
    pub feature: String,
    pub gain: f64,
    pub splits: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainMetrics {
    pub train_rows: usize,
    pub valid_rows: usize,
    pub train_loss: f64,
    pub valid_loss: Option<f64>,
    pub auc: Option<f64>,
    pub accuracy: Option<f64>,
    pub brier: Option<f64>,
    pub rmse: Option<f64>,
    pub mae: Option<f64>,
    pub r2: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainReport {
    pub ok: bool,
    pub created_at: String,
    pub objective: TrainObjective,
    pub target: String,
    pub input: String,
    pub output: String,
    pub trees_trained: usize,
    pub best_iteration: usize,
    pub num_features: usize,
    pub categorical_features: Vec<String>,
    pub metrics: TrainMetrics,
    pub feature_importances: Vec<FeatureImportance>,
    pub model_sha256: String,
    pub receipt_path: Option<String>,
}
