//! Statistical helper functions

/// Calculate the arithmetic mean of a dataset
pub fn mean(data: &[usize]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    data.iter().sum::<usize>() as f64 / data.len() as f64
}

/// Calculate the p-th percentile of a dataset
///
/// # Arguments
/// * `data` - The dataset (will be sorted internally)
/// * `p` - Percentile value (0-100)
///
/// # Returns
/// The value at the p-th percentile
pub fn percentile(data: &[usize], p: usize) -> usize {
    if data.is_empty() {
        return 0;
    }
    let mut sorted = data.to_vec();
    sorted.sort();
    let idx = (sorted.len() * p / 100).min(sorted.len() - 1);
    sorted[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mean() {
        assert_eq!(mean(&[]), 0.0);
        assert_eq!(mean(&[10]), 10.0);
        assert_eq!(mean(&[1, 2, 3, 4, 5]), 3.0);
    }

}
