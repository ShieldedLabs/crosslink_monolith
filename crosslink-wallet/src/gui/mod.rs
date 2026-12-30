#![allow(unsafe_code)]
#![allow(warnings)]

use crate::wallet;

mod style;
use style::*;

mod ui;
use ui::*;

mod text_edit;
use text_edit::{Mods, Platform, TextInput, PLATFORM};

mod native;

mod fontello_icons;
use fontello_icons::*;

use std::sync::{Arc, Mutex};

mod viz_gui;
pub use viz_gui::*;

pub mod audio;

pub mod script;

const TURN_OFF_HASH_BASED_LAZY_RENDER: usize = 0;

#[derive(Clone, Copy, PartialOrd, PartialEq, Ord, Eq, Debug, Default)]
#[repr(u8)]
pub enum InteractiveVizOp {
    #[default]
    None,

    // on PoW
    LF,
    // fin,
    candidate,

    // on PoS
    bft_last_final,
    origbft_last_final,
    snapshot,
    tip,
}
impl InteractiveVizOp {
    pub fn valid_for_bc(&self) -> bool {
        InteractiveVizOp::LF <= *self && *self <= InteractiveVizOp::candidate
    }
    pub fn valid_for_bft(&self) -> bool {
        InteractiveVizOp::bft_last_final <= *self && *self <= InteractiveVizOp::tip
    }
    pub fn cycle_next(&self) -> Self {
        match self {
            InteractiveVizOp::None           => InteractiveVizOp::LF,
            InteractiveVizOp::LF             => InteractiveVizOp::bft_last_final,
            InteractiveVizOp::bft_last_final => InteractiveVizOp::snapshot,
            InteractiveVizOp::snapshot       => InteractiveVizOp::candidate,
            InteractiveVizOp::candidate      => InteractiveVizOp::tip,
            _ => InteractiveVizOp::None,
        }
    }
}


#[allow(unused_imports)]
use std::{
    alloc::{alloc, dealloc, Layout},
    cell::RefCell,
    hash::Hasher,
    hint::spin_loop,
    mem::{swap, transmute, MaybeUninit},
    ptr::{copy_nonoverlapping, slice_from_raw_parts},
    rc::Rc,
    sync::{
        atomic::{AtomicU32, Ordering, AtomicBool},
        Barrier,
    },
    time::{Duration, Instant},
    u32,
};
use softer_gui::{
    AXIS_MOUSE_X, AXIS_MOUSE_Y, AXIS_ROTATE, AXIS_SCROLL_H, AXIS_SCROLL_V, AXIS_WHEEL_H,
    AXIS_WHEEL_V, AXIS_ZOOM, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, CP_COPY, CP_CUT, CP_PASTE, Event,
    EVENT_AXES, EVENT_BUTTONS, EVENT_CLOSE, EVENT_COPYPASTE, EVENT_RENDER, EVENT_TEXT, WHEEL_CLICK,
};

/// Key identities are Linux evdev scancodes -- what softer_gui reports on every
/// platform, and what its own `KEY_*` constants use. Only the keys this UI binds
/// are named; the crate names a handful of these already, but spelling the whole
/// set out in one table beats importing half of it and defining the rest.
#[allow(dead_code)]
pub mod keys {
    pub const KEY_ESC: u32       = 1;
    pub const KEY_0: u32         = 11;
    pub const KEY_MINUS: u32     = 12;
    pub const KEY_EQUAL: u32     = 13;
    pub const KEY_BACKSPACE: u32 = 14;
    pub const KEY_TAB: u32       = 15;
    pub const KEY_E: u32         = 18;
    pub const KEY_Y: u32         = 21;
    pub const KEY_ENTER: u32     = 28;
    pub const KEY_LEFTCTRL: u32  = 29;
    pub const KEY_A: u32         = 30;
    pub const KEY_D: u32         = 32;
    pub const KEY_F: u32         = 33;
    pub const KEY_H: u32         = 35;
    pub const KEY_J: u32         = 36;
    pub const KEY_K: u32         = 37;
    pub const KEY_LEFTSHIFT: u32 = 42;
    pub const KEY_Z: u32         = 44;
    pub const KEY_B: u32         = 48;
    pub const KEY_RIGHTSHIFT: u32 = 54;
    pub const KEY_LEFTALT: u32   = 56;
    pub const KEY_SPACE: u32     = 57;
    pub const KEY_F10: u32       = 68;
    pub const KEY_F3: u32        = 61;
    pub const KEY_F4: u32        = 62;
    pub const KEY_F5: u32        = 63;
    pub const KEY_F8: u32        = 66;
    pub const KEY_RIGHTCTRL: u32 = 97;
    pub const KEY_RIGHTALT: u32  = 100;
    pub const KEY_HOME: u32      = 102;
    pub const KEY_UP: u32        = 103;
    pub const KEY_PAGEUP: u32    = 104;
    pub const KEY_LEFT: u32      = 105;
    pub const KEY_RIGHT: u32     = 106;
    pub const KEY_END: u32       = 107;
    pub const KEY_DOWN: u32      = 108;
    pub const KEY_PAGEDOWN: u32  = 109;
    pub const KEY_INSERT: u32    = 110;
    pub const KEY_DELETE: u32    = 111;
    pub const KEY_LEFTMETA: u32  = 125;
    pub const KEY_RIGHTMETA: u32 = 126;
    pub const KEY_MENU: u32      = 127;
}

/// The shape the pointer should take over a widget. softer_gui can hide the
/// cursor but not restyle it, so nothing consumes this yet -- it is kept because
/// the widgets know which shape they want, and that is the hard half to recover
/// if the API arrives later.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CursorIcon {
    #[default]
    Default,
    Pointer,
    Text,
    EwResize,
    NwseResize,
}

use rustybuzz::{shape, Face as RbFace, UnicodeBuffer};
#[allow(unused_imports)]
use swash::{scale::ScaleContext, text, FontRef};


// Consensus counts heights in u32 and the UI in u64, so these convert once here rather than at
// every use.
pub const STAKING_PERIOD: u64 = wallet::STAKING_PERIOD as u64;
pub const STAKING_DAY_WINDOW: u64 = wallet::STAKING_DAY_WINDOW as u64;
/// The height staking opens at, which starts a staking day. The calendar's days before it take no staking actions.
pub const STAKING_FROM_H: u64 = zcash_protocol::consensus::CROSSLINK_ACTIVATION_HEIGHT as u64;
/// The target time between blocks, for turning a height into a rough time from now.
pub const BLOCK_SECONDS: u64 = 25;

const RENDER_TILE_SHIFT: usize = 8;
const RENDER_TILE_SIZE: usize = 1 << RENDER_TILE_SHIFT;
const RENDER_TILE_INTRA_MASK: usize = RENDER_TILE_SIZE.wrapping_sub(1);

struct ThreadContext {
    stop: AtomicBool,
    wake_up_gate: AtomicU32,
    workers_that_have_passed_the_wake_up_gate: AtomicU32,
    wake_up_barrier: Barrier,
    is_last_time: bool,
    thread_count: u32,
    begin_work_gate: AtomicU32,
    workers_at_job_site: AtomicU32,
    work_unit_count: u32,
    work_unit_take: AtomicU32,
    work_unit_complete: AtomicU32,
    work_user_pointer: usize,
    work_user_function: WideWorkFn,
}
type WideWorkFn = fn(thread_id: usize, work_id: usize, work_count: usize, user_pointer: usize);

// Joined before ThreadContext is freed: workers carry pointers to it. Every
// frame finishes its jobs before the event loop checks stop/close, so workers
// are parked at the barrier and no framebuffer is still being written.
struct RenderWorkers {
    context: usize,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl Drop for RenderWorkers {
    fn drop(&mut self) {
        unsafe {
            let context = &*(self.context as *const ThreadContext);
            // A worker still waking up for the last frame would see the stop flag and return
            // without coming back to the barrier, and the wait below would never end.
            while context.workers_that_have_passed_the_wake_up_gate.load(Ordering::Relaxed) != context.thread_count - 1 { spin_loop(); }
            context.stop.store(true, Ordering::Release);
            context.wake_up_barrier.wait();
        }
        for handle in self.handles.drain(..) {
            handle.join().expect("render worker panicked");
        }
    }
}


fn worker_thread_loop(thread_id: usize, p_thread_context: usize) {
    unsafe {
        let p_thread_context = p_thread_context as *mut ThreadContext;
        // let thread_count = (*p_thread_context).thread_count;
        loop {
            (*p_thread_context).wake_up_barrier.wait();
            if (*p_thread_context).stop.load(Ordering::Acquire) { return; }
            while (*p_thread_context).wake_up_gate.load(Ordering::Acquire) == 0 { spin_loop(); }
            (*p_thread_context).workers_that_have_passed_the_wake_up_gate.fetch_add(1, Ordering::Relaxed);

            loop {
                while (*p_thread_context).begin_work_gate.load(Ordering::Relaxed) == 0 { spin_loop(); }
                (*p_thread_context).workers_at_job_site.fetch_add(1, Ordering::Relaxed);
                if (*p_thread_context).begin_work_gate.load(Ordering::Acquire) == 0 {
                    // abort, exit job site and await orders again.
                    (*p_thread_context).workers_at_job_site.fetch_sub(1, Ordering::Release);
                    continue;
                }

                let is_last_time       = (*p_thread_context).is_last_time;
                let work_count         = (*p_thread_context).work_unit_count as usize;
                let work_user_pointer  = (*p_thread_context).work_user_pointer;
                let work_user_function = (*p_thread_context).work_user_function;
                loop {
                    let work_id = (*p_thread_context).work_unit_take.fetch_add(1, Ordering::Relaxed) as usize;
                    if work_id < work_count {
                        work_user_function(thread_id, work_id, work_count, work_user_pointer);

                        (*p_thread_context).work_unit_complete.fetch_add(1, Ordering::Release);
                    } else {
                        break;
                    }
                }
                (*p_thread_context).workers_at_job_site.fetch_sub(1, Ordering::Relaxed);
                if is_last_time { break; }
            }
        }
    }
}

// barrier()

// while (work_a_left)
// {
//     work_a()
// }

// while (work_b_left)
// {
//     work_a()
// }

// barrier()


fn dennis_parallel_for(p_thread_context: *mut ThreadContext, is_last_time: bool, work_count: usize, work_user_pointer: usize, work_user_function: WideWorkFn) {
    unsafe {
        // let thread_count = (*p_thread_context).thread_count;

        // Begin work gate should be closed.
        // We wait for the job site to be clear.
        while (*p_thread_context).workers_at_job_site.load(Ordering::Relaxed) != 0 { spin_loop(); }

        (*p_thread_context).is_last_time = is_last_time;
        (*p_thread_context).work_unit_count = work_count as u32;
        (*p_thread_context).work_unit_take.store(0, Ordering::Relaxed);
        (*p_thread_context).work_unit_complete.store(0, Ordering::Relaxed);
        (*p_thread_context).work_user_pointer = work_user_pointer;
        (*p_thread_context).work_user_function = work_user_function;

        // Open the gate and let workers descend.
        (*p_thread_context).begin_work_gate.store(1, Ordering::Release);
        // We could increment job site workers here but we are the only one who reads it so we will not.

        loop {
            let work_id = (*p_thread_context).work_unit_take.fetch_add(1, Ordering::Relaxed) as usize;
            if work_id < work_count {
                work_user_function(0, work_id, work_count, work_user_pointer);

                (*p_thread_context).work_unit_complete.fetch_add(1, Ordering::Release);
            } else {
                break;
            }
        }
        // All work is already done or in progress by someone so we can close the gate for new workers.
        // But, if it is the last time we need to leave it open in order to let workers see that and go to sleep.
        if is_last_time == false
        { (*p_thread_context).begin_work_gate.store(0, Ordering::Relaxed); }

        while (*p_thread_context).work_unit_complete.load(Ordering::Acquire) < work_count as u32 { spin_loop(); }
    }
}

use std::collections::HashMap;

// Note(Giovanni): Cache key for text measurement.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct MeasureKey {
    pub font_kind: FontKind,
    pub text_height: usize, // We use the floored usize
    pub text_content: String,
}

const MEASURE_CACHE_MAX_CAPACITY: usize = 4096;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct TextShapeKey {
    pub font_kind: FontKind,
    pub text_height: usize,
    pub text_content: String,
}

const TEXT_SHAPE_CACHE_MAX_CAPACITY: usize = 8192;

impl DrawCtx {

    pub fn _init_font_tracker(&self, ttf_file: &'static [u8], target_px_height: usize, font_kind: FontKind, fudge_to_px_height: usize) -> *mut FontTracker {
        unsafe {
            let swash_font = FontRef::from_index(ttf_file, 0).expect("font ref");

            let new_font_tracker_ptr = self.font_tracker_buffer.add(*self.font_tracker_count);
            *self.font_tracker_count += 1;

            let units_per_em: f32;
            let ppem;
            let glyph_row_shift: usize;
            let baseline_y: usize;
            let max_glyph_count;
            {
                let m = swash_font.metrics(&[]);
                units_per_em = m.units_per_em as f32;
                ppem = (if fudge_to_px_height == usize::MAX { target_px_height } else { fudge_to_px_height }) as f32 / ((m.ascent + m.descent + m.leading) / units_per_em);
                glyph_row_shift = (((m.max_width / units_per_em) * ppem).ceil() as usize).next_power_of_two().trailing_zeros() as usize;
                baseline_y = ((m.descent / units_per_em) * ppem).ceil() as usize;
                max_glyph_count = m.glyph_count;
            }
            let mut new_tracker = FontTracker {
                how_many_times_was_i_used: 0,
                font_kind,
                ttf_file,
                cached_rusty_buzz: RbFace::from_slice(ttf_file, 0).expect("bad font"),
                target_px_height,
                fudge_to_px_height,
                units_per_em,
                ppem,
                glyph_row_shift,
                baseline_y,
                row_buffers: Vec::new(),
                cached_bitmaps_counter: 0,
                cached_bitmap_widths: Vec::new(),
                glyph_to_bitmap_index: Vec::with_capacity(max_glyph_count as usize),
            };
            let actual_height = if fudge_to_px_height == usize::MAX { target_px_height } else { fudge_to_px_height };
            for _ in 0..actual_height { new_tracker.row_buffers.push(Vec::new()); }
            for _ in 0..max_glyph_count { new_tracker.glyph_to_bitmap_index.push(u16::MAX); }
            copy_nonoverlapping(&new_tracker as *const FontTracker, new_font_tracker_ptr, 1);
            std::mem::forget(new_tracker);
            new_font_tracker_ptr
        }
    }

