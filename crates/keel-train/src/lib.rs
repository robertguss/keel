mod data;
pub mod error;
mod gbdt;
mod lgbm_export;
pub mod model;
pub mod receipt;

pub use error::TrainError;
pub use model::{FeatureImportance, TrainMetrics, TrainObjective, TrainOptions, TrainReport};
pub use receipt::render_train_receipt_html;

use chrono::Utc;
use data::{load_training_dataset, load_validation_dataset, split_train_valid};
use gbdt::{slice_dataset, train_gbdt};
use lgbm_export::render_lgbm_model;
use sha2::{Digest, Sha256};

pub fn train_model(opts: &TrainOptions) -> Result<TrainReport, TrainError> {
    if opts.num_trees == 0 {
        return Err(TrainError::config(
            "--trees must be >= 1",
            "Pass e.g. `--trees 50`.",
        ));
    }
    if !(0.0..=1.0).contains(&opts.learning_rate) || opts.learning_rate <= 0.0 {
        return Err(TrainError::config(
            "--lr must be in (0, 1]",
            "Pass e.g. `--lr 0.1`.",
        ));
    }

    let dataset = load_training_dataset(
        &opts.input,
        &opts.target,
        &opts.drop_columns,
        opts.objective,
    )?;

    let (train_x, train_y, valid_x, valid_y) = if let Some(valid_path) = &opts.valid_input {
        let valid_ds =
            load_validation_dataset(valid_path, &opts.target, opts.objective, &dataset.features)?;
        (dataset.x, dataset.y, valid_ds.x, valid_ds.y)
    } else {
        let (train_idx, valid_idx) =
            split_train_valid(&dataset, opts.valid_split, opts.objective, opts.seed);
        let (tx, ty) = slice_dataset(&dataset, &train_idx);
        let (vx, vy) = slice_dataset(&dataset, &valid_idx);
        (tx, ty, vx, vy)
    };

    let output = train_gbdt(
        &train_x,
        &train_y,
        &valid_x,
        &valid_y,
        &dataset.features,
        opts,
    );

    let model_text = render_lgbm_model(opts.objective, &dataset.features, &output.trees);
    let mut hasher = Sha256::new();
    hasher.update(model_text.as_bytes());
    let model_sha256: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    if let Some(parent) = opts.output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| TrainError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    std::fs::write(&opts.output, &model_text).map_err(|source| TrainError::Io {
        path: opts.output.clone(),
        source,
    })?;

    let categorical_features: Vec<String> = dataset
        .features
        .iter()
        .filter(|f| f.is_categorical)
        .map(|f| f.name.clone())
        .collect();

    let report = TrainReport {
        ok: true,
        created_at: Utc::now().to_rfc3339(),
        objective: opts.objective,
        target: opts.target.clone(),
        input: opts.input.display().to_string(),
        output: opts.output.display().to_string(),
        trees_trained: output.trees.len(),
        best_iteration: output.best_iteration,
        num_features: dataset.features.len(),
        categorical_features,
        metrics: output.metrics,
        feature_importances: output.feature_importances,
        model_sha256,
        receipt_path: opts
            .receipt_html
            .as_ref()
            .map(|path| path.display().to_string()),
    };

    if let Some(path) = &opts.receipt_html {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|source| TrainError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        std::fs::write(path, render_train_receipt_html(&report)).map_err(|source| {
            TrainError::Io {
                path: path.clone(),
                source,
            }
        })?;
    }

    Ok(report)
}
