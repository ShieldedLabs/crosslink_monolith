// This file is inside the projected circuit module so that it can use
// the pinned Execution interface and rounds verbatim.
use crate::{F, node};
#[derive(Copy, Clone)]
enum Inst {
    Add(usize, usize, usize),
    Mix(usize, usize, usize),
}
#[derive(Default)]
struct Recorder(Vec<Inst>, usize);
impl Execution for Recorder {
    type Word = usize;
    fn add(&mut self, a: &usize, b: &usize) -> usize {
        self.0.push(Inst::Add(*a, *b, self.1));
        self.1 += 1;
        375 + self.0.len()
    }
    fn mix(&mut self, a: &usize, b: &usize, r: u32) -> usize {
        self.0.push(Inst::Mix(*a, *b, r as usize));
        375 + self.0.len()
    }
}

pub(super) fn check() {
    let mut t = Recorder::default();
    let mut s = [0, 1, 2, 3, 4, 5, 6, 7, 372, 373, 374, 375, 24, 25, 26, 27];
    rounds(&mut t, &mut s, std::array::from_fn(|i| 8 + i));
    assert_eq!((t.0.len(), t.1, TRIPLES), (560, 336, 11008));
    assert_eq!(IV, [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a]);
    let xs: Vec<F> = (0..11904).map(|i| node(5, i, 0)).collect();
    let active = node(6, 0, 0);
    let mut observed = vec![Triple::default(); TRIPLES];
    wires(&xs, active, &mut observed);
    let mut v: Vec<[F; 32]> = xs.chunks_exact(32).map(|w| w.try_into().unwrap()).collect();
    v.extend(IV.map(|w| std::array::from_fn(|j| if w >> j & 1 == 1 { active } else { F::ZERO })));
    let mut expected = Vec::new();
    for &op in &t.0 {
        let word = std::array::from_fn(|j| match op {
            Inst::Mix(a, b, r) => v[a][(j + r) % 32] + v[b][(j + r) % 32],
            Inst::Add(a, b, n) => {
                let prev = if j > 0 { v[36 + n][j - 1] } else { F::ZERO };
                expected.push(Triple {
                    x: v[a][j] + prev,
                    y: v[b][j] + prev,
                    z: prev + v[36 + n][j],
                });
                v[a][j] + prev + v[b][j]
            }
        });
        v.push(word);
    }
    for i in 0..8 {
        for j in 0..32 {
            expected.push(Triple {
                x: F::ZERO,
                y: F::ZERO,
                z: v[s[i]][j] + v[s[i + 8]][j] + v[28 + i][j],
            });
        }
    }
    assert_eq!(observed.len(), expected.len());
    for (x, y) in observed.iter().zip(&expected) {
        assert_eq!(x, y);
    }
    let symbolic: Vec<_> = (0..TRIPLES)
        .map(|i| Triple {
            x: node(7, i, 0),
            y: node(7, i, 1),
            z: node(7, i, 2),
        })
        .collect();
    let (actual, iv) = transpose(&symbolic);
    let (coeff, c) = reverse(&t.0, &s, &symbolic);
    assert_eq!(iv, c);
    assert_eq!(actual.len(), coeff.len());
    for (a, b) in actual.iter().zip(&coeff) {
        assert_eq!(a, b);
    }
    let rho = node(8, 0, 0);
    let beta = node(9, 0, 0);
    let reduction = crate::Reduction::new(rho, vec![]);
    let p: Vec<_> = (0..14).map(|i| node(3, 14, i)).collect();
    let mem: Vec<_> = (0..4).map(|i| node(3, 4, i)).collect();
    let (actual, iv) = crate::wiring(&reduction, &p, &mem, beta, false);
    let square = beta * beta;
    let mut power = F::ONE;
    let mut weights = Vec::new();
    for i in 0..11008 {
        let eq = node(4, 14, i);
        let x = eq * power;
        weights.push(Triple {
            x,
            y: eq * beta,
            z: x * square,
        });
        power *= rho;
    }
    let (mut coeff, c) = reverse(&t.0, &s, &weights);
    for i in 0..18 {
        let first = node(4, 4, i / 2) * square * beta;
        let mut weight = if i % 2 == 0 { first } else { first * beta };
        for j in 0..64 {
            coeff[64 * i + j] += weight;
            weight *= F::new(2, 0, 0);
        }
    }
    coeff.resize(16384, F::ZERO);
    assert_eq!(iv, c);
    assert_eq!(actual.len(), coeff.len());
    for (a, b) in actual.iter().zip(&coeff) {
        assert_eq!(a, b);
    }
    println!(
        "module\npublic import FlatTranspose.Projection\n@[expose] public section\nnamespace FlatTranspose\n\n-- Emitted by the pinned Rust rounds using Recorder.\ndef tape : List Op := ["
    );
    for (i, op) in t.0.iter().enumerate() {
        let comma = if i + 1 < t.0.len() { "," } else { "]" };
        match op {
            Inst::Add(a, b, n) => println!("  .add {a} {b} {n}{comma}"),
            Inst::Mix(a, b, r) => println!("  .mix {a} {b} {r}{comma}"),
        }
    }
    println!("\ndef state (i : Nat) : Nat := (#{s:?} : Array Nat)[i]?.getD 0\n\nend FlatTranspose");
    eprintln!(
        "Symbolic expression checks passed for all 33,024 wires, 11,904 coefficients and 16,384 GKR coefficients, including IV constants."
    );
}
fn reverse(t: &[Inst], s: &[usize; 16], weights: &[Triple]) -> (Vec<F>, F) {
    let mut adj = vec![[F::ZERO; 32]; 376 + t.len()];
    for i in 0..8 {
        for j in 0..32 {
            let w = weights[10752 + 32 * i + j].z;
            adj[s[i]][j] += w;
            adj[s[i + 8]][j] += w;
            adj[28 + i][j] += w;
        }
    }
    for k in (0..t.len()).rev() {
        for j in 0..32 {
            let w = adj[376 + k][j];
            match t[k] {
                Inst::Mix(a, b, r) => {
                    adj[a][(j + r) % 32] += w;
                    adj[b][(j + r) % 32] += w;
                }
                Inst::Add(a, b, n) => {
                    let g = weights[32 * n + j];
                    adj[a][j] += w + g.x;
                    adj[b][j] += w + g.y;
                    adj[36 + n][j] += g.z;
                    if j > 0 {
                        adj[36 + n][j - 1] += w + g.x + g.y + g.z;
                    }
                }
            }
        }
    }
    let mut c = F::ZERO;
    for i in 0..4 {
        for j in 0..32 {
            if IV[i] >> j & 1 == 1 {
                c += adj[372 + i][j];
            }
        }
    }
    (adj[..372].iter().flatten().copied().collect(), c)
}
