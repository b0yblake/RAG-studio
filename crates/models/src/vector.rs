//! Vector checks and storage form (little-endian f32).

use crate::ModelError;

/// Checks a raw model output and returns it with unit length: exactly
/// `dims` values, all finite, not all zero.
pub fn checked_unit(mut vector: Vec<f32>, dims: usize) -> Result<Vec<f32>, ModelError> {
    if vector.len() != dims {
        return Err(ModelError::DimensionMismatch {
            expected: dims,
            got: vector.len(),
        });
    }
    if vector.iter().any(|x| !x.is_finite()) {
        return Err(ModelError::InvalidVector("not_finite"));
    }
    let norm = vector
        .iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm < 1e-6 {
        return Err(ModelError::InvalidVector("zero_norm"));
    }
    for x in &mut vector {
        *x = (f64::from(*x) / norm) as f32;
    }
    Ok(vector)
}

/// Dot product; the cosine for unit vectors.
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub fn encode(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `None` unless `bytes` holds exactly `dims` finite values.
pub fn decode(bytes: &[u8], dims: usize) -> Option<Vec<f32>> {
    if bytes.len() != dims * 4 {
        return None;
    }
    let vector: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    vector.iter().all(|x| x.is_finite()).then_some(vector)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nan_infinity_zero_and_wrong_length_are_refused() {
        assert_eq!(
            checked_unit(vec![1.0, f32::NAN, 0.0], 3),
            Err(ModelError::InvalidVector("not_finite"))
        );
        assert_eq!(
            checked_unit(vec![f32::INFINITY, 0.0, 0.0], 3),
            Err(ModelError::InvalidVector("not_finite"))
        );
        assert_eq!(
            checked_unit(vec![0.0; 3], 3),
            Err(ModelError::InvalidVector("zero_norm"))
        );
        assert_eq!(
            checked_unit(vec![1.0; 4], 3),
            Err(ModelError::DimensionMismatch {
                expected: 3,
                got: 4
            })
        );
    }

    #[test]
    fn vectors_come_back_with_unit_length_and_round_trip() {
        let v = checked_unit(vec![3.0, 4.0, 0.0], 3).expect("valid");
        assert!((dot(&v, &v) - 1.0).abs() < 1e-6);
        assert_eq!(v, vec![0.6, 0.8, 0.0]);
        let bytes = encode(&v);
        assert_eq!(bytes.len(), 12);
        assert_eq!(decode(&bytes, 3), Some(v));
        assert_eq!(decode(&bytes, 4), None, "wrong dimensions");
        assert_eq!(decode(&encode(&[f32::NAN, 0.0, 1.0]), 3), None);
    }
}
