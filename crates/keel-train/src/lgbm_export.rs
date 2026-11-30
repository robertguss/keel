use crate::data::FeatureSpec;
use crate::gbdt::TrainedTree;
use crate::model::TrainObjective;

pub fn render_lgbm_model(
    objective: TrainObjective,
    features: &[FeatureSpec],
    trees: &[TrainedTree],
) -> String {
    let mut out = String::new();
    out.push_str("tree\n");
    out.push_str("version=v4\n");
    out.push_str("num_class=1\n");
    out.push_str("num_tree_per_iteration=1\n");
    out.push_str("label_index=0\n");
    out.push_str(&format!(
        "max_feature_idx={}\n",
        features.len().saturating_sub(1)
    ));
    match objective {
        TrainObjective::Binary => out.push_str("objective=binary sigmoid:1\n"),
        TrainObjective::Regression => out.push_str("objective=regression\n"),
    }
    let names = features
        .iter()
        .map(|f| f.name.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    out.push_str(&format!("feature_names={names}\n"));

    let infos = features
        .iter()
        .map(|f| {
            if f.is_categorical {
                if f.cat_levels.len() <= 1 {
                    "-1:0".to_string()
                } else {
                    (0..f.cat_levels.len())
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                        .join(":")
                }
            } else {
                format!("[{}:{}]", f.min_val, f.max_val)
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    out.push_str(&format!("feature_infos={infos}\n\n"));

    for (tree_idx, tree) in trees.iter().enumerate() {
        out.push_str(&format!("Tree={tree_idx}\n"));
        out.push_str(&format!("num_leaves={}\n", tree.num_leaves));
        out.push_str(&format!("num_cat={}\n", tree.num_cat));
        if !tree.split_feature.is_empty() {
            out.push_str(&format!(
                "split_feature={}\n",
                join_usize(&tree.split_feature)
            ));
            out.push_str(&format!("split_gain={}\n", join_f64(&tree.split_gain)));
            out.push_str(&format!("threshold={}\n", join_f64(&tree.threshold)));
            out.push_str(&format!(
                "decision_type={}\n",
                tree.decision_type
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
            out.push_str(&format!(
                "left_child={}\n",
                tree.left_child
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
            out.push_str(&format!(
                "right_child={}\n",
                tree.right_child
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
            out.push_str(&format!(
                "internal_count={}\n",
                join_usize(&tree.internal_count)
            ));
        }
        out.push_str(&format!("leaf_value={}\n", join_f64(&tree.leaf_value)));
        out.push_str(&format!("leaf_count={}\n", join_usize(&tree.leaf_count)));
        if !tree.cat_boundaries.is_empty() {
            out.push_str(&format!(
                "cat_boundaries={}\n",
                join_usize(&tree.cat_boundaries)
            ));
            out.push_str(&format!(
                "cat_threshold={}\n",
                tree.cat_threshold
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        out.push_str("is_linear=0\n");
        out.push_str("shrinkage=1\n\n");
    }

    out.push_str("end of trees\n\n");

    let cat_indices: Vec<String> = features
        .iter()
        .enumerate()
        .filter(|(_, f)| f.is_categorical)
        .map(|(i, _)| i.to_string())
        .collect();
    if !cat_indices.is_empty() {
        out.push_str("parameters:\n");
        out.push_str(&format!(
            "[categorical_feature: {}]\n\n",
            cat_indices.join(",")
        ));
        let cat_lists: Vec<&Vec<String>> = features
            .iter()
            .filter(|f| f.is_categorical)
            .map(|f| &f.cat_levels)
            .collect();
        let encoded = serde_json::to_string(&cat_lists).unwrap_or_else(|_| "[]".to_string());
        out.push_str(&format!("pandas_categorical:{encoded}\n"));
    }

    out
}

fn join_usize(vals: &[usize]) -> String {
    vals.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn join_f64(vals: &[f64]) -> String {
    vals.iter()
        .map(|v| format!("{v:.12}"))
        .collect::<Vec<_>>()
        .join(" ")
}