    pub fn _find_or_create_font_tracker<'a>(&self,
                                            target_px_height: usize,
                                            font_kind: FontKind) -> (&'a mut FontTracker, usize) {
        unsafe {
            let mut found_font = std::ptr::null_mut();
            for i in 0..*self.font_tracker_count {
                let check = self.font_tracker_buffer.add(i);
                if (*check).target_px_height == target_px_height as usize && (*check).font_kind == font_kind {
                    found_font = check;
                    break;
                }
            }
            if found_font == std::ptr::null_mut() {
                match font_kind {
                FontKind::Mono => {
                    found_font = self._init_font_tracker(DEJA_VU_SANS_MONO, target_px_height, font_kind, usize::MAX);
                },
                FontKind::Normal => {
                    found_font = self._init_font_tracker(INTER, target_px_height, font_kind, usize::MAX);
                },
                FontKind::Icons => {
                    found_font = self._init_font_tracker(ICONS, target_px_height, font_kind, usize::MAX);
                },
                }
            }
            let tracker: &mut FontTracker = &mut *found_font;
            let tracker_id = (found_font as usize - self.font_tracker_buffer as usize) / size_of::<FontTracker>();
            (tracker, tracker_id)
        }
    }

    pub fn _render_glyph_if_not_cached(tracker: &mut FontTracker, glyph_id: u16) {
        unsafe {
            if tracker.glyph_to_bitmap_index[glyph_id as usize] == u16::MAX
            {
                let swash_font = FontRef::from_index(tracker.ttf_file, 0).expect("font ref");

                let bitmap_index = tracker.cached_bitmaps_counter;
                tracker.cached_bitmaps_counter += 1;
                tracker.glyph_to_bitmap_index[glyph_id as usize] = bitmap_index;

                let mut _scale = ScaleContext::new();
                let mut scale = _scale.builder(swash_font).size(tracker.ppem).hint(false).build();

                let image = swash::scale::Render::new(&[
                    swash::scale::Source::Bitmap(swash::scale::StrikeWith::BestFit),
                    swash::scale::Source::Outline,
                ])
                .format(swash::zeno::Format::Alpha)
                .render(&mut scale, glyph_id as u16).unwrap();
                assert_eq!(image.content, swash::scale::image::Content::Mask);

                tracker.cached_bitmap_widths.push((image.placement.width as isize + image.placement.left.max(0) as isize) as u16);

                let actual_height = if tracker.fudge_to_px_height == usize::MAX { tracker.target_px_height } else { tracker.fudge_to_px_height };
                for y in 0..actual_height {
                    let row_len = 1usize << tracker.glyph_row_shift;
                    let tracker_buffer_old_len = tracker.row_buffers[y].len();
                    tracker.row_buffers[y].reserve(row_len);
                    tracker.row_buffers[y].set_len(tracker_buffer_old_len + row_len);

                    let row_put: *mut u8 = tracker.row_buffers[y].as_mut_ptr().add(tracker_buffer_old_len);

                    let cy = (y as i32 - actual_height as i32 + image.placement.top + tracker.baseline_y as i32) as usize;
                    std::ptr::write_bytes(row_put, 0, row_len);
                    if (cy as u32) < image.placement.height {
                        std::ptr::copy_nonoverlapping(&image.data[image.placement.width as usize * cy], row_put.add(image.placement.left.max(0) as usize & row_len.wrapping_sub(1)), image.placement.width as usize);
                    }
                }
            }
        }
    }

    pub fn measure_text_line_is_rectangle(&self, font_kind: FontKind, text_height: f32, text_line: &str) -> bool {
        if text_height <= 0.0 || text_height.is_normal() == false { return true; }
        let text_height = text_height.min(8192.0);

        if text_height < 3.0 {
            return true;
        }
        return false;
    }
    
    pub fn measure_text_line(&self, font_kind: FontKind, text_height: f32, text_line: &str) -> f32 {
        if text_height <= 0.0 || !text_height.is_normal() { return 0.0; }
        let text_height_norm = text_height.min(8192.0);

        if text_height_norm < 3.0 {
            let factor = match font_kind {
                FontKind::Normal => 1.0,
                FontKind::Mono   => 4.0,
                FontKind::Icons  => 2.0,
            };
            return (factor * text_height_norm * text_line.len() as f32) / 3.0;
        }

        let text_height_px = text_height_norm.floor() as usize;

        let shape_key = TextShapeKey {
            font_kind,
            text_height: text_height_px,
            text_content: text_line.to_string(),
        };
        if let Some(glyph_run) = self.text_shape_cache.borrow().get(&shape_key) {
            return glyph_run.iter().map(|(_, adv)| *adv as usize).sum::<usize>() as f32;
        }

        // Note(Giovanni): Cache Lookup
        let cache_key = MeasureKey {
            font_kind,
            text_height: text_height_px,
            text_content: text_line.to_string(),
        };
        if let Some(&width) = self.measure_cache.borrow().get(&cache_key) {
            return width;
        }

        let (tracker, _) = self._find_or_create_font_tracker(text_height_px, font_kind);
        tracker.how_many_times_was_i_used += 1;

        let mut buf = UnicodeBuffer::new();
        buf.set_direction(rustybuzz::Direction::LeftToRight);
        buf.push_str(text_line);

        let shaped = shape(&tracker.cached_rusty_buzz, &[], buf);
        let infos = shaped.glyph_infos();
        let poss = shaped.glyph_positions();
        let mut glyph_run = Vec::<(u16, u16)>::with_capacity(infos.len());
        let mut total_width = 0usize;
        for i in 0..infos.len() {
            let g_info = &infos[i];
            let g_pos = &poss[i];
            let px_advance = ((g_pos.x_advance as f32 / tracker.units_per_em) * tracker.ppem).ceil() as usize;
            let px_advance = px_advance.min(1usize << tracker.glyph_row_shift);
            total_width += px_advance;
            glyph_run.push((g_info.glyph_id as u16, px_advance as u16));
        }
        let total_width = total_width as f32;

        {
            let mut text_shape_cache = self.text_shape_cache.borrow_mut();
            if text_shape_cache.len() >= TEXT_SHAPE_CACHE_MAX_CAPACITY {
                if let Some(key) = text_shape_cache.keys().next().cloned() {
                    text_shape_cache.remove(&key);
                }
            }
            text_shape_cache.insert(shape_key, glyph_run);
        }

        // Note(Giovanni): Memoize and Return
        let mut cache = self.measure_cache.borrow_mut();
        if cache.len() >= MEASURE_CACHE_MAX_CAPACITY {
            if let Some(key) = cache.keys().next().cloned() {
                cache.remove(&key);
            }
        }
        cache.insert(cache_key, total_width);
        
        total_width
    }
    pub fn text_line(&self, font_kind: FontKind, text_x: f32, text_y: f32, text_height: f32, text_line: &str, color: u32) {
        if text_y + text_height <= 0.0 || text_y >= self.window_height as f32 { return; }

        unsafe {
            if text_height <= 0.0 || text_height.is_normal() == false { return; }
            let text_height = text_height.min(8192.0);

            if text_height < 3.0 {
                let factor = match font_kind {
                    FontKind::Normal => 1.0,
                    FontKind::Mono   => 4.0,
                    FontKind::Icons  => 2.0, // TODO: idk??
                };
                self.rectangle(text_x, text_y, text_x + (factor * text_height * text_line.len() as f32) / 3.0, text_y + text_height, (color&0xFFffFF) | ((color >> 26) << 24));
                return;
            }

            let text_x = text_x.floor() as isize;
            let text_y = text_y.floor() as isize;
            let text_height = text_height.floor() as usize;
            if text_y + text_height as isize <= 0 || text_y >= self.window_height { return; }

            let (tracker, tracker_id) = self._find_or_create_font_tracker(text_height, font_kind);
            tracker.how_many_times_was_i_used += 1;
            let shape_key = TextShapeKey {
                font_kind,
                text_height,
                text_content: text_line.to_string(),
            };
            {
                let mut text_shape_cache = self.text_shape_cache.borrow_mut();
                if !text_shape_cache.contains_key(&shape_key) {
                    let mut buf = UnicodeBuffer::new();
                    buf.set_direction(rustybuzz::Direction::LeftToRight);
                    buf.push_str(text_line);
                    let shaped = shape(&tracker.cached_rusty_buzz, &[], buf);
                    let infos = shaped.glyph_infos();
                    let poss = shaped.glyph_positions();
                    let mut glyph_run = Vec::<(u16, u16)>::with_capacity(infos.len());
                    for i in 0..infos.len() {
                        let g_info = &infos[i];
                        let g_pos = &poss[i];
                        let px_advance = (((g_pos.x_advance as f32 / tracker.units_per_em) * tracker.ppem).ceil() as usize)
                            .min(1usize << tracker.glyph_row_shift);
                        glyph_run.push((g_info.glyph_id as u16, px_advance as u16));
                    }
                    if text_shape_cache.len() >= TEXT_SHAPE_CACHE_MAX_CAPACITY {
                        if let Some(key) = text_shape_cache.keys().next().cloned() {
                            text_shape_cache.remove(&key);
                        }
                    }
                    text_shape_cache.insert(shape_key.clone(), glyph_run);
                }
            }
            let text_shape_cache = self.text_shape_cache.borrow();
            let glyph_run = text_shape_cache.get(&shape_key).unwrap();

            if let Some(log) = self.text_log.borrow_mut().as_mut() {
                let w: usize = glyph_run.iter().map(|(_, px_advance)| *px_advance as usize).sum();
                log.push(script::LoggedText { x: text_x as i32, y: text_y as i32, w: w as u32, h: text_height as u32, color, at: *self.draw_command_count, text: script::loggable(text_line) });
            }

            let glyph_bitmap_run_start = self.glyph_bitmap_run_allocator.add(*self.glyph_bitmap_run_allocator_position);
            let mut glyph_bitmap_run_count = 0usize;

            let mut acc_x = text_x;
            for (glyph_id, px_advance) in glyph_run.iter() {
                let px_advance = *px_advance as usize;

                // TODO: Scissor?
                if (acc_x + px_advance as isize) <= 0 { acc_x += px_advance as isize; continue; }
                if acc_x > self.window_width { break; }

                Self::_render_glyph_if_not_cached(tracker, *glyph_id);

                *glyph_bitmap_run_start.add(glyph_bitmap_run_count) = (tracker.glyph_to_bitmap_index[*glyph_id as usize], acc_x as i16);
                glyph_bitmap_run_count += 1;
                acc_x += px_advance as isize;

                if *self.glyph_bitmap_run_allocator_position + glyph_bitmap_run_count >= GLYPH_RUN_MAX {
                    static REPORTED: std::sync::Once = std::sync::Once::new();
                    REPORTED.call_once(|| tracing::warn!(name: "gui.glyph_capacity", limit = GLYPH_RUN_MAX));
                    return;
                }
            }

            *self.glyph_bitmap_run_allocator_position += glyph_bitmap_run_count;
            assert!(*self.glyph_bitmap_run_allocator_position < GLYPH_RUN_MAX);

            let actual_height = if tracker.fudge_to_px_height == usize::MAX { tracker.target_px_height } else { tracker.fudge_to_px_height };
            for y in 0..actual_height {
                let screen_y = y as isize + text_y;
                if screen_y >= 0 && screen_y < self.window_height && *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                    *self.draw_command_buffer.add(*self.draw_command_count) = DrawCommand::TextRow {
                        y: screen_y as u16,
                        glyph_row_shift: tracker.glyph_row_shift as u8,
                        color,
                        font_tracker_id: tracker_id as u16,
                        font_row_index: y as u16,
                        glyph_bitmap_run: glyph_bitmap_run_start,
                        glyph_bitmap_run_len: glyph_bitmap_run_count,
                    };
                    *self.draw_command_count += 1;
                }
            }
        }
    }

    pub fn set_scissor(&self, x1: isize, y1: isize, x2: isize, y2: isize) {
        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                *put = DrawCommand::Scissor {
                    x1: x1.max(0),
                    x2: x2.min(self.window_width),
                    y1: y1.max(0),
                    y2: y2.min(self.window_height),
                };
            }
        }
    }
    pub fn clear_scissor(&self) {
        self.set_scissor(0, 0, self.window_width, self.window_height);
    }

    pub fn rectangle(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: u32) {
        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                *put = DrawCommand::RoundedRectangle {
                    x: x1,
                    x2: x2,
                    y: y1,
                    y2: y2,
                    radius_tl: 0,
                    radius_tr: 0,
                    radius_bl: 0,
                    radius_br: 0,
                    color
                };
            }
        }
    }

    pub fn rectangle_r(&self, x1: f32, y1: f32, x2: f32, y2: f32, radius: isize, color: u32) {
        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                *put = DrawCommand::RoundedRectangle {
                    x: x1,
                    x2: x2,
                    y: y1,
                    y2: y2,
                    radius_tl: radius,
                    radius_tr: radius,
                    radius_bl: radius,
                    radius_br: radius,
                    color
                };
            }
        }
    }

    // (x1, y1) and (x2, y2) can be in any order
    pub fn line(&self, mut x1: f32, mut y1: f32, mut x2: f32, mut y2: f32, thickness: f32, color: u32) {
        if (x1.max(x2) + thickness < 0.0) || (x1.min(x2) - thickness > self.window_width as f32) { return; }
        if (y1.max(y2) + thickness < 0.0) || (y1.min(y2) - thickness > self.window_height as f32) { return; }

        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                let thickness = if thickness < 0.0 || thickness.is_normal() == false { 0.0 } else { thickness };

                if (x2 - x1).abs() >= (y2 - y1).abs() {
                    if x2 < x1 { swap(&mut x1, &mut x2); swap(&mut y1, &mut y2); }
                    *put = DrawCommand::PixelLineXDef { x1, x2, y1, y2, color: color, thickness: thickness };
                } else {
                    if y2 < y1 { swap(&mut y1, &mut y2); swap(&mut x1, &mut x2); }
                    *put = DrawCommand::PixelLineYDef { x1, x2, y1, y2, color: color, thickness: thickness };
                }
            }
        }
    }

    // (x1, y1) and (x2, y2) can be in any order
    pub fn arrow(&self, x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: u32) {
        let thickness = if thickness < 0.0 || thickness.is_normal() == false { 0.0 } else { thickness };

        self.line(x1, y1, x2, y2, thickness, color);
        let (fx, fy) = {
            let (x, y) = ((x1 - x2) as f32, (y1 - y2) as f32);
            let c = std::f32::consts::FRAC_1_SQRT_2; // 1/sqrt(2) = cos(45°) = sin(45°)

            // x' = c*(x - y)
            // y' = c*(x + y)
            let xr = c * (x - y);
            let yr = c * (x + y);

            let len = (xr * xr + yr * yr).sqrt();
            if len == 0.0 {
                (0.0, 0.0)
            } else {
                (xr / len, yr / len)
            }
        };
        self.line(x2, y2, x2 + (fx * thickness * 3.0), y2 + (fy * thickness * 3.0), thickness, color);
        self.line(x2, y2, x2 + (fy * thickness * 3.0), y2 + (-fx * thickness * 3.0), thickness, color);
    }

    pub fn rounded_rectangle(&self, x1: isize, y1: isize, x2: isize, y2: isize, radius_tl: isize, radius_tr: isize, radius_bl: isize, radius_br: isize, color: u32) {
        if x2 < 0 || x1 > self.window_width { return; }
        if y2 < 0 || y1 > self.window_height { return; }

        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                *put = DrawCommand::RoundedRectangle {
                    x: x1 as f32,
                    x2: x2 as f32,
                    y: y1 as f32,
                    y2: y2 as f32,
                    radius_tl,
                    radius_tr,
                    radius_bl,
                    radius_br,
                    color
                };
            }
        }
    }

    pub fn circle(&self, x: f32, y: f32, radius: f32, color: u32) {
        if x + radius < 0.0 || x - radius > self.window_width as f32 { return; }
        if y + radius < 0.0 || y - radius > self.window_height as f32 { return; }

        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                *put = DrawCommand::RoundedRectangle {
                    x: x - radius,
                    x2: x + radius,
                    y: y - radius,
                    y2: y + radius,
                    radius_tl: radius as isize,
                    radius_tr: radius as isize,
                    radius_bl: radius as isize,
                    radius_br: radius as isize,
                    color
                };
            }
        }
    }
    pub fn circle_square(&self, x: f32, y: f32, radius: f32, round_pixels: f32, color: u32) {
        if x + radius < 0.0 || x - radius > self.window_width as f32 { return; }
        if y + radius < 0.0 || y - radius > self.window_height as f32 { return; }

        unsafe {
            if *self.draw_command_count + 1 <= DRAW_CALL_MAX {
                let put = self.draw_command_buffer.add(*self.draw_command_count);
                *self.draw_command_count += 1;
                *put = DrawCommand::RoundedRectangle {
                    x: x - radius,
                    x2: x + radius,
                    y: y - radius,
                    y2: y + radius,
                    radius_tl: round_pixels as isize,
                    radius_tr: round_pixels as isize,
                    radius_bl: round_pixels as isize,
                    radius_br: round_pixels as isize,
                    color
                };
            }
        }
    }
}


#[derive(Debug, Default, Clone)]
struct InputCtx {
    mouse_moved:                 bool,
    should_process_mouse_events: bool,

    /// Keys, text and clipboard requests since the last frame drawn, in the order they came, for
    /// the focused text box: "a, Left, b" within one frame has to come out as "ba".
    typed: Vec<TextInput>,
    /// Seconds since the window opened. A scripted window's frames count it.
    time: f64,

    this_mouse_pos: (isize, isize),
    last_mouse_pos: (isize, isize),
    /// Touch-surface pan this frame, in logical pixels (physical / dpi_scale). Never a wheel.
    /// Sign is the AppKit/winit one this UI was written against: positive = the content
    /// moves down/right (fingers swiped down with natural scrolling).
    scroll_delta: (f64, f64),
    /// Mouse-wheel motion this frame, in clicks (fractional for high-resolution wheels). Never a
    /// touchpad. Same sign as scroll_delta: positive = wheel rolled away from the user.
    wheel_delta: (f64, f64),
    /// Pinch this frame as a change of scale factor (+0.1 = grew 10 %).
    zoom_delta: f64,

    mouse_down:     usize,
    mouse_pressed:  usize,
    mouse_released: usize,
    keys_down1:      u128,
    keys_pressed1:   u128,
    keys_released1:  u128,
    keys_down2:      u128,
    keys_pressed2:   u128,
    keys_released2:  u128,

    clipboard: softer_gui::Clipboard,
}

const MOUSE_LEFT:   usize = 1 << 0;
const MOUSE_MIDDLE: usize = 1 << 1;
const MOUSE_RIGHT:  usize = 1 << 2;

