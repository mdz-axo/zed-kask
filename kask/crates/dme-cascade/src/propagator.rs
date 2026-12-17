//! Finite-difference cascade propagators and response-dimension receipts.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::model::{CheckpointReceipt, checkpoint_dir, read_checkpoint_tensor};
use super::recorder::{TrajectoryReceipt, read_receipt, verify_checkpoint_files};
use super::{CASCADE_HARNESS, ParameterId, ParameterSelector};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropagationPair {
    pub source: ParameterId,
    pub plus_receipt: String,
    pub minus_receipt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropagationManifest {
    pub pairs: Vec<PropagationPair>,
    pub created_unix_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropagationReceipt {
    pub harness: String,
    pub status: String,
    pub source: ParameterSelector,
    pub target: ParameterSelector,
    pub source_ids: Vec<ParameterId>,
    pub target_ids: Vec<ParameterId>,
    pub horizon_step: u64,
    pub delta_plus: f32,
    pub delta_minus: f32,
    pub response: Vec<Vec<f32>>,
    pub frobenius_norm: f32,
    pub effective_dimension: f32,
    pub numerical_rank: usize,
    pub nonreciprocity: Option<f32>,
    pub per_layer_response: BTreeMap<usize, f32>,
    pub propagation_depth: usize,
}

fn last_checkpoint(receipt: &TrajectoryReceipt) -> Result<&CheckpointReceipt> {
    receipt
        .checkpoints
        .last()
        .context("trajectory has no checkpoints")
}

/// The conditional pathwise derivative is only defined when the two
/// trajectories share the same nonintervened state, exogenous schedule,
/// data order, and stochastic draws, and differ only by the signed
/// intervention at the declared source coordinate.
fn ensure_coupled(
    plus: &TrajectoryReceipt,
    minus: &TrajectoryReceipt,
    source: ParameterId,
) -> Result<()> {
    ensure!(
        plus.initial_state_sha256 == minus.initial_state_sha256,
        "plus/minus initial states differ for {source}"
    );
    ensure!(
        plus.schedule_sha256 == minus.schedule_sha256,
        "plus/minus schedules differ for {source}"
    );
    ensure!(
        plus.data_order_sha256 == minus.data_order_sha256,
        "plus/minus data orders differ for {source}"
    );
    ensure!(
        plus.stochastic_draws_sha256 == minus.stochastic_draws_sha256,
        "plus/minus stochastic draws differ for {source}"
    );
    ensure!(
        plus.model.weights_sha256 == minus.model.weights_sha256
            && plus.model.config_sha256 == minus.model.config_sha256
            && plus.model.tokenizer_sha256 == minus.model.tokenizer_sha256,
        "plus/minus model identities differ for {source}"
    );
    let plus_intervention = plus
        .config
        .intervention
        .as_ref()
        .context("plus receipt has no intervention")?;
    let minus_intervention = minus
        .config
        .intervention
        .as_ref()
        .context("minus receipt has no intervention")?;
    ensure!(
        plus_intervention.step == minus_intervention.step,
        "plus/minus intervention steps differ for {source}"
    );
    ensure!(
        plus_intervention.parameter == source && minus_intervention.parameter == source,
        "plus/minus intervention source does not match manifest pair {source}"
    );
    ensure!(
        plus_intervention.delta == -minus_intervention.delta,
        "plus/minus deltas are not antisymmetric for {source}"
    );
    Ok(())
}

fn response_column(
    plus: &TrajectoryReceipt,
    minus: &TrajectoryReceipt,
    source: ParameterId,
    target_ids: &[ParameterId],
) -> Result<Vec<f32>> {
    ensure_coupled(plus, minus, source)?;
    let plus_checkpoint = last_checkpoint(plus)?;
    let minus_checkpoint = last_checkpoint(minus)?;
    ensure!(
        plus_checkpoint.step == minus_checkpoint.step,
        "plus/minus horizons differ: {} vs {}",
        plus_checkpoint.step,
        minus_checkpoint.step
    );
    let plus_dir = checkpoint_dir(plus_checkpoint);
    let minus_dir = checkpoint_dir(minus_checkpoint);
    let plus_delta = plus
        .config
        .intervention
        .as_ref()
        .context("plus receipt has no intervention")?
        .delta;
    let minus_delta = minus
        .config
        .intervention
        .as_ref()
        .context("minus receipt has no intervention")?
        .delta;
    let denominator = plus_delta - minus_delta;
    ensure!(
        denominator.abs() > f32::EPSILON,
        "plus/minus intervention deltas are identical"
    );

    let mut column = Vec::with_capacity(target_ids.len());
    for id in target_ids {
        let plus_values = read_checkpoint_tensor(&plus_dir, *id)?;
        let minus_values = read_checkpoint_tensor(&minus_dir, *id)?;
        ensure!(
            plus_values.len() == minus_values.len(),
            "plus/minus tensor length mismatch for {id}"
        );
        let plus_value = plus_values
            .get(id.index)
            .with_context(|| format!("plus checkpoint lacks index {} for {id}", id.index))?;
        let minus_value = minus_values
            .get(id.index)
            .with_context(|| format!("minus checkpoint lacks index {} for {id}", id.index))?;
        column.push((plus_value - minus_value) / denominator);
    }
    Ok(column)
}

fn jacobi_eigenvalues(mut matrix: Vec<Vec<f64>>) -> Vec<f64> {
    let n = matrix.len();
    if n == 0 {
        return Vec::new();
    }
    for _ in 0..100 {
        let mut p = 0usize;
        let mut q = 0usize;
        let mut max_off = 0.0f64;
        for (i, row) in matrix.iter().enumerate() {
            for (j, value) in row.iter().enumerate().skip(i + 1) {
                let value = value.abs();
                if value > max_off {
                    max_off = value;
                    p = i;
                    q = j;
                }
            }
        }
        if max_off < 1e-12 {
            break;
        }
        let app = matrix[p][p];
        let aqq = matrix[q][q];
        let apq = matrix[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        for row in &mut matrix {
            let akp = row[p];
            let akq = row[q];
            row[p] = c * akp - s * akq;
            row[q] = s * akp + c * akq;
        }
        for k in 0..n {
            let apk = matrix[p][k];
            let aqk = matrix[q][k];
            matrix[p][k] = c * apk - s * aqk;
            matrix[q][k] = s * apk + c * aqk;
        }
        matrix[p][q] = 0.0;
        matrix[q][p] = 0.0;
    }
    (0..n).map(|index| matrix[index][index]).collect()
}

fn response_metrics(response: &[Vec<f32>]) -> (f32, f32, usize, Option<f32>) {
    let rows = response.len();
    let cols = response.first().map_or(0, Vec::len);
    let frobenius = response
        .iter()
        .flat_map(|row| row.iter())
        .map(|value| value * value)
        .sum::<f32>()
        .sqrt();
    if rows == 0 || cols == 0 {
        return (frobenius, 0.0, 0, None);
    }

    let (left, right) = if rows <= cols {
        (rows, cols)
    } else {
        (cols, rows)
    };
    let mut gram = vec![vec![0.0f64; left]; left];
    for i in 0..left {
        for j in 0..=i {
            let mut dot = 0.0f64;
            for k in 0..right {
                let (a, b) = if rows <= cols {
                    (response[i][k], response[j][k])
                } else {
                    (response[k][i], response[k][j])
                };
                dot += f64::from(a) * f64::from(b);
            }
            gram[i][j] = dot;
            gram[j][i] = dot;
        }
    }
    let eigenvalues = jacobi_eigenvalues(gram);
    let positive: Vec<f64> = eigenvalues
        .into_iter()
        .map(|value| value.max(0.0))
        .collect();
    let sum: f64 = positive.iter().sum();
    let sum_squares: f64 = positive.iter().map(|value| value * value).sum();
    let effective_dimension = if sum_squares > 0.0 {
        (sum * sum / sum_squares) as f32
    } else {
        0.0
    };
    let max_eigen = positive.iter().copied().fold(0.0f64, f64::max);
    let tolerance = max_eigen * (rows.max(cols) as f64) * f64::from(f32::EPSILON);
    let numerical_rank = positive.iter().filter(|value| **value > tolerance).count();

    let nonreciprocity = if rows == cols {
        let mut difference = 0.0f32;
        for i in 0..rows {
            for j in 0..cols {
                let delta = response[i][j] - response[j][i];
                difference += delta * delta;
            }
        }
        Some(difference.sqrt() / (frobenius + f32::EPSILON))
    } else {
        None
    };

    (
        frobenius,
        effective_dimension,
        numerical_rank,
        nonreciprocity,
    )
}

pub fn propagate(
    manifest_path: &Path,
    source: &ParameterSelector,
    target: &ParameterSelector,
    out: &Path,
) -> Result<PropagationReceipt> {
    let raw = fs::read_to_string(manifest_path)
        .with_context(|| format!("read {}", manifest_path.display()))?;
    let manifest: PropagationManifest =
        serde_json::from_str(&raw).context("parse propagation manifest")?;
    let source_ids = source.ids();
    let target_ids = target.ids();
    ensure!(!source_ids.is_empty(), "source selector is empty");
    ensure!(!target_ids.is_empty(), "target selector is empty");

    let mut columns = Vec::new();
    let mut horizon_step = 0u64;
    let mut delta_plus = 0.0f32;
    let mut delta_minus = 0.0f32;
    for (pair_index, source_id) in source_ids.iter().enumerate() {
        let pair = manifest
            .pairs
            .iter()
            .find(|pair| pair.source == *source_id)
            .with_context(|| format!("manifest has no pair for {source_id}"))?;
        let plus = read_receipt(Path::new(&pair.plus_receipt))?;
        let minus = read_receipt(Path::new(&pair.minus_receipt))?;
        ensure!(
            verify_checkpoint_files(&plus)?,
            "plus receipt failed checkpoint verification for {source_id}"
        );
        ensure!(
            verify_checkpoint_files(&minus)?,
            "minus receipt failed checkpoint verification for {source_id}"
        );
        let plus_checkpoint = last_checkpoint(&plus)?;
        let minus_checkpoint = last_checkpoint(&minus)?;
        ensure!(
            plus_checkpoint.step == minus_checkpoint.step,
            "plus/minus horizons differ for {source_id}"
        );
        let pair_delta_plus = plus
            .config
            .intervention
            .as_ref()
            .context("plus receipt has no intervention")?
            .delta;
        let pair_delta_minus = minus
            .config
            .intervention
            .as_ref()
            .context("minus receipt has no intervention")?
            .delta;
        if pair_index == 0 {
            horizon_step = plus_checkpoint.step;
            delta_plus = pair_delta_plus;
            delta_minus = pair_delta_minus;
        } else {
            ensure!(
                plus_checkpoint.step == horizon_step,
                "pair horizons differ across the manifest"
            );
            ensure!(
                pair_delta_plus == delta_plus && pair_delta_minus == delta_minus,
                "pair perturbation sizes differ across the manifest"
            );
        }
        columns.push(response_column(&plus, &minus, *source_id, &target_ids)?);
    }

    let mut response = vec![vec![0.0f32; source_ids.len()]; target_ids.len()];
    for (column_index, column) in columns.iter().enumerate() {
        for (row_index, value) in column.iter().enumerate() {
            response[row_index][column_index] = *value;
        }
    }
    let (frobenius_norm, effective_dimension, numerical_rank, nonreciprocity) =
        response_metrics(&response);

    let mut per_layer_response = BTreeMap::new();
    for (row_index, id) in target_ids.iter().enumerate() {
        let sum = response[row_index]
            .iter()
            .map(|value| value * value)
            .sum::<f32>();
        *per_layer_response.entry(id.layer).or_insert(0.0) += sum;
    }
    for value in per_layer_response.values_mut() {
        *value = value.sqrt();
    }
    let max_layer = per_layer_response.values().copied().fold(0.0f32, f32::max);
    let propagation_depth = per_layer_response
        .iter()
        .filter(|(_, value)| **value > max_layer * 1e-6)
        .map(|(layer, _)| *layer)
        .max()
        .unwrap_or(0);

    let receipt = PropagationReceipt {
        harness: CASCADE_HARNESS.to_string(),
        status: "ok".to_string(),
        source: source.clone(),
        target: target.clone(),
        source_ids,
        target_ids,
        horizon_step,
        delta_plus,
        delta_minus,
        response,
        frobenius_norm,
        effective_dimension,
        numerical_rank,
        nonreciprocity,
        per_layer_response,
        propagation_depth,
    };
    let bytes = serde_json::to_vec_pretty(&receipt)?;
    fs::write(out, &bytes).with_context(|| format!("write {}", out.display()))?;
    Ok(receipt)
}

pub fn write_manifest(path: &Path, manifest: &PropagationManifest) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(manifest)?;
    fs::write(path, &bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

pub fn manifest_path(out_dir: &Path) -> PathBuf {
    out_dir.join("manifest.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_response_has_full_rank_and_unit_dimension() {
        let response = vec![vec![1.0, 0.0], vec![0.0, 1.0]];
        let (norm, dimension, rank, nonreciprocity) = response_metrics(&response);
        assert!((norm - 2.0f32.sqrt()).abs() < 1e-6);
        assert!((dimension - 2.0).abs() < 1e-5);
        assert_eq!(rank, 2);
        assert_eq!(nonreciprocity, Some(0.0));
    }

    #[test]
    fn rank_one_response_has_unit_effective_dimension() {
        let response = vec![vec![1.0, 2.0], vec![2.0, 4.0]];
        let (_norm, dimension, rank, _nonreciprocity) = response_metrics(&response);
        assert!((dimension - 1.0).abs() < 1e-5);
        assert_eq!(rank, 1);
    }

    #[test]
    fn nonreciprocal_response_is_reported() {
        let response = vec![vec![0.0, 1.0], vec![0.0, 0.0]];
        let (_norm, _dimension, _rank, nonreciprocity) = response_metrics(&response);
        assert!(nonreciprocity.is_some_and(|value| value > 0.0));
    }
}
