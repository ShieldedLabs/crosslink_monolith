
pub fn scale_once(r: E, uses: usize, x: E) -> E {
    Scaler::new(r, uses).mul(x)
}
