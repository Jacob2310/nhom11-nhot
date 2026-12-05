//! CSV export utilities

use std::io::Write;

/// Export F_s(1) values to a CSV file
///
/// The values are sorted from lowest to highest, with cumulative sum
/// for visualizing "minimum insertions needed to attack x leaves".
///
/// # Arguments
/// * `fs1_values` - The F_s(1) values to export
/// * `output_path` - Path to the output CSV file
///
/// # Returns
/// `Ok(())` on success, or an IO error
pub fn export_fs1_csv(fs1_values: &[usize], output_path: &str) -> std::io::Result<()> {
    let mut file = std::fs::File::create(output_path)?;

    // Sort values
    let mut sorted = fs1_values.to_vec();
    sorted.sort();

    // Write CSV header
    writeln!(file, "rank,fs1,cumsum")?;

    // Write data with cumulative sum
    let mut cumsum = 0usize;
    for (i, fs1) in sorted.iter().enumerate() {
        cumsum += fs1;
        writeln!(file, "{},{},{}", i + 1, fs1, cumsum)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn test_export_fs1_csv() {
        let temp_path = "/tmp/test_fs1.csv";
        let values = vec![3, 1, 4, 1, 5];

        export_fs1_csv(&values, temp_path).unwrap();

        let mut content = String::new();
        std::fs::File::open(temp_path)
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();

        assert!(content.contains("rank,fs1,cumsum"));
        assert!(content.contains("1,1,1"));  // First sorted value
        assert!(content.contains("2,1,2"));  // Second sorted value (cumsum = 1+1)

        std::fs::remove_file(temp_path).ok();
    }
}
