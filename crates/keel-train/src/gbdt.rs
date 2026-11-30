use crate::data::{Dataset, FeatureSpec};
use crate::model::{FeatureImportance, TrainMetrics, TrainObjective, TrainOptions};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct TrainedTree {
    pub num_leaves: usize,
    pub num_cat: usize,
    pub split_feature: Vec<usize>,
    pub split_gain: Vec<f64>,
    pub threshold: Vec<f64>,
    pub decision_type: Vec<u8>,
    pub left_child: Vec<i32>,
    pub right_child: Vec<i32>,
    pub leaf_value: Vec<f64>,
    pub leaf_count: Vec<usize>,
    pub internal_count: Vec<usize>,
    pub cat_boundaries: Vec<usize>,
    pub cat_threshold: Vec<u32>,
}

impl TrainedTree {
    pub fn predict_row(&self, x: &[f64]) -> f64 {
        if self.num_leaves <= 1 || self.split_feature.is_empty() {
            return self.leaf_value.first().copied().unwrap_or(0.0);
        }
        let mut node: i32 = 0;
        for _ in 0..=self.split_feature.len() {
            if node < 0 {
                break;
            }
            let idx = node as usize;
            let feat = self.split_feature[idx];
            let fval = x.get(feat).copied().unwrap_or(f64::NAN);
            let go_left = self.decide_left(idx, fval);
            node = if go_left {
                self.left_child[idx]
            } else {
                self.right_child[idx]
            };
        }
        let leaf_idx = (!node) as usize;
        self.leaf_value.get(leaf_idx).copied().unwrap_or(0.0)
    }

    fn decide_left(&self, node: usize, fval: f64) -> bool {
        let dt = self.decision_type[node];
        if (dt & 1) != 0 {
            if !fval.is_finite() || fval < 0.0 {
                return false;
            }
            let cat_val = fval as usize;
            let cat_idx = self.threshold[node] as usize;
            let start = self.cat_boundaries.get(cat_idx).copied().unwrap_or(0);
            let end = self.cat_boundaries.get(cat_idx + 1).copied().unwrap_or(0);
            let word = cat_val / 32;
            let bit = cat_val % 32;
            if start + word < end
                && let Some(&mask) = self.cat_threshold.get(start + word)
            {
                return ((mask >> bit) & 1) != 0;
            }
            false
        } else {
            let default_left = (dt & 2) != 0;
            if fval.is_nan() {
                default_left
            } else {
                fval <= self.threshold[node]
            }
        }
    }
}

pub struct TrainingOutput {
    pub trees: Vec<TrainedTree>,
    pub best_iteration: usize,
    pub metrics: TrainMetrics,
    pub feature_importances: Vec<FeatureImportance>,
}

struct BestSplit {
    feature: usize,
    gain: f64,
    is_cat: bool,
    threshold: f64,
    default_left: bool,
    cat_left_set: Vec<usize>,
    left_rows: Vec<usize>,
    right_rows: Vec<usize>,
}

struct LeafNode {
    rows: Vec<usize>,
    depth: usize,
    parent_slot: Option<(usize, bool)>,
    value: f64,
}

