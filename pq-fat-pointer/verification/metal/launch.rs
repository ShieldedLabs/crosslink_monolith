// Generated numeric observation of crosslink-metal's chain dispatches.
#![allow(dead_code)]
pub struct Leaf {
    /// Bytes per input; a multiple of 64 up to 512.
    pub bytes: usize,
    /// Chaining value entering the first block: the key, or the state after
    /// public prefix blocks.
    pub cv: [u32; 8],
    /// Whether the first block is the first of the chunk.
    pub start: bool,
}

#[repr(C)]
struct Params {
    blocks: u32,
    start: u32,
    count: u32,
}

type Buffer = u64;
struct Context;
pub struct Tree {
    ctx: Context,
    leaf: Leaf,
    buffers: [Buffer; 2],
}

// Here a command is only a record of its numerical arguments.
pub struct CommandBuffer {
    input: Buffer,
    input_offset: u64,
    output: Buffer,
    output_offset: u64,
    cv: [u32; 8],
    params: Params,
    threads: u64,
}

impl Context {
    fn dispatch(
        &self,
        input: &Buffer,
        input_offset: usize,
        output: &Buffer,
        output_offset: usize,
        cv: [u32; 8],
        blocks: usize,
        start: bool,
        count: usize,
    ) -> CommandBuffer {
        let params = Params {
            blocks: blocks as u32,
            start: u32::from(start),
            count: count as u32,
        };
        CommandBuffer {
            input: *input,
            input_offset: input_offset as u64,
            output: *output,
            output_offset: output_offset as u64,
            cv,
            params,
            threads: count as u64,
        }
    }
}

impl Tree {
    pub fn leaves(&self, input: &Buffer, offset: usize, first: usize, n: usize) -> CommandBuffer {
        self.ctx.dispatch(
            input,
            offset,
            &self.buffers[0],
            first * 32,
            self.leaf.cv,
            self.leaf.bytes / 64,
            self.leaf.start,
            n,
        )
    }

    pub fn parents(&self, node_cv: [u32; 8], nodes: usize) -> CommandBuffer {
        self.ctx .dispatch(&self.buffers[0], 0, &self.buffers[1], 0, node_cv, 1, true, nodes / 2)
    }
}