fn mouse_mask(button: u32) -> usize {
    match button {
        BTN_LEFT   => MOUSE_LEFT,
        BTN_MIDDLE => MOUSE_MIDDLE,
        BTN_RIGHT  => MOUSE_RIGHT,
        _ => 0,
    }
}

// A press that starts a window-frame gesture (resize edge, title-bar move) is not ours, and
// on macOS it cannot be tracked as ours: softer_gui records the mouse-down, then hands the
// event to AppKit, whose resize/move tracking loop dequeues the matching mouse-up itself.
// softer_gui never sees that up, so its snapshots report the button held until the next
// real click -- and the viz, which claims any unclaimed press, pans with every movement.
// (softer_gui 3.0.2, mac.rs `pump_once`.)
//
// `frame_owned` is the set of such buttons. They are withdrawn from `mouse_down` without a
// release edge -- a cancel, so a widget that acts on release is not clicked -- and stay
// hidden while the snapshots keep carrying them, so an unrelated key snapshot cannot bring
// them back as a fresh press. They become ours again once a snapshot shows them up.
// Our softer_gui patch repairs a missing up before delivering the next real mouse-down,
// so that same click clears this mask and starts a normal interaction.

/// Fold one absolute mouse-button snapshot into edges and held state.
/// `window_size` is in the pointer's units (physical pixels); (0, 0) means not yet known.
fn apply_mouse_snapshot(input: &mut InputCtx, was_mouse: &mut usize, frame_owned: &mut usize, now: usize, window_size: (usize, usize)) {
    *frame_owned &= now;
    let raw_pressed = now & !*was_mouse;
    *was_mouse = now;

    let (x, y) = input.this_mouse_pos;
    let (w, h) = (window_size.0 as isize, window_size.1 as isize);
    let outside = w > 0 && h > 0 && (x < 0 || y < 0 || x >= w || y >= h);
    if outside { *frame_owned |= raw_pressed; }

    let now = now & !*frame_owned;
    input.mouse_pressed  |= now & !input.mouse_down;
    input.mouse_released |= input.mouse_down & !now;
    input.mouse_down = now;
}

/// The window's size changed under held buttons: the press went to a resize the window
/// frame is tracking, whose button-up softer_gui will not report.
fn cancel_mouse_to_window_frame(input: &mut InputCtx, frame_owned: &mut usize) {
    *frame_owned |= input.mouse_down;
    input.mouse_pressed &= !input.mouse_down;   // a press not yet read this frame is withdrawn too
    input.mouse_down = 0;
}

/// Split an evdev code into which of the two 128-bit halves holds it and the bit
/// within that half. Codes at or past 256 (the `BTN_*` block starts at 0x110)
/// have no bit here; the mouse mask tracks those separately.
fn key_bit(key: u32) -> Option<(bool, u128)> {
    if key < 128       { Some((false, 1u128 << key)) }
    else if key < 256  { Some((true,  1u128 << (key - 128))) }
    else               { None }
}

impl InputCtx {
    fn key_pressed(&self, key: u32) -> bool {
        match key_bit(key) {
            Some((false, bit)) => self.keys_pressed1 & bit == bit,
            Some((true,  bit)) => self.keys_pressed2 & bit == bit,
            None => false,
        }
    }

    fn key_held(&self, key: u32) -> bool {
        match key_bit(key) {
            Some((false, bit)) => self.keys_down1 & bit == bit,
            Some((true,  bit)) => self.keys_down2 & bit == bit,
            None => false,
        }
    }

    fn key_released(&self, key: u32) -> bool {
        match key_bit(key) {
            Some((false, bit)) => self.keys_released1 & bit == bit,
            Some((true,  bit)) => self.keys_released2 & bit == bit,
            None => false,
        }
    }

    fn mods(&self) -> Mods {
        Mods {
            shift: self.key_held(keys::KEY_LEFTSHIFT) || self.key_held(keys::KEY_RIGHTSHIFT),
            ctrl:  self.key_held(keys::KEY_LEFTCTRL)  || self.key_held(keys::KEY_RIGHTCTRL),
            alt:   self.key_held(keys::KEY_LEFTALT)   || self.key_held(keys::KEY_RIGHTALT),
            meta:  self.key_held(keys::KEY_LEFTMETA)  || self.key_held(keys::KEY_RIGHTMETA),
        }
    }

    fn mouse_pos(&self) -> (isize, isize) {
        return self.this_mouse_pos;
    }

    fn mouse_delta(&self) -> (isize, isize) {
        return (self.this_mouse_pos.0 - self.last_mouse_pos.0, self.this_mouse_pos.1 - self.last_mouse_pos.1);
    }

    fn mouse_pressed(&self, button: u32) -> bool {
        return (self.mouse_pressed & mouse_mask(button)) != 0;
    }

    fn mouse_held(&self, button: u32) -> bool {
        return (self.mouse_down & mouse_mask(button)) != 0;
    }

    fn mouse_released(&self, button: u32) -> bool {
        return (self.mouse_released & mouse_mask(button)) != 0;
    }

    fn get_from_clipboard(&self) -> Option<String> {
        if !self.clipboard.available() { return script::CLIPBOARD.lock().unwrap().clone(); }
        return Some(self.clipboard.get()?);
    }