pub fn train_gbdt(
    train_x: &[Vec<f64>],
    train_y: &[f64],
    valid_x: &[Vec<f64>],
    valid_y: &[f64],
    features: &[FeatureSpec],
    opts: &TrainOptions,
) -> TrainingOutput {
    let n_train = train_y.len();
    let n_valid = valid_y.len();
    let init_score = compute_init_score(train_y, opts.objective);

    let mut train_raw = vec![init_score; n_train];
    let mut valid_raw = vec![init_score; n_valid];
    let mut trees = Vec::with_capacity(opts.num_trees);
    let mut feat_gain = vec![0.0f64; features.len()];
    let mut feat_splits = vec![0usize; features.len()];

    let mut best_valid_loss = f64::INFINITY;
    let mut best_iteration = 0usize;
    let mut rounds_without_improvement = 0usize;

    for iter in 0..opts.num_trees {
        let mut grad = vec![0.0f64; n_train];
        let mut hess = vec![1.0f64; n_train];
        for i in 0..n_train {
            match opts.objective {
                TrainObjective::Binary => {
                    let p = sigmoid(train_raw[i]);
                    grad[i] = p - train_y[i];
                    hess[i] = (p * (1.0 - p)).max(1e-12);
                }
                TrainObjective::Regression => {
                    grad[i] = train_raw[i] - train_y[i];
                    hess[i] = 1.0;
                }
            }
        }

        let mut tree = fit_tree(train_x, &grad, &hess, features, opts);
        for leaf_val in &mut tree.leaf_value {
            *leaf_val *= opts.learning_rate;
            if iter == 0 {
                *leaf_val += init_score;
            }
        }

        for (node_idx, &feat) in tree.split_feature.iter().enumerate() {
            if let Some(g) = feat_gain.get_mut(feat) {
                *g += tree.split_gain[node_idx];
            }
            if let Some(s) = feat_splits.get_mut(feat) {
                *s += 1;
            }
        }

        for i in 0..n_train {
            let pred = tree.predict_row(&train_x[i]);
            if iter == 0 {
                train_raw[i] = pred;
            } else {
                train_raw[i] += pred;
            }
        }
        for i in 0..n_valid {
            let pred = tree.predict_row(&valid_x[i]);
            if iter == 0 {
                valid_raw[i] = pred;
            } else {
                valid_raw[i] += pred;
            }
        }

        trees.push(tree);
        if n_valid > 0 {
            let v_loss = compute_loss(valid_y, &valid_raw, opts.objective);
            if v_loss + 1e-7 < best_valid_loss {
                best_valid_loss = v_loss;
                best_iteration = iter + 1;
                rounds_without_improvement = 0;
            } else {
                rounds_without_improvement += 1;
                if let Some(patience) = opts.early_stopping
                    && rounds_without_improvement >= patience
                {
                    break;
                }
            }
        } else {
            best_iteration = iter + 1;
        }
    }

    if best_iteration > 0 && best_iteration < trees.len() && opts.early_stopping.is_some() {
        trees.truncate(best_iteration);
        for (i, row) in train_x.iter().enumerate() {
            train_raw[i] = trees.iter().map(|t| t.predict_row(row)).sum();
        }
        for (i, row) in valid_x.iter().enumerate() {
            valid_raw[i] = trees.iter().map(|t| t.predict_row(row)).sum();
        }
    }

    let metrics = compute_metrics(train_y, &train_raw, valid_y, &valid_raw, opts.objective);

    let mut feature_importances: Vec<FeatureImportance> = features
        .iter()
        .enumerate()
        .map(|(idx, spec)| FeatureImportance {
            feature: spec.name.clone(),
            gain: round6(feat_gain[idx]),
            splits: feat_splits[idx],
        })
        .collect();
    feature_importances.sort_by(|a, b| {
        b.gain
            .total_cmp(&a.gain)
            .then_with(|| b.splits.cmp(&a.splits))
            .then_with(|| a.feature.cmp(&b.feature))
    });

    TrainingOutput {
        trees,
        best_iteration,
        metrics,
        feature_importances,
    }
}

pub fn slice_dataset(dataset: &Dataset, indices: &[usize]) -> (Vec<Vec<f64>>, Vec<f64>) {
    let x = indices.iter().map(|&idx| dataset.x[idx].clone()).collect();
    let y = indices.iter().map(|&idx| dataset.y[idx]).collect();
    (x, y)
}

