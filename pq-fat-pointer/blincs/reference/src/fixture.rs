use super::*;

const BUILT: usize = 8;

/// A key of [`VOTE_SHAPE`] for tests and timing, made in milliseconds. Its signatures verify, and
/// it is worthless as a key: only 2^8 top leaves are real. The other nodes a path needs are
/// invented, and it draws salts until the message selects a real leaf.
pub struct Fixture {
    secrets: Secrets,
    public: [u8; KEY_BYTES],
    built: Vec<Vec<Node>>,
    above: Vec<Node>,
}

impl Fixture {
    pub fn new(seed: &[u8; 32]) -> Self {
        let secrets = Secrets::new(seed, Shape::new(&VOTE_SHAPE).unwrap());
        let height = VOTE_SHAPE[1];
        let leaves = (0..1 << BUILT)
            .map(|leaf| secrets.one_time(1, leaf, &[0; CHAINS]).0)
            .collect();
        let mut heap = 1 << (usize::from(height) - BUILT);
        let built = secrets.tree(leaves, heap, |heap| at::tree_node(1, 0, height, heap));
        let above = invented(&built[0][0], 0, usize::from(height) - BUILT);
        let mut root = built[BUILT][0];
        for sibling in &above {
            heap >>= 1;
            let counter = at::tree_node(1, 0, height, heap);
            root = node(&secrets.p_words, &[root, *sibling].concat(), counter);
        }
        let public = secrets.public(&root);
        Self {
            secrets,
            public,
            built,
            above,
        }
    }

    pub fn public(&self) -> [u8; KEY_BYTES] {
        self.public
    }

    pub fn sign(&self, ctx: &[u8], msg: &[u8]) -> Vec<u8> {
        let s = &self.secrets;
        let message = framed(ctx, msg);
        let bottom = VOTE_SHAPE[0];
        let (r, chosen, position) = (0u64..)
            .find_map(|i| {
                let r = *blake3::keyed_hash(&s.p, &[&i.to_le_bytes(), &message[..]].concat())
                    .as_bytes();
                let (chosen, position) = s.select(&self.public, &r, &message);
                (position >> bottom < 1 << BUILT).then_some((r, chosen, position))
            })
            .unwrap();

        let mut t = Recorder {
            key: s.p_words,
            calls: vec![],
        };
        let mut roots = vec![];
        let mut fors = vec![];
        for (tree, leaf) in chosen.into_iter().enumerate() {
            let (tree, leaf) = (tree as u64, u64::from(leaf));
            let opened = invented(&r[..16].try_into().unwrap(), tree, 1 + TREE_HEIGHT);
            let start = t.node(&opened[0], at::fors(at::LEAF, position, tree, leaf));
            let path = opened[1..].iter().map(|x| &x[..]);
            roots.push(t.climb(start, 1 << TREE_HEIGHT | leaf, path, |heap| {
                at::fors(at::NODE, position, tree, heap)
            }));
            fors.push(opened);
        }
        let root = s.fold_roots(position, &roots);

        let (leaf, mut layers) = s.one_time(0, position, &digits_of(&root));
        let siblings = invented(&leaf, 0, usize::from(bottom));
        let above = position >> bottom;
        let heap = 1 << bottom | (position - (above << bottom));
        let root = t.climb(leaf, heap, siblings.iter().map(|x| &x[..]), |heap| {
            at::tree_node(0, above, bottom, heap)
        });
        layers.extend(siblings);
        layers.extend(s.one_time(1, above, &digits_of(&root)).1);
        layers.extend(path(&self.built, above as usize));
        layers.extend(&self.above);
        s.assemble(&r, &fors, &layers)
    }
}

fn invented(from: &Node, index: u64, count: usize) -> Vec<Node> {
    let mut nodes = vec![[0; 16]; count];
    blake3::Hasher::new()
        .update(from)
        .update(&index.to_le_bytes())
        .finalize_xof()
        .fill(nodes.as_flattened_mut());
    nodes
}
