use pq_statement::*;
use std::sync::OnceLock;

fn batch() -> Batch {
    static FIXTURE: OnceLock<Batch> = OnceLock::new();
    FIXTURE
        .get_or_init(|| {
            let vote = Vote {
                namespace: [3; 32],
                tfc_hash: [63; 32],
                height: 10,
                round: PRECOMMIT | 7,
            };
            let mut context = Context {
                vote,
                seats: 3,
                bitmap: [0; 32],
            };
            context.bitmap[0] = 3;
            let rows = (1..=3)
                .map(|i| {
                    let key = pq_blincs::FixtureKey::new([i; 32]);
                    let pk = key.public();
                    Seat {
                        key: pk.to_vec(),
                        stake: u32::from(4 - i),
                        signature: (i < 3).then(|| key.sign(&vote.message(&pk)).to_vec()),
                    }
                })
                .collect();
            Batch { context, rows }
        })
        .clone()
}

fn leaf(b: &Batch, start: u16, width: u16) -> Result<Journal, &'static str> {
    Request {
        image: [1; 8],
        context: b.context.clone(),
        task: b.leaf(start, width)?,
    }
    .evaluate(|_| Err("leaf requested a proof"))
}

fn merge(
    b: &Batch,
    children: &[Journal],
    authenticated: &[Journal],
) -> Result<Journal, &'static str> {
    let nodes = children
        .iter()
        .map(|j| match j {
            Journal::Partial(_, _, n) => n.clone(),
            _ => panic!(),
        })
        .collect();
    Request {
        image: [1; 8],
        context: b.context.clone(),
        task: Task::Merge(nodes),
    }
    .evaluate(|j| authenticated.contains(j).then_some(()).ok_or("unproven"))
}

#[test]
fn every_tree_shape_agrees_including_padding() {
    let b = batch();
    let expected = Journal::Certificate([1; 8], b.statement().unwrap());
    let leaves: Vec<_> = (0..4).map(|i| leaf(&b, i, 1).unwrap()).collect();
    let pair: Vec<_> = leaves
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| merge(&b, c, &leaves).unwrap())
        .collect();
    assert_eq!(leaf(&b, 0, 4).unwrap(), expected);
    assert_eq!(merge(&b, &pair, &pair).unwrap(), expected);
    assert_eq!(merge(&b, &leaves, &leaves).unwrap(), expected);
    assert_eq!(leaf(&b, 2, 2).unwrap(), pair[1]);
    assert!(merge(&b, &leaves, &leaves[..3]).is_err());
    for (x, y) in [(0, 0), (1, 0), (1, 2), (0, 2), (3, 2)] {
        assert!(merge(&b, &[leaves[x].clone(), leaves[y].clone()], &leaves).is_err());
    }
    for (start, width) in [(1, 2), (0, 0), (0, 3), (4, 1), (0, 8), (65535, 1)] {
        assert!(b.leaf(start, width).is_err());
    }
}

#[test]
fn wrong_context_rejects_even_authentic_children() {
    let b = batch();
    let nodes = [leaf(&b, 0, 2).unwrap(), leaf(&b, 2, 2).unwrap()];
    let mut other = b.clone();
    other.context.vote.round += 1;
    assert!(merge(&other, &nodes, &nodes).is_err());
    other = b.clone();
    other.context.bitmap[0] ^= 4;
    assert!(merge(&other, &nodes, &nodes).is_err());
    let mut swapped = nodes.clone();
    if let Journal::Partial(id, _, n) = &mut swapped[0] {
        id[4] += 1;
        n.signed -= 1;
    }
    assert!(merge(&b, &swapped, &nodes).is_err());
    assert!(merge(&b, &nodes, &swapped).is_err());
}

#[test]
fn quorum_is_strict_and_includes_unsigned_stake() {
    let mut b = batch();
    b.rows[0].stake = 2;
    b.rows[2].stake = 2;
    assert_eq!(leaf(&b, 0, 4), Err("insufficient stake"));
    b.rows[0].stake += 1;
    assert!(leaf(&b, 0, 4).is_ok());
    b.rows[0].stake = 0;
    assert!(leaf(&b, 0, 4).is_err());
    b.rows[0].stake = u32::MAX;
    assert!(leaf(&b, 0, 4).is_ok());
    assert!(!quorum(0, 0));
    assert!(!quorum(2, 3));
    assert!(quorum(3, 4));
}

#[test]
fn reject_modified_witness_or_vote() {
    let mutations: &[fn(&mut Batch)] = &[
        |b| b.rows[0].signature.as_mut().unwrap()[819] ^= 1,
        |b| b.rows[0].signature.as_mut().unwrap().truncate(123),
        |b| b.rows[0].signature = None,
        |b| b.rows[2].signature = b.rows[0].signature.clone(),
        |b| b.rows[0].key[0] ^= 1,
        |b| b.context.vote.tfc_hash[0] ^= 1,
        |b| b.context.vote.namespace[0] ^= 1,
        |b| b.context.vote.height += 1,
        |b| b.context.vote.round += 1,
        |b| b.context.vote.round = 3,
        |b| b.context.bitmap[31] = u32::MAX,
        |b| b.context.seats = 0,
        |b| b.context.seats = MAX + 1,
        |b| b.context.bitmap[0] ^= 1,
    ];
    for (i, f) in mutations.iter().enumerate() {
        let mut b = batch();
        f(&mut b);
        assert!(leaf(&b, 0, 4).is_err(), "mutation {i}");
    }
    let mut b = batch();
    b.rows[1] = b.rows[0].clone();
    assert!(b.statement().is_err());
}