    fn send_to_clipboard(&self, text: &str) -> bool {
        if !self.clipboard.available() { *script::CLIPBOARD.lock().unwrap() = Some(text.to_string()); return true; }
        return self.clipboard.set(text);
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)] pub enum FontKind { #[default] Normal, Mono, Icons }
use FontKind::{Mono, Icons};

struct FontTracker {
    how_many_times_was_i_used: usize,
    font_kind: FontKind,
    target_px_height: usize,
    fudge_to_px_height: usize,
    ttf_file: &'static [u8],
    cached_rusty_buzz: RbFace<'static>,
    units_per_em: f32,
    ppem: f32,
    glyph_row_shift: usize,
    baseline_y: usize,
    row_buffers: Vec<Vec<u8>>,
    cached_bitmaps_counter: u16,
    cached_bitmap_widths: Vec<u16>,
    glyph_to_bitmap_index: Vec<u16>,
}

struct DrawCtx {
    window_width: isize,
    window_height: isize,
    draw_command_buffer: *mut DrawCommand,
    draw_command_count: *mut usize,
    glyph_bitmap_run_allocator: *mut (u16, i16),
    glyph_bitmap_run_allocator_position: *mut usize,
    font_tracker_buffer: *mut FontTracker,
    font_tracker_count: *mut usize,
    debug_pixel_inspector: *mut Option<(usize, usize)>,
    debug_pixel_inspector_last_color: *mut u32,
    measure_cache: RefCell<HashMap<MeasureKey, f32>>,
    text_shape_cache: RefCell<HashMap<TextShapeKey, Vec<(u16, u16)>>>,
    /// What `text_line` was asked to draw this frame; Some only under a script.
    text_log: RefCell<Option<Vec<script::LoggedText>>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DrawCommand {
    ClearScreenToColor {
        color: u32,
    },
    RoundedRectangle {
        x: f32,
        x2: f32,
        y: f32,
        y2: f32,
        radius_tl: isize,
        radius_tr: isize,
        radius_bl: isize,
        radius_br: isize,
        color: u32,
    },
    Scissor {
        x1: isize,
        y1: isize,
        x2: isize,
        y2: isize,
    },
    PixelLineXDef { // will draw one pixel per x
        x1: f32, // x1 must be less than x2
        y1: f32,
        x2: f32,
        y2: f32,
        color: u32,
        thickness: f32,
    },
    PixelLineYDef { // will draw one pixel per y
        x1: f32,
        y1: f32, // y1 must be less than y2
        x2: f32,
        y2: f32,
        color: u32,
        thickness: f32,
    },
    TextRow {
        y: u16,
        glyph_row_shift: u8,
        color: u32,
        font_tracker_id: u16,
        font_row_index: u16,
        // (lookup_id, start_x)
        glyph_bitmap_run: *const (u16, i16),
        glyph_bitmap_run_len: usize,
    },
}

impl Default for DrawCommand {
    fn default() -> Self {
        Self::ClearScreenToColor {
            color: 0
        }
    }
}

struct FrameStat {
    single_threaded_time_us: usize,
    work_time_us: usize,
    full_time_us: usize,
}
impl FrameStat {
    const _0: FrameStat = FrameStat {
        single_threaded_time_us: 0,
        work_time_us: 0,
        full_time_us: 0,
    };
}

#[allow(non_upper_case_globals)]
pub fn loop_curve(t: f64) -> (f64, f64) {
    // Tunables:
    const R: f64 = 5.0; // fixed circle radius
    const r: f64 = 3.0; // rolling circle radius
    const d: f64 = 4.0; // pen offset from the rolling circle center

    let k = (R - r) / r;      // frequency ratio (here = 2/3)
    let x = (R - r) * t.cos() + d * (k * t).cos();
    let y = (R - r) * t.sin() - d * (k * t).sin();
    (x, y)
}

// pub static SOURCE_SERIF: &[u8] = include_bytes!("../../assets/source_serif_4.ttf");
pub static INTER: &[u8] = include_bytes!("../../assets/Inter-VariableFont_opsz,wght.ttf");
pub static ICONS: &[u8] = include_bytes!("../../assets/fontello.ttf");
pub static DEJA_VU_SANS_MONO: &[u8] = include_bytes!("../../assets/deja_vu_sans_mono.ttf");
pub static FONT_PIXEL_3X3_MONO: &[u8] = include_bytes!("../../assets/3x3-Mono.ttf");
pub static FONT_PIXEL_TINY5: &[u8] = include_bytes!("../../assets/Tiny5-Regular.ttf");
pub static FONT_PIXEL_GOHU_11: &[u8] = include_bytes!("../../assets/gohufont-uni-11.ttf");
pub static FONT_PIXEL_GOHU_14: &[u8] = include_bytes!("../../assets/gohufont-uni-14.ttf");

include!(concat!(env!("OUT_DIR"), "/window_icon.rs")); // Written by build.rs from assets/favicon.png

/// build.rs emits the favicon as a flat RGBA byte blob; softer_gui wants square
/// ARGB words. Returns the side alongside the pixels because a non-square icon
/// has none, and `IconImage::new` would reject it.
fn window_icon_argb() -> Option<(u32, Vec<u32>)> {
    if WINDOW_ICON_W != WINDOW_ICON_H || WINDOW_ICON_W == 0 { return None; }
    let n = (WINDOW_ICON_W as usize) * (WINDOW_ICON_H as usize);
    if WINDOW_ICON_RGBA.len() != n * 4 { return None; }

    let mut argb = Vec::with_capacity(n);
    for px in WINDOW_ICON_RGBA.chunks_exact(4) {
        let (r, g, b, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
        argb.push((a << 24) | (r << 16) | (g << 8) | b);
    }
    Some((WINDOW_ICON_W, argb))
}

const GLOBAL_AUDIO_SCALE_FACTOR: f32 = 0.316; // 0.316 ~= perceptually "half volume"

#[cfg(not(feature = "audio"))]
pub fn setup_audio() {}
#[cfg(not(feature = "audio"))]
pub fn play_sound(_sound_file: &'static [u8], _volume: f32, _speed: f32) {}

// Playback is the mixer in audio.rs; decode is the handmade ogg demuxer over lewton
#[cfg(feature = "audio")]
pub fn setup_audio() { audio::setup_audio(); }

#[cfg(feature = "audio")]
static DECODED_SOUNDS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new()); // (ogg data ptr, audio sound_i)

#[cfg(feature = "audio")]
pub fn play_sound(sound_file: &'static [u8], volume: f32, speed: f32) {
    let key = sound_file.as_ptr() as usize;
    let sound_i_maybe = DECODED_SOUNDS.lock().unwrap().iter().find(|s| s.0 == key).map(|s| s.1);
    let sound_i = match sound_i_maybe {
        Some(sound_i) => sound_i,
        None => {
            let Some(sound) = audio::decode_ogg(sound_file) else { return; };
            let sound_i = audio::load_sound(sound);
            DECODED_SOUNDS.lock().unwrap().push((key, sound_i));
            sound_i
        }
    };
    audio::play_loaded(sound_i, volume, speed);
}

pub static SOUND_UI_WOOSH: &[u8] = include_bytes!("../../assets/ui_woosh.ogg");
pub static SOUND_UI_HOVER: &[u8] = include_bytes!("../../assets/ui_hover.ogg");
pub static SOUND_NOW_STAKING_DAY1: &[u8] = include_bytes!("../../assets/now_staking_day1.ogg");
pub static SOUND_NOW_STAKING_DAY2: &[u8] = include_bytes!("../../assets/now_staking_day2.ogg");
pub static SOUND_NOW_STAKING_DAY3: &[u8] = include_bytes!("../../assets/now_staking_day3.ogg");
pub static SOUND_IT_IS_TIME_TO_STAKE1: &[u8] = include_bytes!("../../assets/it_is_time_to_stake1.ogg");
pub static SOUND_SUBMIT_STAKING_TRANSACTIONS1: &[u8] = include_bytes!("../../assets/submit_staking_transactions1.ogg");
pub static SOUND_SUBMIT_STAKING_TRANSACTIONS2: &[u8] = include_bytes!("../../assets/submit_staking_transactions2.ogg");
pub static SOUND_UNLEASH_YOUR_CAPITAL1: &[u8] = include_bytes!("../../assets/unleash_your_capital1.ogg");
pub static SOUND_TOKENS_AWAIT_STAKING1: &[u8] = include_bytes!("../../assets/your_tokens_await_staking1.ogg");
pub static SOUND_CLAIM_YOUR_REWARDS1: &[u8] = include_bytes!("../../assets/claim_your_rewards1.ogg");
pub static SOUND_LOCK_AND_EARN1: &[u8] = include_bytes!("../../assets/lock_and_earn1.ogg");
pub static SOUND_STAKING_DAY_OVER1: &[u8] = include_bytes!("../../assets/staking_day_over1.ogg");
pub static SOUND_STAKING_DAY_OVER2: &[u8] = include_bytes!("../../assets/staking_day_over2.ogg");
pub static SOUND_STAKING_DAY_OVER3: &[u8] = include_bytes!("../../assets/staking_day_over3.ogg");
pub static SOUND_STAKING_DAY_OVER4: &[u8] = include_bytes!("../../assets/staking_day_over4.ogg");
pub static SOUND_STAKING_DAY_OVER5: &[u8] = include_bytes!("../../assets/staking_day_over5.ogg");
pub static SOUND_STAKING_DAY_OVER6: &[u8] = include_bytes!("../../assets/staking_day_over6.ogg");
pub static SOUND_DAMATIC_HORN1: &[u8] = include_bytes!("../../assets/dramatic_horn1.ogg");
pub static SOUND_DAMATIC_HORN2: &[u8] = include_bytes!("../../assets/dramatic_horn2.ogg");
pub static SOUND_DAMATIC_HORN3: &[u8] = include_bytes!("../../assets/dramatic_horn3.ogg");
pub static SOUND_TRUMPET_FANFARE1: &[u8] = include_bytes!("../../assets/trumpet_fanfare1.ogg");
pub static SOUND_GONG1: &[u8] = include_bytes!("../../assets/gong1.ogg");
pub static SOUND_DRUM_FADEIN1: &[u8] = include_bytes!("../../assets/drum_fadein1.ogg");
pub static SOUND_EPIC_TRANSITION1: &[u8] = include_bytes!("../../assets/epic_transition1.ogg");
pub static SOUND_SOFT_CELLO1: &[u8] = include_bytes!("../../assets/soft_cello1.ogg");
pub static SOUND_CELLO_DRONE1: &[u8] = include_bytes!("../../assets/cello_drone1.ogg");

const DRAW_CALL_MAX: usize = 131072;
const GLYPH_RUN_MAX: usize = 16384;

// @Dev @Debug
pub const DEV_WIN32_WINDOW_ARRANGEMENT: bool = false;
pub static DEV_WIN32_WINDOW_RIGHT: AtomicBool = AtomicBool::new(false);

/// Overrides the window title when set before the window is created (e.g. "TEST: <name>").
pub static WINDOW_TITLE: Mutex<String> = Mutex::new(String::new());

/// The visualizer's window, open but not yet drawn into: a real one, or one a script drives
/// with no display at all (see script.rs).
pub enum Window {
    Os(softer_gui::Gui),
    Script(script::ScriptWindow),
}

impl Window {
    fn wait_ms(&mut self, ms: u64) { if let Window::Os(g) = self { g.wait_ms(ms) } }
    fn request_frame(&mut self) { if let Window::Os(g) = self { g.request_frame() } }
    fn submit(&mut self) { if let Window::Os(g) = self { g.submit() } }
    fn set_icon(&mut self, images: &[softer_gui::icon::IconImage]) { if let Window::Os(g) = self { g.set_icon(images) } }
    fn set_cursor(&mut self, shape: softer_gui::CursorShape) { if let Window::Os(g) = self { g.set_cursor(shape) } }
    // A script's frames are all drawn, so its run is the same every time.
    fn take_full_redraw(&mut self) -> bool { match self { Window::Os(g) => g.take_full_redraw(), Window::Script(_) => true } }
    fn clipboard(&self) -> softer_gui::Clipboard { match self { Window::Os(g) => g.clipboard(), Window::Script(_) => softer_gui::Clipboard::default() } }
    fn next_event(&mut self, ev: &mut Event) -> bool { match self { Window::Os(g) => g.next_event(ev), Window::Script(s) => s.next_event(ev) } }
    fn get_framebuffer(&mut self) -> softer_gui::Framebuffer { match self { Window::Os(g) => g.get_framebuffer(), Window::Script(s) => s.get_framebuffer() } }
}

/// Open the visualizer's window, or None when this machine has no display to put one on (no
/// Wayland or X server, a Windows service session, a macOS host without AppKit). Call it on the
/// main thread: macOS needs AppKit there, and that is where `main_thread_run_program` runs.
/// Nothing else about the program has started yet when this is asked, so a None can still
/// become an ordinary headless run.
pub fn open_window() -> Option<Window> {
    if let Ok(script) = std::env::var("ZEBRA_GUI_SCRIPT") {
        return script::ScriptWindow::open(&script, &std::env::var("ZEBRA_GUI_OUT").unwrap_or_default()).map(Window::Script);
    }
    let title = {
        let t = WINDOW_TITLE.lock().unwrap();
        if t.is_empty() { "Zcash Crosslink Visualizer".to_string() } else { t.clone() }
    };
    // The smallest window the screens hold whole in, which fits on a 1280x720 display with a
    // title bar and a task bar; a 1600x900 window would run off one. softer_gui cannot yet
    // ask the display's size or open maximized, so a larger display starts small too.
    softer_gui::open(&title, "org.zfnd.crosslink_visualizer", 1280, 640).map(Window::Os)
}

/// `viz_feed`: the GUI's ends of [viz_channels], when something serves the visualizer.
pub fn main_thread_run_program_ex(mut gui: Window, wallet_state: Arc<Mutex<wallet::WalletState>>, fake_chain: FakeChain, viz_feed: Option<VizGuiEnds>, should_stop: impl Fn() -> bool) {

    let mut viz_state = viz_gui_init(fake_chain, matches!(gui, Window::Script(_)), viz_feed);

    // Create window + event loop.

    let mut frame_stats = [FrameStat::_0; 512];
    let mut frame_stat_o = 0;
    // Replaced by each RENDER's own period, which softer_gui reads off the display.
    let mut frame_period_fs: u64 = 1_000_000_000_000_000 / 60;
    let mut prev_frame_time_single_threaded_us = 0usize;
    let mut prev_frame_time_us = 0usize;
    let mut prev_frame_time_total_us = 0usize;
    let mut prev_frame_time_total_us_max_5_seconds = 0usize;
    let mut prev_frame_time_single_thread_us_max_5_seconds = 0usize;
    let mut prev_frame_time_total_us_max_5_seconds_last_reset = Instant::now();
    let mut last_call_to_present_instant = Instant::now();
    let mut frame_is_actually_queued_by_us = false;
    let mut wayland_dropped_a_frame_on_purpose_counter = 0usize;

    let mut s_thread_context = Box::new(ThreadContext {
        stop: AtomicBool::new(false),
        wake_up_gate: AtomicU32::new(0),
        workers_that_have_passed_the_wake_up_gate: AtomicU32::new(num_cpus::get_physical() as u32 - 1),
        wake_up_barrier: Barrier::new(num_cpus::get_physical()),
        is_last_time: false,
        thread_count: num_cpus::get_physical() as u32,
        begin_work_gate: AtomicU32::new(0),
        workers_at_job_site: AtomicU32::new(0),
        work_unit_count: 0,
        work_unit_take: AtomicU32::new(0),
        work_unit_complete: AtomicU32::new(0),
        work_user_pointer: 0,
        work_user_function: |_,_,_,_| {},
    });
    let p_thread_context: *mut ThreadContext = &mut *s_thread_context;
    let mut render_workers = RenderWorkers { context: p_thread_context as usize, handles: Vec::new() };

    for thread_id in 1..unsafe { (*p_thread_context).thread_count as usize } {
        let magic_int = p_thread_context as usize;
        render_workers.handles.push(std::thread::spawn(move || {
            worker_thread_loop(thread_id, magic_int);
        }));
    }

    // The tiles are rasterised straight into softer_gui's back buffer, which holds
    // whatever was last drawn into that buffer, not the last frame: softer_gui rotates
    // up to three. So each buffer has its own tile hashes, kept while its key holds.
    let mut tile_cache_key = [u64::MAX; 3];
    let mut tile_hashes: [Vec<u64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    // The hash of the frame on screen: a frame equal to it needs no submit, whichever
    // buffer it was drawn into.
    let mut shown_frame_hash = 0u64;
    let mut did_window_resize = true;

    // staking day cosmetics
    let mut last_frame_finalized_bc_height = 0;
    let mut debug_next_animation_id = 0;
    let mut current_animation_t = None;
    let mut current_animation_id = 0;

    let mut input_ctx = InputCtx {
        mouse_moved: false,
        should_process_mouse_events: true,

        typed: Vec::new(),
        time: 0.0,

        this_mouse_pos: (0, 0),
        last_mouse_pos: (0, 0),
        scroll_delta: (0.0, 0.0),
        wheel_delta: (0.0, 0.0),
        zoom_delta: 0.0,

        mouse_down:     0,
        mouse_pressed:  0,
        mouse_released: 0,
        keys_down1:     0,
        keys_pressed1:  0,
        keys_released1: 0,
        keys_down2:     0,
        keys_pressed2:  0,
        keys_released2: 0,

        clipboard: gui.clipboard(),
    };

    let mut _draw_command_count = 0usize;
    let mut _glyph_bitmap_run_allocator_position = 0usize;
    let mut _font_tracker_count = 0usize;
    let mut _debug_pixel_inspector = None;
    let mut _debug_pixel_inspector_last_color = 0u32;

    let mut draw_ctx = unsafe { DrawCtx {
        window_width: 0,
        window_height: 0,
        draw_command_buffer: alloc(Layout::array::<DrawCommand>(DRAW_CALL_MAX).unwrap()) as *mut DrawCommand,
        draw_command_count: (&mut _draw_command_count) as *mut usize,
        glyph_bitmap_run_allocator: alloc(Layout::array::<(u16, i16)>(GLYPH_RUN_MAX).unwrap()) as *mut (u16, i16),
        glyph_bitmap_run_allocator_position: (&mut _glyph_bitmap_run_allocator_position) as *mut usize,
        font_tracker_buffer: alloc(Layout::array::<FontTracker>(8192).unwrap()) as *mut FontTracker,
        font_tracker_count: (&mut _font_tracker_count) as *mut usize,
        debug_pixel_inspector: (&mut _debug_pixel_inspector) as *mut Option<(usize, usize)>,
        debug_pixel_inspector_last_color: (&mut _debug_pixel_inspector_last_color) as *mut u32,
        measure_cache: RefCell::default(),
        text_shape_cache: RefCell::new(HashMap::new()),
        text_log: RefCell::new(if matches!(gui, Window::Script(_)) { Some(Vec::new()) } else { None }),
    }};

    draw_ctx._init_font_tracker(FONT_PIXEL_3X3_MONO, 2, FontKind::Mono,  4);
    draw_ctx._init_font_tracker(FONT_PIXEL_3X3_MONO, 3, FontKind::Mono,  4);
    draw_ctx._init_font_tracker(FONT_PIXEL_3X3_MONO, 4, FontKind::Mono,  4);
    draw_ctx._init_font_tracker(FONT_PIXEL_3X3_MONO, 5, FontKind::Mono,  4);
    draw_ctx._init_font_tracker(FONT_PIXEL_TINY5,    6, FontKind::Mono,  9);
    draw_ctx._init_font_tracker(FONT_PIXEL_TINY5,    7, FontKind::Mono,  9);
    draw_ctx._init_font_tracker(FONT_PIXEL_TINY5,    8, FontKind::Mono,  9);
    draw_ctx._init_font_tracker(FONT_PIXEL_TINY5,    9, FontKind::Mono,  9);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_11, 10, FontKind::Mono, 13);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_11, 11, FontKind::Mono, 13);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_11, 12, FontKind::Mono, 13);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_11, 13, FontKind::Mono, 13);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_14, 14, FontKind::Mono, 15);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_14, 15, FontKind::Mono, 15);
    draw_ctx._init_font_tracker(FONT_PIXEL_GOHU_14, 16, FontKind::Mono, 15);

    unsafe {
        clay_layout::Clay_SetMaxMeasureTextCacheWordCount(1024 * 1024);
        clay_layout::Clay_SetMaxElementCount(1024 * 1024);
    };
    
    let mut gui_clay = clay_layout::Clay::new((1280., 720.).into());
    let mut ui   = ui::Context::new();
    if matches!(gui, Window::Script(_)) { ui.targets = Some(Vec::new()); ui.boxes = Some(Vec::new()); }
    let mut data = ui::UiData::default();

    // let mut t: f64 = 0.0;

    // Resize is a size change on the RENDER event, not an event of its own.
    let mut last_window_size: (usize, usize) = (0, 0);

    // softer_gui delivers one totally ordered stream of input and frame
    // boundaries. A submitted frame's completion is the RENDER for the next, so
    // there is no deadline to chase, nothing to sleep on, and no separate vsync.
    if let Some((side, argb)) = window_icon_argb() {
        if let Some(image) = softer_gui::icon::IconImage::new(side, &argb) {
            gui.set_icon(&[image]);
        }
    }

    setup_audio();

    let mut ev = Event::default();

    // A submitted frame's completion is the RENDER for the next one. Tracking that
    // as a "did we submit" flag is not enough: the chain also goes quiet when a
    // frame is skipped for backpressure, and a flag that never re-arms wedges the
    // loop for good. Watch the clock instead -- if no RENDER has arrived for two
    // frame periods, ask for one. `request_frame` is a no-op inside softer_gui
    // while a present is in flight or a RENDER is pending, so asking costs nothing.
    let mut last_render = Instant::now();
    let opened = Instant::now();
    if matches!(gui, Window::Os(_)) { native::see_every_press(); }
    // Window scale factor, from softer_gui's RENDER events; 1.0 until the first arrives.
    let mut dpi_scale: f64 = 1.0;

    // The last absolute button snapshot, so a new one can be diffed into edges.
    // Keys are evdev codes under 256; the BTN_* block sits above that and is
    // tracked in the mouse mask instead.
    // Mouse buttons whose press went to the window frame; see apply_mouse_snapshot.
    let (mut was_down1, mut was_down2, mut was_mouse, mut frame_owned_mouse) = (0u128, 0u128, 0usize, 0usize);

    'app: loop {
        if should_stop() { break; }
        // A timeout, not a plain wait: the business layer (new blocks, wallet
        // updates) is polled, not pushed, so a parked pace chain still has to
        // come back and look. 16 ms matches the old ControlFlow::Poll cadence.
        gui.wait_ms(16);

        #[cfg(feature = "audio")]
        audio::set_master_volume(ui.global_audio_volume * GLOBAL_AUDIO_SCALE_FACTOR);

        // Restart a parked chain and let the frame decide whether to draw. The
        // "did anything happen" probe is deliberately NOT called here: it drains
        // zebrad's channel and resets the animation timer, so asking twice per
        // tick would consume the very work the frame is about to look for.
        if last_render.elapsed() > Duration::from_millis(32) { gui.request_frame(); }

        while gui.next_event(&mut ev) {
            if should_stop() { break 'app; }
            match ev.kind {
                EVENT_CLOSE => break 'app,

                EVENT_TEXT => input_ctx.typed.extend(ev.text().iter().map(|c| TextInput::Char(*c))),

                EVENT_COPYPASTE => {
                    // softer_gui also reports these for AltGr and a letter, and on macOS for
                    // Control and a letter, neither of which is a shortcut.
                    let mods = input_ctx.mods();
                    if !mods.alt && (mods.meta || PLATFORM != Platform::Mac) {
                        match ev.action {
                            CP_COPY  => input_ctx.typed.push(TextInput::Copy),
                            CP_CUT   => input_ctx.typed.push(TextInput::Cut),
                            CP_PASTE => input_ctx.typed.push(TextInput::Paste),
                            _ => {}
                        }
                    }
                }

                EVENT_AXES => {
                    for a in ev.axes() {
                        match a.axis {
                            // 24.8 fixed point, absolute.
                            AXIS_MOUSE_X => {
                                input_ctx.this_mouse_pos.0 = (a.delta >> 8) as isize;
                                input_ctx.mouse_moved = true;
                                input_ctx.should_process_mouse_events = true;
                            }
                            AXIS_MOUSE_Y => {
                                input_ctx.this_mouse_pos.1 = (a.delta >> 8) as isize;
                                input_ctx.mouse_moved = true;
                                input_ctx.should_process_mouse_events = true;
                            }
                            // softer_gui has already decided which device each of these
                            // came from, identically on every OS, so nothing here looks at
                            // the platform: a touchpad pans in pixels, a wheel steps in
                            // clicks, a pinch scales.
                            // softer_gui's positive is "content moves up/left"; InputCtx keeps the
                            // opposite (AppKit) sign every consumer here was written against.
                            AXIS_SCROLL_H => input_ctx.scroll_delta.0 -= a.delta as f64 / 256.0 / dpi_scale,
                            AXIS_SCROLL_V => input_ctx.scroll_delta.1 -= a.delta as f64 / 256.0 / dpi_scale,
                            AXIS_WHEEL_H => input_ctx.wheel_delta.0 -= a.delta as f64 / WHEEL_CLICK as f64,
                            AXIS_WHEEL_V => input_ctx.wheel_delta.1 -= a.delta as f64 / WHEEL_CLICK as f64,
                            AXIS_ZOOM => input_ctx.zoom_delta += a.delta as f64 / 65536.0,
                            AXIS_ROTATE => {}
                            _ => {}
                        }
                    }
                }

                EVENT_BUTTONS => {
                    // An absolute snapshot of every key and button. Edges are the
                    // difference from the previous one, OR-ed together so a press
                    // and release inside a single frame both survive to be read.
                    let (mut now1, mut now2) = (0u128, 0u128);
                    for code in 0u32..256 {
                        if !ev.button(code) { continue; }
                        match key_bit(code) {
                            Some((false, bit)) => now1 |= bit,
                            Some((true,  bit)) => now2 |= bit,
                            None => {}
                        }
                    }
                    input_ctx.keys_pressed1  |= now1 & !was_down1;
                    input_ctx.keys_released1 |= was_down1 & !now1;
                    input_ctx.keys_pressed2  |= now2 & !was_down2;
                    input_ctx.keys_released2 |= was_down2 & !now2;
                    input_ctx.keys_down1 = now1;
                    input_ctx.keys_down2 = now2;
                    let (new1, new2) = (now1 & !was_down1, now2 & !was_down2);
                    if (new1 | new2) != 0 {
                        let mods = input_ctx.mods();
                        for code in 0u32..256 {
                            let Some((high, bit)) = key_bit(code) else { continue };
                            if (if high { new2 } else { new1 }) & bit == 0 { continue; }
                            let key = if matches!(gui, Window::Os(_)) { native::layout_key(code) } else { code };
                            input_ctx.typed.push(TextInput::Key(key, mods));
                        }
                    }
                    was_down1 = now1;
                    was_down2 = now2;

                    let mut now_mouse = 0usize;
                    for code in [BTN_LEFT, BTN_MIDDLE, BTN_RIGHT] {
                        if ev.button(code) { now_mouse |= mouse_mask(code); }
                    }
                    apply_mouse_snapshot(&mut input_ctx, &mut was_mouse, &mut frame_owned_mouse, now_mouse, last_window_size);
                }

                EVENT_RENDER => {
                    last_render = Instant::now();
                    input_ctx.time = match gui {
                        Window::Os(_) => opened.elapsed().as_secs_f64(),
                        Window::Script(_) => input_ctx.time + ev.dt_fs as f64 / 1e15,
                    };
                    if ev.scale_fx != 0 { dpi_scale = ev.scale_fx as f64 / 65536.0; }
                    if ev.dt_fs != 0 { frame_period_fs = ev.dt_fs; }
                    if ev.width as usize != last_window_size.0 || ev.height as usize != last_window_size.1 {
                        last_window_size = (ev.width as usize, ev.height as usize);
                        did_window_resize = true;
                        cancel_mouse_to_window_frame(&mut input_ctx, &mut frame_owned_mouse);
                    }
                    if gui.take_full_redraw() { did_window_resize = true; }

                    unsafe {

                        let mut is_anything_happening_at_all_in_any_way = false;

                        is_anything_happening_at_all_in_any_way |= did_window_resize;
                        is_anything_happening_at_all_in_any_way |= ui.debug;
                        is_anything_happening_at_all_in_any_way |= input_ctx.mouse_moved;
                        is_anything_happening_at_all_in_any_way |= input_ctx.scroll_delta != (0.0, 0.0);
                        is_anything_happening_at_all_in_any_way |= input_ctx.wheel_delta != (0.0, 0.0);
                        is_anything_happening_at_all_in_any_way |= input_ctx.zoom_delta != 0.0;
                        is_anything_happening_at_all_in_any_way |= current_animation_t.is_some();

                        did_window_resize = false;

                        is_anything_happening_at_all_in_any_way |= !input_ctx.typed.is_empty();
                        is_anything_happening_at_all_in_any_way |= input_ctx.time >= ui.caret_flip_at;
                        is_anything_happening_at_all_in_any_way |= ui.text_drag_scrolls;

                     // is_anything_happening_at_all_in_any_way |= input_ctx.mouse_down     != 0;
                        is_anything_happening_at_all_in_any_way |= input_ctx.mouse_pressed  != 0;
                        is_anything_happening_at_all_in_any_way |= input_ctx.mouse_released != 0;

                     // is_anything_happening_at_all_in_any_way |= (input_ctx.keys_down1     | input_ctx.keys_down2)     != 0;
                        is_anything_happening_at_all_in_any_way |= (input_ctx.keys_pressed1  | input_ctx.keys_pressed2)  != 0;
                        is_anything_happening_at_all_in_any_way |= (input_ctx.keys_released1 | input_ctx.keys_released2) != 0;

                        // TODO: Poll Business for spontanious events. E.g. animations are still playing. Or, we recieved new blocks to display et cetera.
                        is_anything_happening_at_all_in_any_way |= viz_gui_anything_happened_at_all(&mut viz_state);
                        let seed_setup = std::mem::discriminant(&wallet_state.lock().unwrap().seed_setup);
                        is_anything_happening_at_all_in_any_way |= Some(seed_setup) != data.rendered_seed_setup;

                        if is_anything_happening_at_all_in_any_way == false ||
                           ev.width == 0 || ev.height == 0 { // Nothing to render.
                            last_call_to_present_instant = Instant::now();
                            continue;
                        }

                        // Note(Sam): Single threaded time is too long right now. 3 ms! So w cannot perform the wakeup here. It is too early. Optimistic wakeup should be at most 100 us early.
                        // { // Tell workers: WAKE UP WAKE UP WAKE UP!!!
                        //     while (*p_thread_context).workers_that_have_passed_the_wake_up_gate.load(Ordering::Relaxed) != (*p_thread_context).thread_count - 1 { spin_loop(); }
                        //     (*p_thread_context).workers_that_have_passed_the_wake_up_gate.store(0, Ordering::Relaxed);
                        //     (*p_thread_context).wake_up_gate.store(0, Ordering::Relaxed);
                        //     (*p_thread_context).wake_up_barrier.wait();
                        //     (*p_thread_context).is_last_time = false;
                        //     (*p_thread_context).begin_work_gate.store(0, Ordering::Relaxed);
                        //     (*p_thread_context).wake_up_gate.store(1, Ordering::Release);
                        // }

                        let target_frame_time_us = (frame_period_fs / 1_000_000_000) as usize;
                        let begin_frame_instant = Instant::now();

                        // softer_gui's back buffer is the layout this renderer already wanted: square,
                        // power-of-two, 0xAARRGGBB, stride == side. So the tiles are rasterised straight
                        // into it and the frame ends with no copy at all -- the full-screen blit this
                        // used to do was ~5.7 MB a frame at 1600x900.
                        let mut fb = gui.get_framebuffer();
                        if !fb.ok() { continue; }   // backpressure: both buffers still held by the display server
                        let fb_side = fb.side;
                        let render_target_0 = fb.pixels as *mut u8;
                        let final_output_blit_buffer = render_target_0;   // same memory; the debug overlay draws here
                        let draw_area_pixel_wide = fb_side;
                        let tiles_wide = fb_side >> RENDER_TILE_SHIFT;
                        let (window_width, window_height) = (fb.width, fb.height);
                        if window_width == 0 || window_height == 0 { continue; }

                        // `fb.key` is (generation << 2 | index), and stays put until that one
                        // buffer is reallocated; the buffers can be reallocated at different times.
                        let fb_index = (fb.key & 3) as usize;
                        if tile_cache_key[fb_index] != fb.key || tile_hashes[fb_index].len() != tiles_wide*tiles_wide {
                            tile_cache_key[fb_index] = fb.key;
                            tile_hashes[fb_index] = vec![0u64; tiles_wide*tiles_wide];
                            shown_frame_hash = 0;
                        }
                        let saved_tile_hashes = &mut tile_hashes[fb_index];

                        let mut dt = frame_period_fs as f64 / 1e15;
                        {
                            let cpu_dt = prev_frame_time_total_us as f64 / 1000000.0;
                            if cpu_dt > dt*2.0 && matches!(gui, Window::Os(_)) { dt = cpu_dt; }
                        }

                        draw_ctx.window_width = window_width as isize;
                        draw_ctx.window_height = window_height as isize;
                        *draw_ctx.draw_command_count = 0;
                        *draw_ctx.glyph_bitmap_run_allocator_position = 0;
                        // free unused fonts, except not our special ones
                        {
                            let mut put = 0;
                            for i in 0..*draw_ctx.font_tracker_count {
                                let take_ptr = draw_ctx.font_tracker_buffer.add(i);
                                if (*take_ptr).how_many_times_was_i_used == 0 && ((*take_ptr).ttf_file == DEJA_VU_SANS_MONO || (*take_ptr).ttf_file == INTER) {
                                    std::ptr::drop_in_place(take_ptr);
                                } else {
                                    let put_ptr = draw_ctx.font_tracker_buffer.add(put);
                                    if put_ptr != take_ptr {
                                        std::ptr::copy_nonoverlapping(take_ptr, put_ptr, 1);
                                    }
                                    (*put_ptr).how_many_times_was_i_used = 0;
                                    put += 1;
                                }
                            }
                            *draw_ctx.font_tracker_count = put;
                        }

                        // if input_ctx.key_pressed(KeyCode::Space) {
                        //     println!("woosh");
                        //     play_sound(SOUND_UI_WOOSH, 0.5+0.1*rand::random::<f32>(), 1.0+0.5*rand::random::<f32>());
                        // }

                        // clear screen
                        {
                            let put = draw_ctx.draw_command_buffer.add(*draw_ctx.draw_command_count);
                            *draw_ctx.draw_command_count += 1;
                            assert!(*draw_ctx.draw_command_count <= DRAW_CALL_MAX);
                            *put = DrawCommand::ClearScreenToColor { color: 0x080808 /* @todo colors */};
                        }

                        ui.input = &input_ctx;
                        ui.draw  = &draw_ctx;
                        ui.dpi_scale = dpi_scale as f32;
                        ui.delta = dt as f32;
                        ui.real_window = matches!(gui, Window::Os(_));
                        ui::take_zoom_keys(&mut ui);
                        ui.scale = ui.zoom * ui.dpi_scale;
                        ui::resolve_pane_widths(&mut ui);

                        // NOTE(Giovanni): Timer thingy //
                        //{
                        //    let timer = Timer::scope_("viz_gui_draw_the_stuff_for_the_things", true);
                               viz_gui_draw_the_stuff_for_the_things(&mut viz_state, &mut ui, &draw_ctx, dt as f32, &input_ctx);
                        //}
                        viz_state.apply_wallet_view(&wallet_state.lock().unwrap());
                        //////////////////////////////////
                        let interface_from = *draw_ctx.draw_command_count;
                        {
                            let should_quit = ui_update(&mut gui_clay, &draw_ctx, &mut ui, &mut data, &mut viz_state, wallet_state.clone());
                            if should_quit {
                                break 'app;
                            }
                        }

                        {
                            let new_height = viz_state.bc_finalized_tip_height;
                            let new_pi= (new_height / STAKING_PERIOD) * 2 + (new_height % STAKING_PERIOD > STAKING_DAY_WINDOW) as u64;
                            let old_pi= (last_frame_finalized_bc_height / STAKING_PERIOD) * 2 + (last_frame_finalized_bc_height % STAKING_PERIOD > STAKING_DAY_WINDOW) as u64;
                            last_frame_finalized_bc_height = new_height;

                            let debug_do_anyway = ui.debug && input_ctx.key_pressed(keys::KEY_F4);
                            let staking_day_counts = new_pi / 2 * STAKING_PERIOD >= STAKING_FROM_H;
                            if (staking_day_counts && (new_pi as i64 - old_pi as i64).abs() == 1) || debug_do_anyway {
                                current_animation_id = new_pi;
                                current_animation_t = Some(0.0);
                                if debug_do_anyway {
                                    current_animation_id = debug_next_animation_id;
                                    debug_next_animation_id += 1;
                                }
                            }
                            if let Some(t) = current_animation_t.as_mut() {
                                let old_t = *t;
                                *t += dt;
                                let t = *t;

                                let music_random = (1+current_animation_id).wrapping_mul(11583847947735601999);
                                let voice_random = (1+current_animation_id).wrapping_mul(13723614751765347379);

                                let music_sound;
                                let music_volume;
                                let music_visual_delay;
                                let music_sound_delay;
                                let voice_sound;
                                let voice_volume;

                                if current_animation_id & 1 == 0 {
                                    let music_index = music_random % 6;
                                    let voice_index = voice_random % 10;

                                    match music_index {
                                        5 => {
                                            music_sound = SOUND_EPIC_TRANSITION1;
                                            music_volume = 1.0;
                                            music_visual_delay = 0.5;
                                            music_sound_delay = 1.0;
                                        }
                                        4 => {
                                            music_sound = SOUND_DAMATIC_HORN3;
                                            music_volume = 1.0;
                                            music_visual_delay = 1.5;
                                            music_sound_delay = 2.0;
                                        }
                                        3 => {
                                            music_sound = SOUND_DAMATIC_HORN2;
                                            music_volume = 1.0;
                                            music_visual_delay = 1.5;
                                            music_sound_delay = 2.0;
                                        }
                                        2 => {
                                            music_sound = SOUND_DRUM_FADEIN1;
                                            music_volume = 1.2;
                                            music_visual_delay = 7.0;
                                            music_sound_delay = 7.0;
                                        }
                                        1 => {
                                            music_sound = SOUND_TRUMPET_FANFARE1;
                                            music_volume = 1.0;
                                            music_visual_delay = 12.5;
                                            music_sound_delay = 13.5;
                                        }
                                        _ => {
                                            music_sound = SOUND_DAMATIC_HORN1;
                                            music_volume = 1.0;
                                            music_visual_delay = 0.5;
                                            music_sound_delay = 1.0;
                                        }
                                    }

                                    match voice_index {
                                        9 => {
                                            voice_sound = SOUND_LOCK_AND_EARN1;
                                            voice_volume = 1.4;
                                        }
                                        8 => {
                                            voice_sound = SOUND_CLAIM_YOUR_REWARDS1;
                                            voice_volume = 1.4;
                                        }
                                        7 => {
                                            voice_sound = SOUND_SUBMIT_STAKING_TRANSACTIONS2;
                                            voice_volume = 1.4;
                                        }
                                        6 => {
                                            voice_sound = SOUND_NOW_STAKING_DAY3;
                                            voice_volume = 1.4;
                                        }
                                        5 => {
                                            voice_sound = SOUND_NOW_STAKING_DAY2;
                                            voice_volume = 1.4;
                                        }
                                        4 => {
                                            voice_sound = SOUND_TOKENS_AWAIT_STAKING1;
                                            voice_volume = 1.8;
                                        }
                                        3 => {
                                            voice_sound = SOUND_UNLEASH_YOUR_CAPITAL1;
                                            voice_volume = 1.8;
                                        }
                                        2 => {
                                            voice_sound = SOUND_SUBMIT_STAKING_TRANSACTIONS1;
                                            voice_volume = 1.8;
                                        }
                                        1 => {
                                            voice_sound = SOUND_IT_IS_TIME_TO_STAKE1;
                                            voice_volume = 1.8;
                                        }
                                        _ => {
                                            voice_sound = SOUND_NOW_STAKING_DAY1;
                                            voice_volume = 1.8;
                                        }
                                    }
                                }
                                else {
                                    let music_index = music_random % 7;
                                    let voice_index = voice_random % 6;
                                    match music_index {
                                        6 => {
                                            music_sound = SOUND_CELLO_DRONE1;
                                            music_volume = 2.0;
                                            music_visual_delay = 12.5;
                                            music_sound_delay = 13.5;
                                        }
                                        5 => {
                                            music_sound = SOUND_SOFT_CELLO1;
                                            music_volume = 1.0;
                                            music_visual_delay = 3.5;
                                            music_sound_delay = 4.5;
                                        }
                                        4 => {
                                            music_sound = SOUND_EPIC_TRANSITION1;
                                            music_volume = 1.0;
                                            music_visual_delay = 0.5;
                                            music_sound_delay = 1.0;
                                        }
                                        3 => {
                                            music_sound = SOUND_DAMATIC_HORN3;
                                            music_volume = 1.0;
                                            music_visual_delay = 1.5;
                                            music_sound_delay = 2.0;
                                        }
                                        2 => {
                                            music_sound = SOUND_DAMATIC_HORN2;
                                            music_volume = 1.0;
                                            music_visual_delay = 1.5;
                                            music_sound_delay = 2.0;
                                        }
                                        1 => {
                                            music_sound = SOUND_DRUM_FADEIN1;
                                            music_volume = 1.2;
                                            music_visual_delay = 7.0;
                                            music_sound_delay = 7.0;
                                        }
                                        _ => {
                                            music_sound = SOUND_GONG1;
                                            music_volume = 1.5;
                                            music_visual_delay = 0.2;
                                            music_sound_delay = 0.5;
                                        }
                                    }

                                    match voice_index {
                                        5 => {
                                            voice_sound = SOUND_STAKING_DAY_OVER6;
                                            voice_volume = 1.2;
                                        }
                                        4 => {
                                            voice_sound = SOUND_STAKING_DAY_OVER5;
                                            voice_volume = 1.0;
                                        }
                                        3 => {
                                            voice_sound = SOUND_STAKING_DAY_OVER4;
                                            voice_volume = 1.2;
                                        }
                                        2 => {
                                            voice_sound = SOUND_STAKING_DAY_OVER3;
                                            voice_volume = 1.2;
                                        }
                                        1 => {
                                            voice_sound = SOUND_STAKING_DAY_OVER2;
                                            voice_volume = 1.2;
                                        }
                                        _ => {
                                            voice_sound = SOUND_STAKING_DAY_OVER1;
                                            voice_volume = 1.2;
                                        }
                                    }
                                }

                                let global_sound_volume = 0.7;

                                if old_t < 0.001 && t >= 0.001 {
                                    play_sound(music_sound, global_sound_volume*music_volume, 1.0);
                                }
                                if old_t < music_sound_delay && t >= music_sound_delay {
                                    play_sound(voice_sound, global_sound_volume*voice_volume, 1.0);
                                }

                                let text_h = (window_height as f32 / 3.0).min(window_width as f32 / 12.0);

                                let text_string = if current_animation_id & 1 != 0 { "Staking Day has Ended" } else { "Staking Day has Begun" };
                                let text_y = cubic_hold((t - music_visual_delay) as f32 / 5.0, 0.1, 0.7, 0.4)*1.4 * (window_height as f32 + text_h + 30.0) - (text_h + 30.0) * 1.4;

                                let text_w = draw_ctx.measure_text_line(FontKind::Normal, text_h, text_string);
                                let text_x = window_width as f32 / 2.0 - text_w / 2.0;
                                draw_ctx.rectangle_r(text_x - 20.0, text_y - 20.0, text_x + text_w + 20.0, text_y + text_h + 20.0, 30, 0x70_000000);
                                draw_ctx.text_line(FontKind::Normal, text_x, text_y, text_h, text_string, 0xffffffff);

                                if t > 60.0 { current_animation_t = None; }
                            }
                        }

                        if ui.prev_cursor != ui.cursor {
                            ui.prev_cursor = ui.cursor;
                            gui.set_cursor(match ui.cursor {
                                CursorIcon::Default    => softer_gui::CursorShape::Arrow,
                                CursorIcon::Pointer    => softer_gui::CursorShape::Hand,
                                CursorIcon::Text       => softer_gui::CursorShape::Text,
                                CursorIcon::EwResize   => softer_gui::CursorShape::ResizeEw,
                                CursorIcon::NwseResize => softer_gui::CursorShape::ResizeNwse,
                            });
                        }

                        input_ctx.mouse_moved = false;
                        input_ctx.last_mouse_pos = input_ctx.this_mouse_pos;
                        input_ctx.scroll_delta = (0.0, 0.0);
                        input_ctx.wheel_delta = (0.0, 0.0);
                        input_ctx.zoom_delta = 0.0;

                        assert!(*draw_ctx.glyph_bitmap_run_allocator_position < GLYPH_RUN_MAX);
                        assert!(*draw_ctx.draw_command_count <= DRAW_CALL_MAX);
                        if *draw_ctx.draw_command_count == DRAW_CALL_MAX {
                            static REPORTED: std::sync::Once = std::sync::Once::new();
                            REPORTED.call_once(|| tracing::warn!(name: "gui.draw_capacity", limit = DRAW_CALL_MAX));
                        }
                        prev_frame_time_single_threaded_us = begin_frame_instant.elapsed().as_micros() as usize;

                        // Note(Sam): We want to do this earlier but we are too slow. See comment above.
                        { // Tell workers: WAKE UP WAKE UP WAKE UP!!!
                            while (*p_thread_context).workers_that_have_passed_the_wake_up_gate.load(Ordering::Relaxed) != (*p_thread_context).thread_count - 1 { spin_loop(); }
                            (*p_thread_context).workers_that_have_passed_the_wake_up_gate.store(0, Ordering::Relaxed);
                            (*p_thread_context).wake_up_gate.store(0, Ordering::Relaxed);
                            (*p_thread_context).wake_up_barrier.wait();
                            (*p_thread_context).is_last_time = false;
                            (*p_thread_context).begin_work_gate.store(0, Ordering::Relaxed);
                            (*p_thread_context).wake_up_gate.store(1, Ordering::Release);
                        }


                        #[derive(Clone, Copy)]
                        struct ExecuteCommandBufferOnTilesCtx {
                            render_target_0: *mut u8,
                            render_target_stride: usize,
                            window_width: usize,
                            window_height: usize,
                            saved_tile_hashes: *mut u64,
                            draw_ctx: *const DrawCtx,
                        }
                        let ups = ExecuteCommandBufferOnTilesCtx {
                            render_target_0,
                            render_target_stride: draw_area_pixel_wide,
                            window_width,
                            window_height,
                            saved_tile_hashes: saved_tile_hashes.as_mut_ptr(),
                            draw_ctx: &draw_ctx,
                        };
                        dennis_parallel_for(p_thread_context, true, tiles_wide*tiles_wide, &ups as *const ExecuteCommandBufferOnTilesCtx as usize,
                            |thread_id: usize, work_id: usize, work_count: usize, user_pointer: usize| {
                                unsafe {
                                    let ctx = *(user_pointer as *const ExecuteCommandBufferOnTilesCtx);
                                    let pixel_row_shift = ctx.render_target_stride.trailing_zeros() as usize;
                                    let intra_row_mask = ctx.render_target_stride.wrapping_sub(1);
                                    debug_assert!(work_count.count_ones() == 1);
                                    let tile_row_shift = work_count.trailing_zeros() / 2;
                                    let tile_x = work_id & (1usize << tile_row_shift).wrapping_sub(1);
                                    let tile_y = work_id >> tile_row_shift;

                                    let tile_pixel_x = (tile_x << RENDER_TILE_SHIFT) as u32;
                                    let tile_pixel_x2 = ((tile_x+1) << RENDER_TILE_SHIFT) as u32;
                                    let tile_pixel_y = (tile_y << RENDER_TILE_SHIFT) as u32;
                                    let tile_pixel_y2 = ((tile_y+1) << RENDER_TILE_SHIFT) as u32;
                                    if tile_pixel_x as usize >= ctx.window_width { return; }
                                    if tile_pixel_y as usize >= ctx.window_height { return; }

                                    let debug_pixel = (*(*ctx.draw_ctx).debug_pixel_inspector).unwrap_or((usize::MAX, usize::MAX));

                                    let mut scissor_x1: isize = 0;
                                    let mut scissor_y1: isize = 0;
                                    let mut scissor_x2: isize = ctx.window_width  as isize;
                                    let mut scissor_y2: isize = ctx.window_height as isize;

                                    let mut got_hash = 0u64;
                                    for should_draw in 0..2 {
                                        let should_draw = should_draw == 1;
                                        if should_draw {
                                            let saved = ctx.saved_tile_hashes.byte_add(8*work_id);
                                            if got_hash == *saved && TURN_OFF_HASH_BASED_LAZY_RENDER == 0 {
                                                return;
                                            } else {
                                                *saved = got_hash;
                                            }
                                        }
                                        let mut hasher = ahash::AHasher::default();
                                        let draw_commands = (*ctx.draw_ctx).draw_command_buffer;
                                        let draw_command_count = *(*ctx.draw_ctx).draw_command_count;
                                        for cmd_i in 0..draw_command_count {
                                            match *draw_commands.byte_add(size_of::<DrawCommand>()*cmd_i) {
                                                DrawCommand::ClearScreenToColor { color } => {
                                                    hasher.write_u64(0x83459345890234);
                                                    hasher.write_u32(color);
                                                    if should_draw == false { continue; }
                                                    let mut row_pixels = ctx.render_target_0.byte_add(((tile_pixel_x + (tile_pixel_y << pixel_row_shift)) as usize) << 2);
                                                    for _y in tile_pixel_y..tile_pixel_y2 {
                                                        let mut cursor_pixels = row_pixels;
                                                        for _x in tile_pixel_x..tile_pixel_x2 {
                                                            *(cursor_pixels as *mut u32) = color;
                                                            cursor_pixels = cursor_pixels.byte_add(4);
                                                        }
                                                        row_pixels = row_pixels.byte_add(4 << pixel_row_shift);
                                                    }
                                                }
                                                DrawCommand::Scissor { x1, y1, x2, y2 } => {
                                                    hasher.write_u64(0x897235923645643);
                                                    hasher.write_isize(x1);
                                                    hasher.write_isize(x2);
                                                    hasher.write_isize(y1);
                                                    hasher.write_isize(y2);
                                                    if should_draw == false { continue; }
                                                    scissor_x1 = x1;
                                                    scissor_y1 = y1;
                                                    scissor_x2 = x2;
                                                    scissor_y2 = y2;
                                                }
                                                DrawCommand::RoundedRectangle {
                                                    x: ofx,
                                                    x2: ofx2,
                                                    y: ofy,
                                                    y2: ofy2,
                                                    radius_tl,
                                                    radius_tr,
                                                    radius_bl,
                                                    radius_br,
                                                    color
                                                } => {
                                                    let radius_tl = radius_tl as f32;
                                                    let radius_tr = radius_tr as f32;
                                                    let radius_bl = radius_bl as f32;
                                                    let radius_br = radius_br as f32;

                                                    // The four corner tests below are mirrored left-to-right. Each is labelled and fed by the radius
                                                    // it is named for, but measures from the opposite vertical edge: radius_tl rounds the top-right
                                                    // corner, radius_tr the top-left, radius_bl the bottom-right, and radius_br the bottom-left.
                                                    // Correcting this flips every call site that passes unequal left and right radii, so those call
                                                    // sites must swap their radii in the same change.

                                                    // let radius_t = radius_tl.min(radius_tr);
                                                    // let radius_t = radius_tl.min(radius_tr);


                                                    let ix = (ofx.floor() as u32).max(tile_pixel_x);
                                                    let ix2 = (ofx2.ceil() as u32).min(tile_pixel_x2);
                                                    let iy = (ofy.floor() as u32).max(tile_pixel_y);
                                                    let iy2 = (ofy2.ceil() as u32).min(tile_pixel_y2);
                                                    if ix >= ix2 || iy >= iy2 { continue; }
                                                    hasher.write_u64(0x854893982097);
                                                    // hasher.write_u32(ofx.max(tile_pixel_x as f32 - radius).to_bits());
                                                    // hasher.write_u32(ofx2.min(tile_pixel_x2 as f32 + radius).to_bits());
                                                    // hasher.write_u32(ofy.max(tile_pixel_y as f32 - radius).to_bits());
                                                    // hasher.write_u32(ofy2.min(tile_pixel_y2 as f32 + radius).to_bits());
                                                    hasher.write_u32(ofx.to_bits());
                                                    hasher.write_u32(ofx2.to_bits());
                                                    hasher.write_u32(ofy.to_bits());
                                                    hasher.write_u32(ofy2.to_bits());
                                                    hasher.write_u32(radius_tl.to_bits());
                                                    hasher.write_u32(radius_tr.to_bits());
                                                    hasher.write_u32(radius_bl.to_bits());
                                                    hasher.write_u32(radius_br.to_bits());
                                                    hasher.write_u32(color);
                                                    if should_draw == false { continue; }
                                                    if scissor_x1 >= scissor_x2 { continue; }
                                                    if scissor_y1 >= scissor_y2 { continue; }
                                                    let mut row_pixels = ctx.render_target_0.byte_add(((ix + (iy << pixel_row_shift)) as usize) << 2);
                                                    let color_alpha = (color >> 24) as f32 / 255.0;
                                                    for _y in iy..iy2 {
                                                        let _fy = _y as f32;
                                                        let row_alpha = (1.0 - (ofy - _fy).clamp(0.0, 1.0)) * (ofy2 - _fy).clamp(0.0, 1.0);
                                                        let mut cursor_pixels = row_pixels;
                                                        for _x in ix..ix2 {
                                                            let _fx = _x as f32;
                                                            let mut cover_alpha = (1.0 - (ofx - _fx).clamp(0.0, 1.0)) * (ofx2 - _fx).clamp(0.0, 1.0) * row_alpha;
                                                            // top left
                                                            {
                                                                let lx = _fx-ofx2+radius_tl;
                                                                let ly = ofy-(_fy+1.0)+radius_tl;
                                                                let v1 = lx*lx.abs()+ly*ly.abs();
                                                                let new_alpha = radius_tl - v1.sqrt();
                                                                cover_alpha = select_float(v1 >= 0.0, cover_alpha.min(new_alpha), cover_alpha,);
                                                            }
                                                            // top right
                                                            {
                                                                let lx = ofx-(_fx+1.0)+radius_tr;
                                                                let ly = ofy-(_fy+1.0)+radius_tr;
                                                                let v1 = lx*lx.abs()+ly*ly.abs();
                                                                let new_alpha = radius_tr - v1.sqrt();
                                                                cover_alpha = select_float(v1 >= 0.0, cover_alpha.min(new_alpha), cover_alpha,);
                                                            }
                                                            // bottom left
                                                            {
                                                                let lx = _fx-ofx2+radius_bl;
                                                                let ly = _fy-ofy2+radius_bl;
                                                                let v1 = lx*lx.abs()+ly*ly.abs();
                                                                let new_alpha = radius_bl - v1.sqrt();
                                                                cover_alpha = select_float(v1 >= 0.0, cover_alpha.min(new_alpha), cover_alpha,);
                                                            }
                                                            // bottom right
                                                            {
                                                                let lx = ofx-(_fx+1.0)+radius_br;
                                                                let ly = _fy-ofy2+radius_br;
                                                                let v1 = lx*lx.abs()+ly*ly.abs();
                                                                let new_alpha = radius_br - v1.sqrt();
                                                                cover_alpha = select_float(v1 >= 0.0, cover_alpha.min(new_alpha), cover_alpha,);
                                                            }
                                                            let pixel_alpha = color_alpha * cover_alpha;

                                                            if (_x as isize) >= scissor_x1 && (_x as isize) < scissor_x2 &&
                                                               (_y as isize) >= scissor_y1 && (_y as isize) < scissor_y2 {  // @Scissor
                                                                *(cursor_pixels as *mut u32) = blend_u32(*(cursor_pixels as *mut u32), color,  (pixel_alpha * 255.0).round() as u32);
                                                            }
                                                            cursor_pixels = cursor_pixels.byte_add(4);
                                                        }
                                                        row_pixels = row_pixels.byte_add(4 << pixel_row_shift);
                                                    }
                                                },
                                                DrawCommand::TextRow { y, glyph_row_shift, color, font_tracker_id, font_row_index, glyph_bitmap_run, glyph_bitmap_run_len } => {
                                                    if (y as u32) < tile_pixel_y || (y as u32) >= tile_pixel_y2 { continue; }
                                                    if (y as isize) < scissor_y1 || (y as isize) >= scissor_y2 { continue; } // @Scissor

                                                    let font_tracker = &*(*ctx.draw_ctx).font_tracker_buffer.add(font_tracker_id as usize);
                                                    let bitmap_widths = font_tracker.cached_bitmap_widths.as_ptr();
                                                    let row_bitmaps = font_tracker.row_buffers[font_row_index as usize].as_ptr();

                                                    for i in 0..glyph_bitmap_run_len {
                                                        let (lookup_index, start_x) = *glyph_bitmap_run.add(i);
                                                        let width = *bitmap_widths.add(lookup_index as usize) as usize;

                                                        if (start_x as isize + width as isize - 1) < tile_pixel_x as isize { continue; }
                                                        if (start_x as isize) >= tile_pixel_x2 as isize { break; }
                                                        hasher.write_u64(0x8936730958944);
                                                        hasher.write_u16(lookup_index);
                                                        hasher.write_i16(start_x);
                                                        hasher.write_u16(y);
                                                        hasher.write_usize(row_bitmaps as usize);
                                                        hasher.write_usize(bitmap_widths as usize);
                                                        hasher.write_u32(color);
                                                        // TODO rethink, font id?
                                                        if should_draw == false { continue; }
                                                        if scissor_x1 >= scissor_x2 { continue; }
                                                        if scissor_y1 >= scissor_y2 { continue; }

                                                        let mut copy_data = row_bitmaps.byte_add((lookup_index as usize) << glyph_row_shift);
                                                        let mut put_data = ctx.render_target_0.byte_add((y as usize) << (pixel_row_shift+2)).byte_offset(start_x as isize *4);

                                                        let mut x1 = start_x as isize;
                                                        let x2 = (start_x as isize + width as isize).min(tile_pixel_x2 as isize);
                                                        if x1 < tile_pixel_x as isize {
                                                            copy_data = copy_data.byte_add((tile_pixel_x as isize - x1) as usize);
                                                            put_data = put_data.byte_add((tile_pixel_x as isize - x1) as usize * 4);
                                                            x1 = tile_pixel_x as isize;
                                                        }
                                                        let len = x2 - x1;
                                                        if len <= 0 { continue; }
                                                        for _x in x1..x2 {
                                                            let blend = *copy_data as u32;
                                                            copy_data = copy_data.byte_add(1);
                                                            if (_x as isize) >= scissor_x1 && (_x as isize) < scissor_x2 { // @Scissor
                                                                *(put_data as *mut u32) = blend_u32(*(put_data as *mut u32), color, blend);
                                                            }
                                                            put_data = put_data.byte_add(4);
                                                        }
                                                    }
                                                },
                                                DrawCommand::PixelLineXDef { x1, y1, x2, y2, color, thickness, } => {
                                                    if thickness <= 1.0 {
                                                        let x1 = x1.round() as isize;
                                                        let y1 = y1.round() as isize;
                                                        let x2 = x2.round() as isize;
                                                        let y2 = y2.round() as isize;
                                                        let start_x = (x1 as isize).max(tile_pixel_x as isize);
                                                        let end_x = (x2 as isize).min(tile_pixel_x2 as isize);
                                                        if start_x >= end_x { continue; }
                                                        let dy = (y2 as f32 - y1 as f32) / x2.wrapping_sub(x1) as f32;
                                                        hasher.write_u64(0x75634593484);
                                                        hasher.write_isize(x1);
                                                        hasher.write_isize(x2);
                                                        hasher.write_isize(y1);
                                                        hasher.write_isize(y2);
                                                        hasher.write_u32(color);
                                                        hasher.write_u32(dy.to_bits());
                                                        if should_draw == false { continue; }
                                                        for real_x in start_x..end_x {
                                                            let fy = y1 as f32 + dy * (real_x - x1 as isize) as f32;
                                                            let iy1 = fy.floor() as isize;
                                                            let iy2 = iy1+1;
                                                            let coverage1 = (iy2 as f32 - fy).clamp(0.0, thickness);
                                                            let coverage2 = thickness - coverage1;
                                                            let blend1 = 255.0 * linear_to_srgb_one_channel_float(coverage1);
                                                            let blend2 = 255.0 * linear_to_srgb_one_channel_float(coverage2);

                                                            if iy1 >= tile_pixel_y as isize && iy1 < tile_pixel_y2 as isize {
                                                                let pixel = ctx.render_target_0.byte_add(((real_x + (iy1 << pixel_row_shift)) as usize) << 2);
                                                                let this_color = blend_u32(*(pixel as *mut u32), color, blend1 as u32);
                                                                *(pixel as *mut u32) = blend_u32(*(pixel as *mut u32), this_color, color >> 24);
                                                            }
                                                            if iy2 >= tile_pixel_y as isize && iy2 < tile_pixel_y2 as isize {
                                                                let pixel = ctx.render_target_0.byte_add(((real_x + (iy2 << pixel_row_shift)) as usize) << 2);
                                                                let this_color = blend_u32(*(pixel as *mut u32), color, blend2 as u32);
                                                                *(pixel as *mut u32) = blend_u32(*(pixel as *mut u32), this_color, color >> 24);
                                                            }
                                                        }
                                                    } else {
                                                        // x1 is known to be less than x2 but this does not apply to y.
                                                        let by_min = y1.min(y2);
                                                        let by_max = y1.max(y2);
                                                        let ix1 = ((x1 - (thickness / 2.0)).floor() as isize - 1).max(tile_pixel_x as isize);
                                                        let ix2 = ((x2 + (thickness / 2.0)).ceil() as isize + 1).min(tile_pixel_x2 as isize);
                                                        let iy1 = ((by_min - (thickness / 2.0)).floor() as isize - 1).max(tile_pixel_y as isize);
                                                        let iy2 = ((by_max + (thickness / 2.0)).ceil() as isize + 1).min(tile_pixel_y2 as isize);
                                                        if ix1 >= ix2 || iy1 >= iy2 { continue; }

                                                        hasher.write_u64(0x75345834958);
                                                        hasher.write_u32(x1.to_bits());
                                                        hasher.write_u32(x2.to_bits());
                                                        hasher.write_u32(y1.to_bits());
                                                        hasher.write_u32(y2.to_bits());
                                                        hasher.write_u32(thickness.to_bits());
                                                        hasher.write_u32(color);
                                                        if should_draw == false { continue; }

                                                        let dx = (x2 - x1) / (y2 - y1);
                                                        for iy in iy1..iy2 {
                                                            let fx = x1 as f32 + dx * (iy - y1 as isize) as f32;
                                                            let h = (thickness / 2.0 + 1.0) / f32::sin(f32::atan(1.0/dx.abs()));
                                                            let cull_ix1;
                                                            let cull_ix2;
                                                            if h.is_normal() {
                                                                cull_ix1 = (fx - h).floor() as isize;
                                                                cull_ix2 = (fx + h).ceil() as isize;
                                                            } else {
                                                                cull_ix1 = 0;
                                                                cull_ix2 = 9999999999;
                                                            }
                                                            for ix in ix1.max(cull_ix1)..ix2.min(cull_ix2) {
                                                                let pixel = ctx.render_target_0.byte_add(((ix + (iy << pixel_row_shift)) as usize) << 2);
                                                                let coverage = (1.0 - sd_segment((ix as f32, iy as f32), (x1, y1), (x2, y2), thickness / 2.0)).clamp(0.0, 1.0);
                                                                let this_color = blend_u32(*(pixel as *mut u32), color, (coverage * 255.0) as u32);
                                                                *(pixel as *mut u32) = blend_u32(*(pixel as *mut u32), this_color, color >> 24);
                                                            }
                                                        }
                                                    }
                                                },
                                                DrawCommand::PixelLineYDef { x1, y1, x2, y2, color, thickness, } => {
                                                    if thickness <= 1.0 {
                                                        let x1 = x1.round() as i16;
                                                        let y1 = y1.round() as i16;
                                                        let x2 = x2.round() as i16;
                                                        let y2 = y2.round() as i16;
                                                        let start_y = (y1 as isize).max(tile_pixel_y as isize);
                                                        let end_y = (y2 as isize).min(tile_pixel_y2 as isize);
                                                        if start_y >= end_y { continue; }
                                                        let dx = (x2 as f32 - x1 as f32) / y2.wrapping_sub(y1) as f32;
                                                        hasher.write_u64(0x83248923897);
                                                        hasher.write_i16(x1);
                                                        hasher.write_i16(x2);
                                                        hasher.write_i16(y1);
                                                        hasher.write_i16(y2);
                                                        hasher.write_u32(color);
                                                        hasher.write_u32(dx.to_bits());
                                                        if should_draw == false { continue; }
                                                        for real_y in start_y..end_y {
                                                            let fx = x1 as f32 + dx * (real_y - y1 as isize) as f32;
                                                            let ix1 = fx.floor() as isize;
                                                            let ix2 = ix1+1;
                                                            let coverage1 = (ix2 as f32 - fx).clamp(0.0, thickness);
                                                            let coverage2 = thickness - coverage1;
                                                            let blend1 = 255.0 * linear_to_srgb_one_channel_float(coverage1);
                                                            let blend2 = 255.0 * linear_to_srgb_one_channel_float(coverage2);

                                                            if ix1 >= tile_pixel_x as isize && ix1 < tile_pixel_x2 as isize {
                                                                let pixel = ctx.render_target_0.byte_add(((ix1 + (real_y << pixel_row_shift)) as usize) << 2);
                                                                let this_color = blend_u32(*(pixel as *mut u32), color, blend1 as u32);
                                                                *(pixel as *mut u32) = blend_u32(*(pixel as *mut u32), this_color, color >> 24);
                                                            }
                                                            if ix2 >= tile_pixel_x as isize && ix2 < tile_pixel_x2 as isize {
                                                                let pixel = ctx.render_target_0.byte_add(((ix2 + (real_y << pixel_row_shift)) as usize) << 2);
                                                                let this_color = blend_u32(*(pixel as *mut u32), color, blend2 as u32);
                                                                *(pixel as *mut u32) = blend_u32(*(pixel as *mut u32), this_color, color >> 24);
                                                            }
                                                        }
                                                    } else {
                                                        // y1 is known to be less than y2 but this does not apply to x.
                                                        let bx_min = x1.min(x2);
                                                        let bx_max = x1.max(x2);
                                                        let ix1 = ((bx_min - (thickness / 2.0)).floor() as isize - 1).max(tile_pixel_x as isize);
                                                        let ix2 = ((bx_max + (thickness / 2.0)).ceil() as isize + 1).min(tile_pixel_x2 as isize);
                                                        let iy1 = ((y1 - (thickness / 2.0)).floor() as isize - 1).max(tile_pixel_y as isize);
                                                        let iy2 = ((y2 + (thickness / 2.0)).ceil() as isize + 1).min(tile_pixel_y2 as isize);
                                                        if ix1 >= ix2 || iy1 >= iy2 { continue; }

                                                        hasher.write_u64(0x75345834958);
                                                        hasher.write_u32(x1.to_bits());
                                                        hasher.write_u32(x2.to_bits());
                                                        hasher.write_u32(y1.to_bits());
                                                        hasher.write_u32(y2.to_bits());
                                                        hasher.write_u32(thickness.to_bits());
                                                        hasher.write_u32(color);
                                                        if should_draw == false { continue; }

                                                        let dx = (x2 - x1) / (y2 - y1);
                                                        for iy in iy1..iy2 {
                                                            let fx = x1 as f32 + dx * (iy - y1 as isize) as f32;
                                                            let h = (thickness / 2.0 + 1.0) / f32::sin(f32::atan(1.0/dx.abs()));
                                                            let cull_ix1;
                                                            let cull_ix2;
                                                            if h.is_normal() {
                                                                cull_ix1 = (fx - h).floor() as isize;
                                                                cull_ix2 = (fx + h).ceil() as isize;
                                                            } else {
                                                                cull_ix1 = 0;
                                                                cull_ix2 = 9999999999;
                                                            }
                                                            for ix in ix1.max(cull_ix1)..ix2.min(cull_ix2) {
                                                                let pixel = ctx.render_target_0.byte_add(((ix + (iy << pixel_row_shift)) as usize) << 2);
                                                                let coverage = (1.0 - sd_segment((ix as f32, iy as f32), (x1, y1), (x2, y2), thickness / 2.0)).clamp(0.0, 1.0);
                                                                let this_color = blend_u32(*(pixel as *mut u32), color, (coverage * 255.0) as u32);
                                                                *(pixel as *mut u32) = blend_u32(*(pixel as *mut u32), this_color, color >> 24);
                                                            }
                                                        }
                                                    }
                                                },
                                            }
                                        }
                                        got_hash = hasher.finish();
                                    }
                                }
                            });

                        let frame_hash = {
                            let mut hasher = ahash::AHasher::default();
                            hasher.write_usize(window_width);
                            hasher.write_usize(window_height);
                            for th in saved_tile_hashes.iter() { hasher.write_u64(*th); }
                            hasher.finish()
                        };
                        let need_buffer_flip = shown_frame_hash != frame_hash;

                        prev_frame_time_us = begin_frame_instant.elapsed().as_micros() as usize;

                        prev_frame_time_total_us = begin_frame_instant.elapsed().as_micros() as usize;
                        frame_stats[frame_stat_o % frame_stats.len()].single_threaded_time_us = prev_frame_time_single_threaded_us as usize;
                        frame_stats[frame_stat_o % frame_stats.len()].work_time_us = prev_frame_time_us as usize;
                        frame_stats[frame_stat_o % frame_stats.len()].full_time_us = prev_frame_time_total_us as usize;
                        frame_stat_o += 1;

                        prev_frame_time_single_thread_us_max_5_seconds = prev_frame_time_single_thread_us_max_5_seconds.max(prev_frame_time_single_threaded_us);
                        prev_frame_time_total_us_max_5_seconds = prev_frame_time_total_us_max_5_seconds.max(prev_frame_time_total_us);

                        if let Window::Script(s) = &mut gui {
                            let commands = std::slice::from_raw_parts(draw_ctx.draw_command_buffer, *draw_ctx.draw_command_count);
                            s.frame_done(draw_ctx.text_log.borrow_mut().as_mut().unwrap(), commands, ui.targets.as_deref().unwrap_or(&[]), ui.boxes.as_deref().unwrap_or(&[]), script::FrameReport {
                                single_us: prev_frame_time_single_threaded_us,
                                total_us: prev_frame_time_total_us,
                                draw_commands: *draw_ctx.draw_command_count,
                                cursor: ui.cursor,
                                zoom: ui.zoom,
                                ui_scale: ui.scale,
                                interface_from,
                            });
                        }

                        // The inspected pixel was picked at an earlier window size and can lie outside this one.
                        if let Some((x, y)) = (*draw_ctx.debug_pixel_inspector).filter(|(x, y)| *x < draw_area_pixel_wide && *y < draw_area_pixel_wide) {
                            let pixel_src = render_target_0.byte_add((x+y*draw_area_pixel_wide)*4);
                            *draw_ctx.debug_pixel_inspector_last_color = *(pixel_src as *mut u32);
                        }

                        if ui.debug {
                            // The overlay bypasses the tiles, so the tiles under it are marked
                            // stale in this buffer afterwards; else they keep its pixels for good.
                            let mut overlay_x2 = 0usize;
                            let mut overlay_y2 = 0usize;
                            *draw_ctx.draw_command_count = 0;
                            draw_ctx.text_line(FontKind::Mono, 8.0, 8.0, 13.0,
                                &format!(
                                    "Rate: {} hz | (us) deadline: {} internal:{:>5} total:{:>5} max(5s):{:>5}",
                                    (1e15 / frame_period_fs as f64) as f32,
                                    target_frame_time_us,
                                    prev_frame_time_us,
                                    prev_frame_time_total_us,
                                    prev_frame_time_total_us_max_5_seconds
                                ),
                                if prev_frame_time_total_us_max_5_seconds < target_frame_time_us { 0xff_00ff00 } else { 0xff_ff5500 },
                            );
                            draw_ctx.text_line(FontKind::Mono, 8.0, 20.0, 13.0,
                                &format!(
                                    "SINGLE THREAD PART: (us) {:>5} max(5s):{:>5}",
                                    prev_frame_time_single_threaded_us,
                                    prev_frame_time_single_thread_us_max_5_seconds
                                ),
                                0xff_00ff00,
                            );

                            // draw those commands *manually*
                            for cmd_i in 0..*draw_ctx.draw_command_count {
                                match *draw_ctx.draw_command_buffer.add(cmd_i) {
                                    DrawCommand::TextRow { y, glyph_row_shift, color, font_tracker_id, font_row_index, glyph_bitmap_run, glyph_bitmap_run_len } => {
                                        let font_tracker = &*draw_ctx.font_tracker_buffer.add(font_tracker_id as usize);
                                        let bitmap_widths = font_tracker.cached_bitmap_widths.as_ptr();
                                        let row_bitmaps = font_tracker.row_buffers[font_row_index as usize].as_ptr();

                                        for i in 0..glyph_bitmap_run_len {
                                            let (lookup_index, start_x) = *glyph_bitmap_run.add(i);
                                            let width = *bitmap_widths.add(lookup_index as usize) as usize;

                                            let mut copy_data = row_bitmaps.byte_add((lookup_index as usize) << glyph_row_shift);
                                            let mut put_data = final_output_blit_buffer.byte_add(y as usize *fb_side*4).byte_offset(start_x as isize *4);

                                            let mut x1 = start_x as isize;
                                            let x2 = (start_x as isize + width as isize).min(window_width as isize);
                                            if x1 < 0 {
                                                copy_data = copy_data.byte_add((0 - x1) as usize);
                                                put_data = put_data.byte_add((0 - x1) as usize * 4);
                                                x1 = 0;
                                            }
                                            if x1 >= x2 { continue; }
                                            overlay_x2 = overlay_x2.max(x2 as usize);
                                            overlay_y2 = overlay_y2.max(y as usize + 1);
                                            let len = x2 - x1;
                                            debug_assert!(len != 0);
                                            for _ in 0..len {
                                                let blend = *copy_data as u32;
                                                copy_data = copy_data.byte_add(1);
                                                *(put_data as *mut u32) = blend_u32(*(put_data as *mut u32), color, blend);
                                                put_data = put_data.byte_add(4);
                                            }
                                        }
                                    },
                                    _ => panic!("ehm what?"),
                                }
                            }


                            for (i, stat) in frame_stats.iter().enumerate() {
                                if !ui.frame_graph {
                                    break;
                                }
                                let thick = 2;
                                let y = 40 + thick*i;
                                let single_w = (stat.single_threaded_time_us / 10).min(window_width);
                                let work_w = (stat.work_time_us / 10).min(window_width);
                                let full_w = (stat.full_time_us / 10).min(window_width);
                                let full_w = full_w.max(work_w) - work_w;
                                let work_w = work_w.max(single_w) - single_w;
                                let single_color = if stat.full_time_us < target_frame_time_us { 0xbb77ee } else { 0xffbb33 };
                                let work_color = if stat.full_time_us < target_frame_time_us { 0x2266ee } else { 0xee2222 };
                                let full_color = if stat.full_time_us < target_frame_time_us { 0x1133ff } else { 0x991111 };
                                for t in 0..thick {
                                    if y+t >= window_height { continue; }
                                    overlay_x2 = overlay_x2.max(single_w + work_w + full_w);
                                    overlay_y2 = overlay_y2.max(y + t + 1);
                                    let mut put_ptr = final_output_blit_buffer.byte_add((y+t)*fb_side*4) as *mut u32;
                                    for x in 0..single_w {
                                        *put_ptr = blend_u32(*put_ptr, single_color, 128);
                                        put_ptr = put_ptr.byte_add(4);
                                    }
                                    for x in 0..work_w {
                                        *put_ptr = blend_u32(*put_ptr, work_color, 128);
                                        put_ptr = put_ptr.byte_add(4);
                                    }
                                    for x in 0..full_w {
                                        *put_ptr = blend_u32(*put_ptr, full_color, 128);
                                        put_ptr = put_ptr.byte_add(4);
                                    }
                                }
                            }

                            let tx2 = overlay_x2.div_ceil(RENDER_TILE_SIZE).min(tiles_wide);
                            let ty2 = overlay_y2.div_ceil(RENDER_TILE_SIZE).min(tiles_wide);
                            for ty in 0..ty2 {
                                for tx in 0..tx2 { saved_tile_hashes[ty*tiles_wide + tx] = 0; }
                            }
                        }

                        if prev_frame_time_total_us_max_5_seconds_last_reset.elapsed().as_secs() >= 5 {
                            prev_frame_time_single_thread_us_max_5_seconds = 0;
                            prev_frame_time_total_us_max_5_seconds = 0;
                            prev_frame_time_total_us_max_5_seconds_last_reset = Instant::now();
                        }

                        // frame pace is not interesting for profiling
                        let frame_pace_us = last_call_to_present_instant.elapsed().as_micros() as u64;
                        last_call_to_present_instant = Instant::now();

                        let need_buffer_flip = script::pace_frame(frame_pace_us) || need_buffer_flip || ui.debug;
                        if need_buffer_flip {
                            // A frame with the overlay on it matches no frame without, so turning
                            // the overlay off still submits.
                            shown_frame_hash = if ui.debug { 0 } else { frame_hash };
                            gui.submit();   // one present per vblank; this is what paces the next RENDER
                        }

                        // Past every reader of this frame's input: clear the edges the next batch of
                        // EVENT_BUTTONS will re-accumulate. `*_down` is level state and stays.
                        input_ctx.mouse_pressed  = 0;
                        input_ctx.mouse_released = 0;
                        input_ctx.keys_pressed1  = 0;
                        input_ctx.keys_pressed2  = 0;
                        input_ctx.keys_released1 = 0;
                        input_ctx.keys_released2 = 0;
                        input_ctx.typed.clear();
                    }
                }

                _ => {}
            }
        }
    }
    drop(render_workers);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_workers_join_before_context_is_freed() {
        for frames in [0, 3] {
            let mut context = Box::new(ThreadContext {
                stop: AtomicBool::new(false),
                wake_up_gate: AtomicU32::new(0),
                workers_that_have_passed_the_wake_up_gate: AtomicU32::new(3),
                wake_up_barrier: Barrier::new(4),
                is_last_time: false,
                thread_count: 4,
                begin_work_gate: AtomicU32::new(0),
                workers_at_job_site: AtomicU32::new(0),
                work_unit_count: 0,
                work_unit_take: AtomicU32::new(0),
                work_unit_complete: AtomicU32::new(0),
                work_user_pointer: 0,
                work_user_function: |_, _, _, _| {},
            });
            let ptr = &mut *context as *mut ThreadContext;
            let mut workers = RenderWorkers { context: ptr as usize, handles: Vec::new() };
            for id in 1..4 {
                let address = ptr as usize;
                workers.handles.push(std::thread::spawn(move || worker_thread_loop(id, address)));
            }
            let count = AtomicU32::new(0);
            for _ in 0..frames {
                while context.workers_that_have_passed_the_wake_up_gate.load(Ordering::Acquire) != 3 {
                    std::thread::yield_now();
                }
                context.workers_that_have_passed_the_wake_up_gate.store(0, Ordering::Relaxed);
                context.wake_up_gate.store(0, Ordering::Relaxed);
                context.wake_up_barrier.wait();
                context.begin_work_gate.store(0, Ordering::Relaxed);
                context.wake_up_gate.store(1, Ordering::Release);
                dennis_parallel_for(ptr, true, 64, &count as *const AtomicU32 as usize,
                    |_, _, _, address| unsafe {
                        (*(address as *const AtomicU32)).fetch_add(1, Ordering::Relaxed);
                    });
            }
            drop(workers);
            assert_eq!(count.load(Ordering::Relaxed), frames * 64);
            assert_eq!(context.workers_at_job_site.load(Ordering::Relaxed), 0);
        }
    }

    const WIN: (usize, usize) = (800, 600);

    /// The frame's reader clears edges after it has run; do the same between steps.
    fn end_frame(input: &mut InputCtx) {
        input.mouse_pressed  = 0;
        input.mouse_released = 0;
    }

    #[test]
    fn mouse_snapshot_edges_inside_window() {
        let mut input = InputCtx { this_mouse_pos: (100, 100), ..Default::default() };
        let (mut was, mut owned) = (0usize, 0usize);

        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        assert!(input.mouse_pressed(BTN_LEFT) && input.mouse_held(BTN_LEFT));
        end_frame(&mut input);

        apply_mouse_snapshot(&mut input, &mut was, &mut owned, 0, WIN);
        assert!(input.mouse_released(BTN_LEFT) && !input.mouse_held(BTN_LEFT));
        end_frame(&mut input);

        // Press and release inside one frame both survive.
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, 0, WIN);
        assert!(input.mouse_pressed(BTN_LEFT) && input.mouse_released(BTN_LEFT) && !input.mouse_held(BTN_LEFT));
        assert_eq!(owned, 0);
    }

    /// The reported bug, as softer_gui's macOS backend delivers it: the resize-edge press
    /// arrives, its release never does, and every later snapshot still carries the button.
    #[test]
    fn resize_under_held_button_does_not_stick() {
        let mut input = InputCtx { this_mouse_pos: (799, 300), ..Default::default() };
        let (mut was, mut owned) = (0usize, 0usize);

        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        assert!(input.mouse_held(BTN_LEFT));
        end_frame(&mut input);

        // RENDER reports a new size: the press belongs to the resize. Cancelled, not released.
        cancel_mouse_to_window_frame(&mut input, &mut owned);
        assert!(!input.mouse_held(BTN_LEFT) && !input.mouse_released(BTN_LEFT));
        end_frame(&mut input);

        // A key snapshot still carries the stale button: it must not come back as a press.
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        assert!(!input.mouse_pressed(BTN_LEFT) && !input.mouse_held(BTN_LEFT));

        // The patched backend repairs the old up BEFORE publishing the next real down.
        // This is one physical press, not an extra click to clear the stale state.
        input.this_mouse_pos = (400, 300);
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, 0, WIN);
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        assert!(input.mouse_pressed(BTN_LEFT) && input.mouse_held(BTN_LEFT));
        assert!(!input.mouse_released(BTN_LEFT)); // the cancelled resize must not activate a widget
        assert_eq!(owned, 0);
        end_frame(&mut input);

        input.last_mouse_pos = input.this_mouse_pos;
        input.this_mouse_pos = (420, 310);
        assert!(input.mouse_held(BTN_LEFT));
        assert_eq!(input.mouse_delta(), (20, 10));
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, 0, WIN);
        assert!(input.mouse_released(BTN_LEFT) && !input.mouse_held(BTN_LEFT));
    }

    #[test]
    fn resize_withdraws_an_unread_press() {
        let mut input = InputCtx { this_mouse_pos: (0, 300), ..Default::default() };
        let (mut was, mut owned) = (0usize, 0usize);
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        cancel_mouse_to_window_frame(&mut input, &mut owned);
        assert!(!input.mouse_pressed(BTN_LEFT) && !input.mouse_held(BTN_LEFT) && !input.mouse_released(BTN_LEFT));
    }

    #[test]
    fn press_outside_content_is_the_window_frames() {
        // Title bar (above the content) and the outer resize border.
        for pos in [(400, -10), (-3, 300), (800, 300), (400, 600)] {
            let mut input = InputCtx { this_mouse_pos: pos, ..Default::default() };
            let (mut was, mut owned) = (0usize, 0usize);

            apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
            assert!(!input.mouse_pressed(BTN_LEFT) && !input.mouse_held(BTN_LEFT), "{pos:?}");

            // Moving back inside with the stale button still carried changes nothing.
            input.this_mouse_pos = (400, 300);
            apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
            assert!(!input.mouse_pressed(BTN_LEFT) && !input.mouse_held(BTN_LEFT), "{pos:?}");

            apply_mouse_snapshot(&mut input, &mut was, &mut owned, 0, WIN);
            assert!(!input.mouse_released(BTN_LEFT) && owned == 0, "{pos:?}");

            apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
            assert!(input.mouse_pressed(BTN_LEFT) && input.mouse_held(BTN_LEFT), "{pos:?}");
        }
    }

    #[test]
    fn unknown_window_size_does_not_hide_presses() {
        let mut input = InputCtx { this_mouse_pos: (-5, -5), ..Default::default() };
        let (mut was, mut owned) = (0usize, 0usize);
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, (0, 0));
        assert!(input.mouse_pressed(BTN_LEFT) && input.mouse_held(BTN_LEFT));
    }

    #[test]
    fn frame_owned_button_leaves_the_others_alone() {
        let mut input = InputCtx { this_mouse_pos: (400, 300), ..Default::default() };
        let (mut was, mut owned) = (0usize, 0usize);
        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        cancel_mouse_to_window_frame(&mut input, &mut owned);
        end_frame(&mut input);

        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT | MOUSE_RIGHT, WIN);
        assert!(input.mouse_pressed(BTN_RIGHT) && input.mouse_held(BTN_RIGHT));
        assert!(!input.mouse_pressed(BTN_LEFT) && !input.mouse_held(BTN_LEFT));
        end_frame(&mut input);

        apply_mouse_snapshot(&mut input, &mut was, &mut owned, MOUSE_LEFT, WIN);
        assert!(input.mouse_released(BTN_RIGHT) && !input.mouse_released(BTN_LEFT));
    }

    fn approx_eq(a: u8, b: u8) -> bool {
        let da = a as i16;
        let db = b as i16;
        (da - db).abs() <= 3
    }

    #[test]
    fn test_round_trip_sampled() {
        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(17) {
                    let a = 255;

                    let (h, s, v, a2) = rgba_to_hsva(r, g, b, a);
                    let (rr, gg, bb, aa) = hsva_to_rgba(h, s, v, a2);

                    assert!(approx_eq(r, rr), "r={} rr={}", r, rr);
                    assert!(approx_eq(g, gg), "g={} gg={}", g, gg);
                    assert!(approx_eq(b, bb), "b={} bb={}", b, bb);
                    assert_eq!(a, aa);
                }
            }
        }
    }

    // Uncomment to brute-force all 16,777,216 colors
    /*
    #[test]
    fn test_round_trip_full() {
        for r in 0..=255 {
            for g in 0..=255 {
                for b in 0..=255 {
                    let a = 255;

                    let (h, s, v, a2) = rgba_to_hsva(r, g, b, a);
                    let (rr, gg, bb, aa) = hsva_to_rgba(h, s, v, a2);

                    assert!(approx_eq(r, rr), "r={} rr={}", r, rr);
                    assert!(approx_eq(g, gg), "g={} gg={}", g, gg);
                    assert!(approx_eq(b, bb), "b={} bb={}", b, bb);
                    assert_eq!(a, aa);
                }
            }
        }
    }
    */
}

