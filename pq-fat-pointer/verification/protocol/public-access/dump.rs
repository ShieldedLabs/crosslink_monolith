// Compiled beside the existing v4 test driver, in a scratch copy.
// Emit only on successful verification and complete proof consumption.
pub fn dump() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [statement, packet, output] = args.as_slice() else {
        bail!("use dump STATEMENT V4 EVENTS")
    };
    let st = fs::read(statement)?;
    let s: Statement = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize(&st)?;
    let bytes = fs::read(packet)?;
    let body = parse(&bytes)?;
    let (ctx, tail) = Instance::parse(&s, body)?;
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = reduce_stack(&ctx, tail, iv(&TAG), ctx.seed)?;
    verifier::verify_whir(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        RATE,
        target,
        root,
        &basis,
    )?;
    let mut out = bincode::serialize(&s)?;
    ensure!(out == st, "different public bytes");
    out.extend_from_slice(&body[..body.len() - tail.len()]);
    out.append(&mut transcript.public_events);
    transcript.finish()?;
    fs::write(output, out)?;
    Ok(())
}
