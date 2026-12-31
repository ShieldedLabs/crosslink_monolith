//! Independent finite status eligibility relation; queue capacity is a premise.
pub fn accepted(current: bool, previous: Option<u64>, sequence: u64, request: Option<u64>) -> bool {
    let fresh = match previous {
        None => true,
        Some(old) => sequence > old,
    };
    let in_range = match request {
        None => true,
        Some(token) => token <= sequence,
    };
    current && fresh && in_range
}