fn fit_tree(
    x: &[Vec<f64>],
    grad: &[f64],
    hess: &[f64],
    features: &[FeatureSpec],
    opts: &TrainOptions,
) -> TrainedTree {
    let all_rows: Vec<usize> = (0..x.len()).collect();
    let root_val = leaf_weight(&all_rows, grad, hess, opts.l2_reg);
    let mut leaves = vec![LeafNode {
        rows: all_rows,
        depth: 0,
        parent_slot: None,
        value: root_val,
    }];

    let mut split_feature = Vec::new();
    let mut split_gain = Vec::new();
    let mut threshold = Vec::new();
    let mut decision_type = Vec::new();
    let mut left_child: Vec<i32> = Vec::new();
    let mut right_child: Vec<i32> = Vec::new();
    let mut internal_count = Vec::new();
    let mut cat_boundaries = Vec::new();
    let mut cat_threshold = Vec::new();
    let mut num_cat = 0usize;

    let max_leaves = opts.num_leaves.max(2);

    while leaves.len() < max_leaves {
        let mut best_leaf_idx: Option<usize> = None;
        let mut best_split: Option<BestSplit> = None;

        for (leaf_idx, leaf) in leaves.iter().enumerate() {
            if leaf.depth >= opts.max_depth || leaf.rows.len() < opts.min_child_samples * 2 {
                continue;
            }
            if let Some(candidate) = find_best_split(x, grad, hess, &leaf.rows, features, opts)
                && best_split
                    .as_ref()
                    .is_none_or(|current| candidate.gain > current.gain)
            {
                best_leaf_idx = Some(leaf_idx);
                best_split = Some(candidate);
            }
        }

        let (Some(leaf_idx), Some(split)) = (best_leaf_idx, best_split) else {
            break;
        };

        let internal_idx = split_feature.len();
        let parent_leaf = leaves.remove(leaf_idx);
        let parent_depth = parent_leaf.depth;
        let parent_count = parent_leaf.rows.len();

        if let Some((parent_node, is_left)) = parent_leaf.parent_slot {
            if is_left {
                left_child[parent_node] = internal_idx as i32;
            } else {
                right_child[parent_node] = internal_idx as i32;
            }
        }

        split_feature.push(split.feature);
        split_gain.push(split.gain);
        internal_count.push(parent_count);

        if split.is_cat {
            if cat_boundaries.is_empty() {
                cat_boundaries.push(0);
            }
            let max_code = split.cat_left_set.iter().copied().max().unwrap_or(0);
            let words_needed = (max_code / 32) + 1;
            let mut words = vec![0u32; words_needed];
            for code in &split.cat_left_set {
                words[code / 32] |= 1u32 << (code % 32);
            }
            cat_threshold.extend(words);
            cat_boundaries.push(cat_threshold.len());
            threshold.push(num_cat as f64);
            decision_type.push(1);
            num_cat += 1;
        } else {
            threshold.push(split.threshold);
            decision_type.push(if split.default_left { 10 } else { 8 });
        }

        left_child.push(-1);
        right_child.push(-1);

        let left_val = leaf_weight(&split.left_rows, grad, hess, opts.l2_reg);
        let right_val = leaf_weight(&split.right_rows, grad, hess, opts.l2_reg);
        leaves.push(LeafNode {
            rows: split.left_rows,
            depth: parent_depth + 1,
            parent_slot: Some((internal_idx, true)),
            value: left_val,
        });
        leaves.push(LeafNode {
            rows: split.right_rows,
            depth: parent_depth + 1,
            parent_slot: Some((internal_idx, false)),
            value: right_val,
        });
    }

    let mut leaf_value = Vec::with_capacity(leaves.len());
    let mut leaf_count = Vec::with_capacity(leaves.len());
    for (final_leaf_idx, leaf) in leaves.into_iter().enumerate() {
        let encoded_leaf = !(final_leaf_idx as i32);
        if let Some((parent_node, is_left)) = leaf.parent_slot {
            if is_left {
                left_child[parent_node] = encoded_leaf;
            } else {
                right_child[parent_node] = encoded_leaf;
            }
        }
        leaf_value.push(leaf.value);
        leaf_count.push(leaf.rows.len());
    }

    TrainedTree {
        num_leaves: leaf_value.len(),
        num_cat,
        split_feature,
        split_gain,
        threshold,
        decision_type,
        left_child,
        right_child,
        leaf_value,
        leaf_count,
        internal_count,
        cat_boundaries,
        cat_threshold,
    }
}

