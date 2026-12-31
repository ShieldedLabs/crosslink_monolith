// Verification fixture only. Appended as a test module to an isolated copy
// of v5.rs after checking its complete production source and fixtures.
#[cfg(test)]
mod stored_reads {
    use super::*;
    use std::{fs, path::PathBuf};

    fn count(bytes: &mut Vec<u8>, value: usize) {
        bytes.extend(u64::try_from(value).unwrap().to_le_bytes());
    }

    // A diagnostic encoding, independent of the certificate wire format.
    fn encode(data: &Read) -> Vec<u8> {
        let mut bytes = Vec::new();
        count(&mut bytes, data.scalars.len());
        for x in &data.scalars {
            for w in [x.c0, x.c1, x.c2] {
                bytes.extend(w.to_le_bytes());
            }
        }
        count(&mut bytes, data.openings.len());
        for queries in &data.openings {
            count(&mut bytes, queries.len());
            for query in queries {
                bytes.extend(query.leaf_index.to_le_bytes());
                count(&mut bytes, query.leaf.len());
                for word in &query.leaf {
                    bytes.extend(word.0.to_le_bytes());
                }
                count(&mut bytes, query.siblings.len());
                for sibling in &query.siblings {
                    bytes.extend(sibling);
                }
            }
        }
        bytes
    }

    #[test]
    fn fixture_records() -> Result<()> {
        let root = PathBuf::from(std::env::var_os("V5_STORED_FIXTURES").unwrap());
        let out = PathBuf::from(std::env::var_os("V5_STORED_OUTPUT").unwrap());
        let mut duplicates = 0;
        for stem in ["s1", "s2", "s8", "s32", "s256", "sparse", "h10", "h11"] {
            let public = fs::read(root.join(format!("{stem}.public")))?;
            let packet = fs::read(root.join(format!("{stem}.v5")))?;
            let st = decode_statement(&public).expect("pinned statement");
            assert_eq!(wire::encode(&st).as_slice(), public.as_slice());
            let (_, ctx, first) = verified_advice(&st, &packet)?;
            let (_, tail) = parse(&st, body(&packet)?)?;
            let second = read_equations(&ctx, tail)?;
            assert_eq!(first, second);
            let bytes = encode(&first);
            assert_eq!(bytes, encode(&second));
            let repeated: usize = first
                .openings
                .iter()
                .map(|op| {
                    let unique = op
                        .iter()
                        .map(|p| p.leaf_index)
                        .collect::<std::collections::BTreeSet<_>>();
                    op.len() - unique.len()
                })
                .sum();
            let queries = first.openings.iter().map(Vec::len).sum::<usize>();
            assert!(queries > repeated);
            duplicates += repeated;
            let mut changed = first.clone();
            changed.scalars[0].c2 ^= 1;
            assert_ne!(first, changed);
            let mut changed = first.clone();
            changed.openings[0][0].siblings[0][31] ^= 1;
            assert_ne!(first, changed);
            let mut changed = first.clone();
            changed.openings[0][0].leaf[0].0 ^= 1;
            assert_ne!(first, changed);
            let mut changed = first.clone();
            changed.openings[0].pop();
            assert_ne!(first, changed);
            fs::write(out.join(format!("{stem}.record")), &bytes)?;
            println!(
                "record\t{stem}\t{}\t{}\t{queries}\t{repeated}\t{}",
                first.scalars.len(),
                first.openings.len(),
                bytes.len()
            );
        }
        assert!(duplicates > 0, "need at least one repeated-query fixture");
        Ok(())
    }
}
