//! Transport BFT inbox relation. Two resident messages from distinct keys,
//! then a third message. All residents already fit and the consumer is attached.
//! Only a structurally valid status on a matching current-roster session
//! with no existing message has priority. A stale resident has no protection.
#[derive(Clone, Copy)]
pub struct Record {
    pub key: usize,
    pub bytes: usize,
    pub matching: bool,
    pub tier: usize, // 0 ordinary, 1 next, 2 current
}

pub fn retained(
    records: [Record; 3],
    byte_cap: usize,
    count_cap: usize,
    peer_bytes: usize,
    status: bool,
) -> Vec<usize> {
    let new = records[2];
    let mut kept = vec![0, 1];
    let present = records[..2].iter().any(|r| r.key == new.key);
    if present || new.bytes > peer_bytes {
        return kept; // one message per key in this slice
    }
    let bytes = records.iter().map(|r| r.bytes).sum::<usize>();
    if count_cap >= 3 && bytes <= byte_cap {
        return vec![0, 1, 2];
    }
    if status && new.matching && new.tier == 2 {
        // Among all possible single deletions choose the latest one that fits.
        let eligible = (0..2).filter(|&i| {
            let old = records[i];
            (!old.matching || old.tier == 0) && bytes - old.bytes <= byte_cap
        });
        if let Some(i) = eligible.max() {
            kept.remove(i);
            kept.push(2);
        }
    }
    kept
}
