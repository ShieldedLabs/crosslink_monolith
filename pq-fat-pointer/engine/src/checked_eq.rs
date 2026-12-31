use primitives::field::F192;

fn double_weights(weights: &mut Vec<F192>, challenge: F192) {
    let half = weights.len();
    let mut i = 0;
    while i < half {
        weights.push(weights[i] * challenge);
        i += 1;
    }
    let mut i = 0;
    while i < half {
        weights[i] = weights[i] + weights[half + i];
        i += 1;
    }
}

pub(crate) fn eq_table_checked(point: &[F192]) -> Vec<F192> {
    let mut weights = Vec::with_capacity(1 << point.len());
    weights.push(F192::ONE);
    let mut i = 0;
    while i < point.len() {
        double_weights(&mut weights, point[i]);
        i += 1;
    }
    weights
}