/// Returns f1 is b is true.
#[inline(always)]
fn select_float(b: bool, f1: f32, f2: f32) -> f32 {
    f32::from_bits(select_u32(b, f1.to_bits(), f2.to_bits()))
}
/// Returns f1 is b is true.
#[inline(always)]
fn select_u32(b: bool, f1: u32, f2: u32) -> u32 {
    let mask = 0u32.wrapping_sub(b as u32);
    f2 ^ ((f1 ^ f2) & mask)
}

#[inline(always)]
fn blend_u32(color_1: u32, color_2: u32, blend: u32) -> u32 {
    let b1 = (color_1 >> 0) & 0xff;
    let g1 = (color_1 >> 8) & 0xff;
    let r1 = (color_1 >> 16) & 0xff;
    let b2 = (color_2 >> 0) & 0xff;
    let g2 = (color_2 >> 8) & 0xff;
    let r2 = (color_2 >> 16) & 0xff;
    let blend = clamp_u32(blend, 0, 255);
    let b = (b1 as u32 * (255 - blend) + b2 * blend) / 255;
    let g = (g1 as u32 * (255 - blend) + g2 * blend) / 255;
    let r = (r1 as u32 * (255 - blend) + r2 * blend) / 255;
    r << 16 | g << 8 | b
}
#[inline(always)]
fn clamp_u32(u: u32, min: u32, max: u32) -> u32 {
    let v1 = select_u32(u <= min, min, u);
    select_u32(v1 >= max, max, v1)
}
#[inline(always)]
fn linear_to_srgb_one_channel_float(linear: f32) -> f32 {
    if linear <= 0.0031308 {
        12.92 * linear
    } else {
        1.055 * fast_powf(linear, 1.0 / 2.4)  - 0.055
    }
}
#[inline(always)]
fn srgb_to_linear_one_channel_float(srgb: f32) -> f32 {
    if srgb <= 0.04045 {
        srgb / 12.92
    } else {
        fast_powf((srgb + 0.055) / 1.055, 2.4)
    }
}

