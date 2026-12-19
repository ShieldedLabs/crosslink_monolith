#![no_main]
use pq_statement::Request;
use risc0_zkvm::guest::env;
risc0_zkvm::guest::entry!(main);

fn main() {
    let mut len = [0u32];
    env::read_slice(&mut len);
    assert!(len[0] <= 8 * 1024 * 1024);
    let mut input = vec![0u8; len[0] as usize];
    env::read_slice(&mut input);
    let req: Request = bincode::deserialize(&input).unwrap();
    let journal = req
        .evaluate(|child| {
            env::verify(req.image, &bincode::serialize(child).unwrap()).unwrap();
            Ok(())
        })
        .unwrap();
    env::commit_slice(&bincode::serialize(&journal).unwrap());
}
