// CPU test double. The test script inserts the original dispatch bodies
// before compiling. No raw pointers are dereferenced and no Metal API is used.
use super::{Leaf, Params};
use std::cell::RefCell;
use std::ffi::c_void;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Buffer {
    Handle(u64),
    Upload(u64),
}

enum MTLResourceOptions {
    StorageModeShared,
}

#[derive(Clone, Debug, PartialEq)]
struct MTLSize(u64, u64, u64);

impl MTLSize {
    fn new(x: u64, y: u64, z: u64) -> Self {
        Self(x, y, z)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Select,
    Bind(u64, Buffer, u64),
    Grid(MTLSize, MTLSize),
    End,
    Commit,
}

#[derive(Default, Clone)]
struct CommandBuffer(RefCell<Vec<Event>>);

impl CommandBuffer {
    fn new_compute_command_encoder(&self) -> &Self {
        self
    }
    fn set_compute_pipeline_state(&self, _: &Pipeline) {
        self.0.borrow_mut().push(Event::Select);
    }
    fn set_buffer(&self, slot: u64, buf: Option<&Buffer>, offset: u64) {
        self.0
            .borrow_mut()
            .push(Event::Bind(slot, *buf.unwrap(), offset));
    }
    fn dispatch_threads(&self, grid: MTLSize, group: MTLSize) {
        self.0.borrow_mut().push(Event::Grid(grid, group));
    }
    fn end_encoding(&self) {
        self.0.borrow_mut().push(Event::End);
    }
    fn commit(&self) {
        self.0.borrow_mut().push(Event::Commit);
    }
}

struct Device;
struct Queue;
struct Pipeline(u64);

impl Device {
    fn new_buffer_with_data(&self, _: *const c_void, length: u64, _: MTLResourceOptions) -> Buffer {
        Buffer::Upload(length)
    }
}
impl Queue {
    fn new_command_buffer(&self) -> CommandBuffer {
        CommandBuffer::default()
    }
}
impl Pipeline {
    fn thread_execution_width(&self) -> u64 {
        self.0
    }
}

struct Context {
    device: Device,
    queue: Queue,
    chain: Pipeline,
}

struct Tree<'a> {
    ctx: Context,
    leaf: &'a Leaf,
    buffers: [Buffer; 2],
    last: Option<CommandBuffer>,
}

impl Context {
    // INSERT_DISPATCH
}
impl Tree<'_> {
    // INSERT_LEAF
    fn parent(&self, node_cv: [u32; 8], nodes: usize) -> CommandBuffer {
        // INSERT_PARENT
    }
}

pub fn compare(
    leaf: &Leaf,
    offset: usize,
    first: usize,
    parent: bool,
    expected: &super::CommandBuffer,
) {
    assert_eq!(size_of::<Params>(), 12);
    assert_eq!(std::mem::offset_of!(Params, blocks), 0);
    assert_eq!(std::mem::offset_of!(Params, start), 4);
    assert_eq!(std::mem::offset_of!(Params, count), 8);
    for width in [0, 1, 32, 256, 512] {
        let mut tree = Tree {
            ctx: Context {
                device: Device,
                queue: Queue,
                chain: Pipeline(width),
            },
            leaf,
            buffers: [Buffer::Handle(11), Buffer::Handle(12)],
            last: None,
        };
        let cmd = if parent {
            tree.parent(leaf.cv, 6)
        } else {
            tree.dispatch_leaves(&Buffer::Handle(10), offset, first, 3);
            tree.last.unwrap()
        };
        assert_eq!(
            cmd.0.into_inner(),
            vec![
                Event::Select,
                Event::Bind(0, Buffer::Handle(expected.input), expected.input_offset),
                Event::Bind(1, Buffer::Handle(expected.output), expected.output_offset),
                Event::Bind(2, Buffer::Upload(32), 0),
                Event::Bind(3, Buffer::Upload(12), 0),
                Event::Grid(
                    MTLSize(expected.threads, 1, 1),
                    MTLSize(width.clamp(1, 256), 1, 1)
                ),
                Event::End,
                Event::Commit,
            ]
        );
    }
}