fn find_best_split(
    x: &[Vec<f64>],
    grad: &[f64],
    hess: &[f64],
    rows: &[usize],
    features: &[FeatureSpec],
    opts: &TrainOptions,
) -> Option<BestSplit> {
    let mut total_g = 0.0;
    let mut total_h = 0.0;
    for &r in rows {
        total_g += grad[r];
        total_h += hess[r];
    }
    let parent_score = (total_g * total_g) / (total_h + opts.l2_reg);
    let mut best: Option<BestSplit> = None;

    for (feat_idx, spec) in features.iter().enumerate() {
        let candidate = if spec.is_categorical {
            best_categorical_split(
                x,
                grad,
                hess,
                rows,
                feat_idx,
                total_g,
                total_h,
                parent_score,
                opts,
            )
        } else {
            best_numeric_split(
                x,
                grad,
                hess,
                rows,
                feat_idx,
                total_g,
                total_h,
                parent_score,
                opts,
            )
        };
        if let Some(split) = candidate
            && split.gain > opts.min_split_gain
            && best.as_ref().is_none_or(|curr| split.gain > curr.gain)
        {
            best = Some(split);
        }
    }

    best
}

#[expect(
    clippy::too_many_arguments,
    reason = "Numeric split evaluator takes row indices, gradients, hessians, and node totals"
)]
fn best_numeric_split(
    x: &[Vec<f64>],
    grad: &[f64],
    hess: &[f64],
    rows: &[usize],
    feat_idx: usize,
    total_g: f64,
    total_h: f64,
    parent_score: f64,
    opts: &TrainOptions,
) -> Option<BestSplit> {
    let mut finite: Vec<(f64, usize)> = Vec::with_capacity(rows.len());
    let mut nan_g = 0.0;
    let mut nan_h = 0.0;
    let mut nan_cnt = 0usize;

    for &r in rows {
        let v = x[r][feat_idx];
        if v.is_nan() {
            nan_g += grad[r];
            nan_h += hess[r];
            nan_cnt += 1;
        } else {
            finite.push((v, r));
        }
    }
    if finite.len() < 2 {
        return None;
    }
    finite.sort_by(|a, b| a.0.total_cmp(&b.0));

    let n_finite = finite.len();
    let step = (n_finite / 64).max(1);
    let mut best_gain = 0.0;
    let mut best_thr = 0.0;
    let mut best_default_left = true;
    let mut found = false;

    let mut left_g = 0.0;
    let mut left_h = 0.0;
    for i in 0..(n_finite - 1) {
        let (val, r) = finite[i];
        left_g += grad[r];
        left_h += hess[r];
        let next_val = finite[i + 1].0;
        if (next_val - val).abs() <= 1e-12 {
            continue;
        }
        if step > 1 && i % step != 0 && i + 1 != n_finite - 1 {
            continue;
        }
        let left_cnt_base = i + 1;
        let right_cnt_base = n_finite - left_cnt_base;

        for default_left in [true, false] {
            let (lg, lh, lc, rc) = if default_left {
                (
                    left_g + nan_g,
                    left_h + nan_h,
                    left_cnt_base + nan_cnt,
                    right_cnt_base,
                )
            } else {
                (left_g, left_h, left_cnt_base, right_cnt_base + nan_cnt)
            };
            if lc < opts.min_child_samples || rc < opts.min_child_samples {
                continue;
            }
            let rg = total_g - lg;
            let rh = total_h - lh;
            let gain = 0.5
                * ((lg * lg) / (lh + opts.l2_reg) + (rg * rg) / (rh + opts.l2_reg) - parent_score);
            if gain > best_gain {
                best_gain = gain;
                best_thr = 0.5 * (val + next_val);
                best_default_left = default_left;
                found = true;
            }
        }
    }

    if !found {
        return None;
    }

    let mut left_rows = Vec::new();
    let mut right_rows = Vec::new();
    for &r in rows {
        let v = x[r][feat_idx];
        let go_left = if v.is_nan() {
            best_default_left
        } else {
            v <= best_thr
        };
        if go_left {
            left_rows.push(r);
        } else {
            right_rows.push(r);
        }
    }

    Some(BestSplit {
        feature: feat_idx,
        gain: best_gain,
        is_cat: false,
        threshold: best_thr,
        default_left: best_default_left,
        cat_left_set: Vec::new(),
        left_rows,
        right_rows,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Categorical Fisher split evaluator takes row indices, gradients, hessians, and node totals"
)]
fn best_categorical_split(
    x: &[Vec<f64>],
    grad: &[f64],
    hess: &[f64],
    rows: &[usize],
    feat_idx: usize,
    total_g: f64,
    total_h: f64,
    parent_score: f64,
    opts: &TrainOptions,
) -> Option<BestSplit> {
    let mut by_cat: HashMap<usize, (f64, f64, usize)> = HashMap::new();
    for &r in rows {
        let v = x[r][feat_idx];
        if v.is_nan() || v < 0.0 {
            continue;
        }
        let code = v as usize;
        by_cat
            .entry(code)
            .and_modify(|(g, h, c)| {
                *g += grad[r];
                *h += hess[r];
                *c += 1;
            })
            .or_insert((grad[r], hess[r], 1));
    }
    if by_cat.len() < 2 {
        return None;
    }
    let mut ordered: Vec<(usize, f64, f64, usize, f64)> = by_cat
        .into_iter()
        .map(|(code, (g, h, c))| (code, g, h, c, g / (h + opts.l2_reg)))
        .collect();
    ordered.sort_by(|a, b| a.4.total_cmp(&b.4).then_with(|| a.0.cmp(&b.0)));

    let mut lg = 0.0;
    let mut lh = 0.0;
    let mut lc = 0usize;
    let mut best_gain = 0.0;
    let mut best_prefix = 0usize;

    for (idx, &(_, g, h, c, _)) in ordered.iter().enumerate() {
        if idx + 1 == ordered.len() {
            break;
        }
        lg += g;
        lh += h;
        lc += c;
        let rc = rows.len().saturating_sub(lc);
        if lc < opts.min_child_samples || rc < opts.min_child_samples {
            continue;
        }
        let rg = total_g - lg;
        let rh = total_h - lh;
        let gain =
            0.5 * ((lg * lg) / (lh + opts.l2_reg) + (rg * rg) / (rh + opts.l2_reg) - parent_score);
        if gain > best_gain {
            best_gain = gain;
            best_prefix = idx + 1;
        }
    }

    if best_prefix == 0 {
        return None;
    }

    let left_codes: Vec<usize> = ordered[..best_prefix]
        .iter()
        .map(|&(code, _, _, _, _)| code)
        .collect();
    let mut left_rows = Vec::new();
    let mut right_rows = Vec::new();
    for &r in rows {
        let v = x[r][feat_idx];
        let in_left = !v.is_nan() && v >= 0.0 && left_codes.contains(&(v as usize));
        if in_left {
            left_rows.push(r);
        } else {
            right_rows.push(r);
        }
    }

    Some(BestSplit {
        feature: feat_idx,
        gain: best_gain,
        is_cat: true,
        threshold: 0.0,
        default_left: false,
        cat_left_set: left_codes,
        left_rows,
        right_rows,
    })
}

fn leaf_weight(rows: &[usize], grad: &[f64], hess: &[f64], l2_reg: f64) -> f64 {
    let mut g = 0.0;
    let mut h = 0.0;
    for &r in rows {
        g += grad[r];
        h += hess[r];
    }
    -g / (h + l2_reg)
}

fn compute_init_score(y: &[f64], objective: TrainObjective) -> f64 {
    if y.is_empty() {
        return 0.0;
    }
    let mean = y.iter().sum::<f64>() / (y.len() as f64);
    match objective {
        TrainObjective::Binary => {
            let p = mean.clamp(1e-6, 1.0 - 1e-6);
            (p / (1.0 - p)).ln()
        }
        TrainObjective::Regression => mean,
    }
}

pub fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

fn compute_loss(y: &[f64], raw: &[f64], objective: TrainObjective) -> f64 {
    if y.is_empty() {
        return 0.0;
    }
    let total: f64 = match objective {
        TrainObjective::Binary => y
            .iter()
            .zip(raw.iter())
            .map(|(&yi, &fi)| {
                let p = sigmoid(fi).clamp(1e-12, 1.0 - 1e-12);
                -(yi * p.ln() + (1.0 - yi) * (1.0 - p).ln())
            })
            .sum(),
        TrainObjective::Regression => y
            .iter()
            .zip(raw.iter())
            .map(|(&yi, &fi)| {
                let d = yi - fi;
                d * d
            })
            .sum(),
    };
    total / (y.len() as f64)
}

fn compute_metrics(
    train_y: &[f64],
    train_raw: &[f64],
    valid_y: &[f64],
    valid_raw: &[f64],
    objective: TrainObjective,
) -> TrainMetrics {
    let train_loss = round6(compute_loss(train_y, train_raw, objective));
    let (eval_y, eval_raw, valid_loss) = if valid_y.is_empty() {
        (train_y, train_raw, None)
    } else {
        (
            valid_y,
            valid_raw,
            Some(round6(compute_loss(valid_y, valid_raw, objective))),
        )
    };

    match objective {
        TrainObjective::Binary => {
            let probs: Vec<f64> = eval_raw.iter().map(|&f| sigmoid(f)).collect();
            let correct = eval_y
                .iter()
                .zip(probs.iter())
                .filter(|&(&y, &p)| (p >= 0.5) == (y >= 0.5))
                .count();
            let accuracy = (correct as f64) / (eval_y.len().max(1) as f64);
            let brier = eval_y
                .iter()
                .zip(probs.iter())
                .map(|(&y, &p)| {
                    let d = y - p;
                    d * d
                })
                .sum::<f64>()
                / (eval_y.len().max(1) as f64);
            let auc = compute_auc(eval_y, &probs);
            TrainMetrics {
                train_rows: train_y.len(),
                valid_rows: valid_y.len(),
                train_loss,
                valid_loss,
                auc: auc.map(round6),
                accuracy: Some(round6(accuracy)),
                brier: Some(round6(brier)),
                rmse: None,
                mae: None,
                r2: None,
            }
        }
        TrainObjective::Regression => {
            let n = eval_y.len().max(1) as f64;
            let mse = eval_y
                .iter()
                .zip(eval_raw.iter())
                .map(|(&y, &p)| (y - p).powi(2))
                .sum::<f64>()
                / n;
            let mae = eval_y
                .iter()
                .zip(eval_raw.iter())
                .map(|(&y, &p)| (y - p).abs())
                .sum::<f64>()
                / n;
            let mean_y = eval_y.iter().sum::<f64>() / n;
            let ss_tot: f64 = eval_y.iter().map(|&y| (y - mean_y).powi(2)).sum();
            let ss_res: f64 = eval_y
                .iter()
                .zip(eval_raw.iter())
                .map(|(&y, &p)| (y - p).powi(2))
                .sum();
            let r2 = if ss_tot > 1e-12 {
                1.0 - (ss_res / ss_tot)
            } else {
                0.0
            };
            TrainMetrics {
                train_rows: train_y.len(),
                valid_rows: valid_y.len(),
                train_loss,
                valid_loss,
                auc: None,
                accuracy: None,
                brier: None,
                rmse: Some(round6(mse.sqrt())),
                mae: Some(round6(mae)),
                r2: Some(round6(r2)),
            }
        }
    }
}

fn compute_auc(y: &[f64], scores: &[f64]) -> Option<f64> {
    let mut pairs: Vec<(f64, bool)> = scores
        .iter()
        .zip(y.iter())
        .map(|(&s, &yi)| (s, yi >= 0.5))
        .collect();
    let n_pos = pairs.iter().filter(|&&(_, p)| p).count();
    let n_neg = pairs.len().saturating_sub(n_pos);
    if n_pos == 0 || n_neg == 0 {
        return None;
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut rank_sum_pos = 0.0;
    let mut i = 0usize;
    while i < pairs.len() {
        let mut j = i + 1;
        while j < pairs.len() && (pairs[j].0 - pairs[i].0).abs() <= 1e-12 {
            j += 1;
        }
        let avg_rank = 0.5 * ((i + 1 + j) as f64);
        for item in &pairs[i..j] {
            if item.1 {
                rank_sum_pos += avg_rank;
            }
        }
        i = j;
    }
    let u = rank_sum_pos - ((n_pos * (n_pos + 1)) as f64) / 2.0;
    Some(u / ((n_pos * n_neg) as f64))
}

fn round6(v: f64) -> f64 {
    (v * 1_000_000.0).round() / 1_000_000.0
}