#[inline(always)]
pub fn fast_log2(x: f32) -> f32 {
    // Decompose x = 2^e * m, with m in [1,2)
    let ui = x.to_bits();
    let e  = ((ui >> 23) & 0xFF) as i32 - 127;
    let m  = f32::from_bits((ui & 0x7FFFFF) | 0x3F80_0000); // 1.m

    // taylor ln(m) around 1: ln(m) ≈ t*(1 - t/2 + t^2/3)
    // then log2(m) = ln(m) * (1/ln 2)
    let t = m - 1.0;
    let ln_m = t * (1.0 - 0.5 * t + (1.0/3.0) * t * t);
    let inv_ln2 = 1.442_695_040_888_963_4_f32; // 1/ln(2)

    e as f32 + ln_m * inv_ln2
}

#[inline(always)]
pub fn fast_exp2(x: f32) -> f32 {
    // x = i + f, i = floor(x), f in [0,1)
    let i = x.floor();
    let f = x - i;

    // exp2(f) = e^(f ln2) ≈ 1 + a f + (a^2/2) f^2 + (a^3/6) f^3
    let a = 0.693_147_180_559_945_3_f32; // ln(2)
    let f2 = f * f;
    let f3 = f2 * f;
    let poly = 1.0 + a*f + 0.5*a*a*f2 + (a*a*a)*(1.0/6.0)*f3;

    // scale by 2^i via exponent bits
    let ei = (i as i32 + 127).clamp(0, 255);
    let scale = f32::from_bits((ei as u32) << 23);
    scale * poly
}

