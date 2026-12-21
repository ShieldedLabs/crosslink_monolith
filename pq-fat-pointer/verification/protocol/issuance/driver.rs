// Test module only. Spliced into the existing fixture generator in a scratch
// build. The combined witness comes from earlier supplied test batches.
fn codec() -> impl Options {
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
}

fn checked_input(st: &[u8], raw: &[u8]) -> Result<Batch> {
    let s: Statement = codec().deserialize(st)?;
    let b: Batch = codec().deserialize(raw)?;
    ensure!(codec().serialize(&b)? == raw && codec().serialize(&s)? == st);
    ensure!(b.statement().map_err(anyhow::Error::msg)? == s);
    let ctx = &b.context;
    let root = pq_statement::leaf(ctx, 0, ctx.seats.next_power_of_two(), &b.rows)
        .map_err(anyhow::Error::msg)?;
    ensure!(root.root == s.roster && pq_statement::quorum(root.signed, root.total));
    Ok(b)
}

fn get_batch(stem: &str) -> Result<Batch> {
    checked_input(
        &fs::read(format!("{stem}.public"))?,
        &fs::read(format!("{stem}.batch"))?,
    )
}

fn public_request(stem: &str) -> Result<(Statement, Vec<u8>)> {
    let st = fs::read(format!("{stem}.public"))?;
    let s: Statement = codec().deserialize(&st)?;
    ensure!(codec().serialize(&s)? == st);
    let packet = fs::read(format!("{stem}.v4"))?;
    check(&s, &packet)?;
    Ok((s, packet))
}

fn invoke(st: &[u8], raw: &[u8], managed: bool) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
    let batch = checked_input(st, raw)?;
    let receipt = managed.then(|| raw.to_vec());
    let packet = generate(&batch)?;
    check(&codec().deserialize(st)?, &packet)?;
    Ok((packet, receipt))
}

fn pair(stem: &str) -> Result<()> {
    let st = fs::read(format!("{stem}.public"))?;
    let raw = fs::read(format!("{stem}.batch"))?;
    let (s, pinned) = public_request(stem)?;
    let (managed, receipt) = invoke(&st, &raw, true)?;
    let (outside, hidden) = invoke(&st, &raw, false)?;
    ensure!(managed == outside && managed == pinned);
    ensure!(receipt.as_ref() == Some(&raw) && hidden.is_none());
    ensure!(checked_input(&st[..st.len() - 1], &raw).is_err());
    ensure!(checked_input(&st, &raw[..raw.len() - 1]).is_err());
    let mut bad = raw.clone();
    // For the single signer the last byte is part of the signature.
    if s.context.seats == 1 {
        *bad.last_mut().unwrap() ^= 1;
        ensure!(checked_input(&st, &bad).is_err());
    }
    let n = s.context.bitmap.iter().map(|w| w.count_ones()).sum::<u32>();
    println!(
        "{}\t{n}\t{}\t{}\t{}",
        s.context.seats,
        pinned.len(),
        st.len() + receipt.unwrap().len(),
        hidden.map_or(0, |b| st.len() + b.len()),
    );
    Ok(())
}

// Build four valid source inputs from pinned test signatures. Each omits
// one eighth of the seats. C and D are negative controls for the join.
fn split(stem: &str, other: &str, dir: &str) -> Result<()> {
    let base = get_batch(stem)?;
    let alternate = get_batch(other)?;
    let n = base.rows.len();
    ensure!(n >= 8 && n.is_multiple_of(8) && n <= alternate.rows.len());
    ensure!(base.context.vote != alternate.context.vote);
    ensure!(base.rows.iter().all(|r| r.signature.is_some()));
    fs::create_dir(dir)?;
    for suffix in ["public", "v4"] {
        fs::copy(format!("{stem}.{suffix}"), format!("{dir}/target.{suffix}"))?;
    }
    for label in ["a", "b", "c", "d"] {
        let mut b = base.clone();
        let skip = if label == "a" { 0 } else { n - n / 8 };
        if label == "c" {
            b.rows[0].stake += 1;
        }
        if label == "d" {
            b.context.vote = alternate.context.vote;
            for (row, src) in b.rows.iter_mut().zip(&alternate.rows) {
                ensure!(row.key == src.key);
                row.signature.clone_from(&src.signature);
            }
        }
        for i in skip..skip + n / 8 {
            b.context.bitmap[i / 32] &= !(1 << (i % 32));
            b.rows[i].signature = None;
        }
        let s = b.statement().map_err(anyhow::Error::msg)?;
        let st = codec().serialize(&s)?;
        let raw = codec().serialize(&b)?;
        let (packet, receipt) = invoke(&st, &raw, true)?;
        ensure!(receipt == Some(raw.clone()));
        fs::write(format!("{dir}/{label}.public"), st)?;
        fs::write(format!("{dir}/{label}.batch"), raw)?;
        fs::write(format!("{dir}/{label}.v4"), packet)?;
    }
    Ok(())
}

fn rebuild(s: &Statement, roster: &[Seat], sources: &[&Batch]) -> Batch {
    let mut rows = roster.to_vec();
    for b in sources {
        if b.context.vote != s.context.vote
            || b.rows.len() != rows.len()
            || b.rows
                .iter()
                .zip(&rows)
                .any(|(x, y)| x.key != y.key || x.stake != y.stake)
        {
            continue;
        }
        // Indexing is justified by the preceding full ordered comparison.
        for (i, (row, src)) in rows.iter_mut().zip(&b.rows).enumerate() {
            if s.context.selected(i as u16) && row.signature.is_none() {
                row.signature.clone_from(&src.signature);
            }
        }
    }
    Batch {
        context: s.context.clone(),
        rows,
    }
}

fn source(stem: &str) -> Result<Batch> {
    public_request(stem)?;
    get_batch(stem)
}

// Invoked separately in a directory with no target.batch.
fn combine(dir: &str, out: &str) -> Result<()> {
    ensure!(!std::path::Path::new(&format!("{dir}/target.batch")).exists());
    let (s, packet) = public_request(&format!("{dir}/target"))?;
    let n = usize::from(s.context.seats);
    let roster: Vec<Seat> = parse(&packet)?[..ROSTER * n]
        .chunks_exact(ROSTER)
        .map(|r| Seat {
            key: r[..48].to_vec(),
            stake: u32::from_le_bytes(r[48..].try_into().unwrap()),
            signature: None,
        })
        .collect();
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|label| source(&format!("{dir}/{label}")));
    let (a, b, c, d) = (a?, b?, c?, d?);
    let used = |b: &Batch| b.rows.iter().filter(|r| r.signature.is_some()).count();
    let public = codec().serialize(&s)?;
    for (calls, count) in [
        (vec![], 0),
        (vec![&a], 7 * n / 8),
        (vec![&b], 7 * n / 8),
        (vec![&a, &a], 7 * n / 8),
        (vec![&a, &c], 7 * n / 8),
        (vec![&a, &d], 7 * n / 8),
        (vec![&c, &d], 0),
    ] {
        let partial = rebuild(&s, &roster, &calls);
        ensure!(used(&partial) == count);
        ensure!(checked_input(&public, &codec().serialize(&partial)?).is_err());
    }
    let target = rebuild(&s, &roster, &[&a, &b]);
    let raw = codec().serialize(&target)?;
    checked_input(&public, &raw)?;
    ensure!(raw == codec().serialize(&rebuild(&s, &roster, &[&b, &a]))?);
    ensure!(used(&target) == n);
    let overlap = a
        .rows
        .iter()
        .zip(&b.rows)
        .filter(|(x, y)| x.signature.is_some() && y.signature.is_some())
        .count();
    fs::write(out, &raw)?;
    println!(
        "{n}\t{}\t{}\t{overlap}\t{}\t{}",
        used(&a),
        used(&b),
        used(&target),
        raw.len()
    );
    Ok(())
}

pub fn origins() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, stem] if cmd == "pair" => pair(stem),
        [cmd, stem, other, dir] if cmd == "split" => split(stem, other, dir),
        [cmd, dir, file] if cmd == "combine" => combine(dir, file),
        _ => bail!("expected pair STEM | split STEM OTHER DIR | combine DIR OUTPUT"),
    }
}