#[inline(always)]
pub fn fast_powf(x: f32, y: f32) -> f32 {
    // Domain: x > 0. For x<=0 you must special-case as you would with powf.
    fast_exp2(y * fast_log2(x))
}

#[inline(always)]
fn sd_segment(
    p: (f32, f32),
    a: (f32, f32),
    b: (f32, f32),
    r: f32,
) -> f32 {
    let ba = (b.0 - a.0, b.1 - a.1);
    let pa = (p.0 - a.0, p.1 - a.1);

    let dot_pa_ba = pa.0 * ba.0 + pa.1 * ba.1;
    let dot_ba_ba = ba.0 * ba.0 + ba.1 * ba.1;

    // Avoid divide-by-zero if segment is degenerate
    let h = if dot_ba_ba != 0.0 {
        (dot_pa_ba / dot_ba_ba).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let dx = pa.0 - h * ba.0;
    let dy = pa.1 - h * ba.1;

    (dx * dx + dy * dy).sqrt() - r
}

#[inline]
fn clamp01(x: f32) -> f32 {
    if x < 0.0 { 0.0 } else if x > 1.0 { 1.0 } else { x }
}

#[inline]
fn smoothstep01(u: f32) -> f32 {
    // cubic: 3u^2 - 2u^3
    let u = clamp01(u);
    let u2 = u * u;
    (3.0 * u2) - (2.0 * u2 * u)
}

/// Cubic spline with a true "stand still" plateau.
/// Maps t in [0,1] to y in [0,1].
///
/// hold_start: start time of the standstill (0..1)
/// hold_end:   end time of the standstill   (0..1), should be > hold_start
/// hold_y:     y value during the hold (typically 0.5), should be in [0,1]
///
/// Notes:
/// - y'(0)=0, y'(hold_start)=0, y'(hold_end)=0, y'(1)=0
/// - y is constant in [hold_start, hold_end]
pub fn cubic_hold(t: f32, hold_start: f32, hold_end: f32, hold_y: f32) -> f32 {
    let t = clamp01(t);
    let hs = clamp01(hold_start);
    let he = clamp01(hold_end);
    let hy = clamp01(hold_y);

    // Avoid division by zero / nonsense ranges
    // If hold region collapses, this becomes a single smoothstep.
    let eps = 1.0e-6;

    if he <= hs + eps {
        return smoothstep01(t);
    }

    if t <= hs {
        // Ease 0 -> hy over [0, hs]
        let denom = if hs > eps { hs } else { eps };
        let u = t / denom;
        return hy * smoothstep01(u);
    }

    if t < he {
        // Flat hold
        return hy;
    }

    // Ease hy -> 1 over [he, 1]
    let denom = (1.0 - he);
    let denom = if denom > eps { denom } else { eps };
    let u = (t - he) / denom;
    hy + (1.0 - hy) * smoothstep01(u)
}
