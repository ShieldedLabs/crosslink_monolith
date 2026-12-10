#![allow(warnings)]

const ONE_cTAZ: u64 = 100_000_000;
/// Logical pixels a scroll container moves per mouse-wheel click (three 16 px lines, the
/// browser convention). A touchpad pans 1:1 with the fingers instead.
pub const WHEEL_LINE: f32 = 48.0;

use std::net::Shutdown;
use std::thread::current;
use std::{hash::Hash};
use crate::{keys::*, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, CursorIcon};
use clay_layout as clay;
use clay::{Clay, Declaration};
use clay::render_commands::RenderCommandConfig;
use clay::render_commands::RenderCommandConfig::{Rectangle, ScissorStart, ScissorEnd};
use clay::layout::{Alignment, LayoutAlignmentX, LayoutAlignmentY};
use std::collections::HashMap;
use std::cell::RefCell;
//use clay::*; // @Temporary
use FontKind::Normal;
use wallet::{ BlockHeight, SPENDABLE_CONFIRMATIONS, TxParts, TxStatus, Unfunded, WalletState, WalletTxKind, WalletTxPart, WalletRosterMember, FinalizerFilters, FinalizerRecencyStatus, PubKeyID, str_from_ctaz };

use super::*;

thread_local! {
    static TEXT_MEASURE_CACHE: RefCell<HashMap<(u32, u32, String), f32, ahash::RandomState>> = RefCell::new(HashMap::with_hasher(ahash::RandomState::new()));
}

pub fn magic<'a, 'b, T>(mut_ref: &'a mut T) -> &'b mut T {
    let mut_ref = mut_ref as *mut T;
    return unsafe { &mut *mut_ref };
}

#[derive(Debug, Default)]
pub struct UiData {
    pub per_frame_strs: Vec<String>,
    seed_field: Option<u32>,
    pub rendered_seed_setup: Option<std::mem::Discriminant<wallet::SeedSetup>>,

    pub send_address:  String,
    // wallet::decode_send_address of the pasted address, cached so it doesn't rerun every frame
    pub send_address_checked: String,
    pub send_address_ua: Option<wallet::UnifiedAddress>,
    pub send_address_err: String,
    pub send_amount_index: usize,
    pub stake_address: String,
    // ed25519-verify of the pasted address, cached so it doesn't rerun every frame
    pub stake_address_checked: String,
    pub stake_address_cap: Option<wallet::bft::FinalizerAddress>,
    pub stake_amount_index: usize,
    pub recv_address:  String,

    pub textboxes: HashMap<u32, TextboxState>,
    pub scroll_containers: HashMap<u32, ScrollContainerState>,

    pub openables: HashMap<u32, OpenableState>,
    /// The rows "Edit Stake" expanded or collapsed, put back as they were when it closes, as
    /// its scroll is.
    pub edit_stake_openables: Vec<u32>,

    pub tooltip_text: String,
    pub tooltip_wrap: Wrap,
    pub tooltip_font: FontKind,
    pub jump_target_pos: bool,

    pub hovered_finalizer_pk: PubKeyID,

    /// Every finalizer's unconverted commission (key, zats), copied from the viz state each frame.
    pub finalizer_banks: Vec<(PubKeyID, u64)>,
    /// Text of the amount box in the Convert Commission modal, in cTAZ.
    pub convert_amount: String,

    /// The memo typed in the Send modal, how it is sent, and whether its transaction is padded.
    pub send_memo: String,
    pub send_memo_kind: wallet::MemoKind,
    pub send_memo_pad: bool,
    /// Whether memo diagrams show what compact blocks carry of each action, not the whole action.
    pub memo_compact_view: bool,
    /// The memo whose layout the Memo dialog shows.
    pub memo_layout_view: Option<MemoLayoutView>,
}

/// A memo to show, and how it sits in its transaction.
#[derive(Debug, Clone, Default)]
pub struct MemoLayoutView {
    pub text: String,
    /// "Magic, public", "Magic, encrypted, decrypted by user wallet", "Normal memo", ...
    pub how: String,
    pub layout: wallet::TxLayout,
}

pub fn bank_balance(banks: &[(PubKeyID, u64)], pk: &PubKeyID) -> u64 {
    banks.iter().find(|(k, _)| k == pk).map_or(0, |(_, v)| *v)
}

/// The mined withdrawal of the bond keyed `bond_key`, matched by key over the whole list so the
/// answer does not depend on where the asking row sits or how far the history is scrolled.
pub fn claim_for_bond(txs: &[wallet::WalletTx], bond_key: wallet::bft::BondKey) -> Option<(WalletTxPart, BlockHeight)> {
    for tx in txs {
        if !(tx.is_on_bc() && tx.h.is_in_block()) {
            continue;
        }
        let Some(staking_action) = tx.staking_action else { continue; };
        if tx.kind() == WalletTxKind::ClaimUnstake && staking_action.bond_key() == bond_key {
            // NOTE: ignoring fee
            return Some((WalletTxPart::from_staking_action(tx.staking_action), tx.h));
        }
    }
    None
}

/// What still stops a bond unbonded at `unbonded_h` from being withdrawn in a block at `next_h`,
/// on a chain finalized up to `finalized_h`. Mirrors the chain's rules in `validate_delegation_bonds`:
/// a staking day, the action delay after the unbonding, and the withdrawal finality rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithdrawWait {
    Ready,
    /// The staking calendar holds it until block `from_h`.
    Calendar { from_h: u64 },
    /// The chain has to finalize block `needs_h` first.
    Finality { needs_h: u64 },
}

pub fn withdraw_wait(
    staking: &wallet::bft::StakingParameters,
    rule: Option<wallet::bft::WithdrawalFinality>,
    unbonded_h: u64,
    next_h: u64,
    finalized_h: u64,
) -> WithdrawWait {
    let (period, window) = (staking.period as u64, staking.day_window as u64);
    let mut from_h = next_h.max(unbonded_h + staking.action_delay as u64);
    if from_h % period >= window {
        from_h = (from_h / period + 1) * period;
    }
    if from_h > next_h {
        return WithdrawWait::Calendar { from_h };
    }
    if let Some(rule) = rule {
        let needs_h = staking.withdrawal_required_finalized(rule, unbonded_h.min(u32::MAX as u64) as u32) as u64;
        if finalized_h < needs_h {
            return WithdrawWait::Finality { needs_h };
        }
    }
    WithdrawWait::Ready
}

/// Roughly how long `blocks` blocks take, in the one unit that suits it: "about 3 days", "about 1 minute".
pub fn str_from_blocks(blocks: u64) -> String {
    let minutes = (blocks * BLOCK_SECONDS + 59) / 60;
    let (n, unit) = if minutes >= 36 * 60 {
        ((minutes + 12 * 60) / (24 * 60), "day")
    } else if minutes >= 90 {
        ((minutes + 30) / 60, "hour")
    } else {
        (minutes.max(1), "minute")
    };
    format!("about {} {}{}", n, unit, if n == 1 { "" } else { "s" })
}

/// "1.25" cTAZ -> zats; up to 8 decimal places, no sign, nothing else.
pub fn parse_ctaz(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() { return None; }
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s, ""),
    };
    if frac.len() > 8 || !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) { return None; }
    let whole: u64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let frac: u64 = if frac.is_empty() { 0 } else { format!("{frac:0<8}").parse().ok()? };
    whole.checked_mul(ONE_cTAZ)?.checked_add(frac)
}

/// "[first edge..last edge]" counted in characters, never bytes: the input is whatever the
/// clipboard held, and a byte cut inside a character panics, which aborts the node.
pub fn abbreviate_ends(s: &str, edge: usize) -> String {
    let count = s.chars().count();
    if count < 2 * edge {
        return format!("[{s}]");
    }
    let mut head_end = s.len();
    let mut tail_start = s.len();
    for (i, (byte_o, _)) in s.char_indices().enumerate() {
        if i == edge { head_end = byte_o; }
        if i == count - edge { tail_start = byte_o; }
    }
    format!("[{}..{}]", &s[..head_end], &s[tail_start..])
}

/// ui.textbox creates a missing entry empty, and empty parses as "no time filter", so the
/// entry must already hold the stored filter before the first call or opening the popup clears it.
/// The text cut to fit `max_w` pixels, ending in an ellipsis where it had to be cut.
pub fn fit_text(ui: &mut Context, s: &str, font: FontKind, h: f32, max_w: f32) -> String {
    let draw = ui.draw();
    if draw.measure_text_line(font, h, s) <= max_w { return s.to_string(); }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let t: String = chars[..mid].iter().collect::<String>().trim_end().to_string() + "…";
        if draw.measure_text_line(font, h, &t) <= max_w { lo = mid; } else { hi = mid - 1; }
    }
    chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
}

pub fn seed_seconds_textbox(textboxes: &mut HashMap<u32, TextboxState>, id: u32, seconds: u32) {
    if textboxes.contains_key(&id) {
        return;
    }
    let mut text_buf = Vec::new();
    if seconds != 0 {
        text_buf.extend(seconds.to_string().chars());
    }
    textboxes.insert(id, TextboxState { text_buf, ..Default::default() });
}

/// Comfortably above a finalizer address (134 characters) and a unified address with three receivers.
const PASTED_ADDRESS_MAX_CHARS: usize = 512;

/// The clipboard text a paste button stores: trimmed, bounded, and filtered like the Ctrl+V path in lib.rs.
pub fn pasted_address(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.trim().chars().take(PASTED_ADDRESS_MAX_CHARS) {
        if c >= ' ' && c != '\u{7f}' { out.push(c); }
    }
    out
}


#[macro_export]
macro_rules! frame_strf {
    ($data:expr, $($arg:tt)*) => {
        $data.frame_str(&format_args!($($arg)*).to_string())
    };
}

#[macro_export]
macro_rules! set_tooltip_text {
    ($data:expr, $($arg:tt)*) => {
        $data.tooltip_text = format_args!($($arg)*).to_string();
        $data.tooltip_wrap = Wrap::default();
        $data.tooltip_font = FontKind::Normal;
    };
}

impl UiData {
    pub fn frame_str(&mut self, str: &str) -> &String {
        self.per_frame_strs.push(str.to_string().clone());
        return self.per_frame_strs.last().unwrap();
    }
}

pub fn dbg_ui(ui: &mut Context, is_rendering: bool) -> bool {


    if ui.input().key_pressed(KEY_F3) {
        ui.debug = !ui.debug;
        let shift = (ui.input().key_held(KEY_LEFTSHIFT) || ui.input().key_held(KEY_RIGHTSHIFT));
        ui.frame_graph = shift;
    }
    if ui.input().key_pressed(KEY_F5) {
        unsafe {
            if *ui.draw().debug_pixel_inspector == None {
                ui.pixel_inspector_primed = true;
            } else {
                *ui.draw().debug_pixel_inspector = None;
                ui.pixel_inspector_primed = false;
            }
        }
    }

    if ui.input().key_pressed(KEY_F8) {
        ui.viz_op = ui.viz_op.cycle_next();
    }

    if ui.pixel_inspector_primed {
        if ui.input().mouse_pressed(BTN_LEFT) {
            unsafe {
                *ui.draw().debug_pixel_inspector = Some((ui.input().mouse_pos().0.clamp(0, ui.draw().window_width) as usize, ui.input().mouse_pos().1.clamp(0, ui.draw().window_height) as usize));
            }
            ui.pixel_inspector_primed = false;
        }
    }

    if is_rendering {
        if ui.pixel_inspector_primed {
            ui.draw().text_line(FontKind::Mono, 0.0, 0.0, 16.0, "Pixel Inspector is Primed! Click to select pixel.", 0xff_00ff00);
        }
        if let Some((x, y)) = unsafe { *ui.draw().debug_pixel_inspector } {
            let x = x as isize; let y = y as isize;
            let mut draw_x = 0;
            let mut draw_y = 0;
            if x < ui.draw().window_width/2 { draw_x = ui.draw().window_width - 256 };
            if y < ui.draw().window_height/2 { draw_y = ui.draw().window_height - 256 };
            let color = unsafe { *ui.draw().debug_pixel_inspector_last_color };
            ui.draw().rectangle(draw_x as f32, draw_y as f32, draw_x as f32 + 256.0, draw_y as f32 + 256.0, 0xff_000000 | color);
            ui.draw().text_line(FontKind::Mono, draw_x as f32, draw_y as f32, 12.0, &format!("({},{}) = {:X}", x, y, color), 0xff_000000 | (color ^ u32::MAX));
        }
    }

    return false;
}

#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default, Hash, Ord, Eq)] pub enum Direction { #[default] LeftToRight, TopToBottom }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default)]                pub enum Floating  { #[default] None, Parent, Corner, Root(f32, f32), Below(f32), Modal, ModalCentre, Tooltip(f32, f32) }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default)]                pub enum ClipMode  { #[default] None, ClipX, ClipY, Clip, Scroll(f32), ScrollBoth(f32, f32) }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default, Hash, Ord, Eq)] pub struct Align   { x: AlignX, y: AlignY }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default, Hash, Ord, Eq)] pub enum AlignX    { #[default] Left, Right, Center }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default, Hash, Ord, Eq)] pub enum AlignY    { #[default] Top, Bottom, Center }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd)]                         pub enum Sizing    { Fit(f32, f32), Grow(f32, f32), Fixed(f32), Percent(f32) }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default, Hash, Ord, Eq)] pub struct Id      { id: u32, offset: u32, base_id: u32, len: usize, chars: *const u8 }
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Default, Hash, Ord, Eq)] pub enum Wrap      { #[default] Words, Newline, None, Chars }
impl Default for Sizing { fn default() -> Self { Self::Fit(0.0, f32::MAX) } }
impl Align {
    pub const TopLeft:     Self = Self { y: AlignY::Top,    x: AlignX::Left };
    pub const Top:         Self = Self { y: AlignY::Top,    x: AlignX::Center };
    pub const TopRight:    Self = Self { y: AlignY::Top,    x: AlignX::Right };
    pub const Left:        Self = Self { y: AlignY::Center, x: AlignX::Left };
    pub const Center:      Self = Self { y: AlignY::Center, x: AlignX::Center };
    pub const Right:       Self = Self { y: AlignY::Center, x: AlignX::Right };
    pub const BottomLeft:  Self = Self { y: AlignY::Bottom, x: AlignX::Left };
    pub const Bottom:      Self = Self { y: AlignY::Bottom, x: AlignX::Center };
    pub const BottomRight: Self = Self { y: AlignY::Bottom, x: AlignX::Right };
}
// why can we not `use` these? namaste
pub const TopLeft:     Align = Align::TopLeft;
pub const Top:         Align = Align::Top;
pub const TopRight:    Align = Align::TopRight;
pub const Left:        Align = Align::Left;
pub const Center:      Align = Align::Center;
pub const Right:       Align = Align::Right;
pub const BottomLeft:  Align = Align::BottomLeft;
pub const Bottom:      Align = Align::Bottom;
pub const BottomRight: Align = Align::BottomRight;

#[macro_export] macro_rules! fit {
    ($min:expr, $max:expr) => { Sizing::Fit($min, $max) };
    ($min:expr)            => { fit!($min, f32::MAX) };
    ()                     => { fit!(0.0) };
}
#[macro_export] macro_rules! grow {
    ($min:expr, $max:expr) => { Sizing::Grow($min, $max) };
    ($min:expr)            => { grow!($min, f32::MAX) };
    ()                     => { grow!(0.0) };
}
#[macro_export] macro_rules! fixed { ($val:expr) => { Sizing::Fixed($val) }; }
#[macro_export] macro_rules! percent {
    ($percent:expr) => {{
        const _: () = assert!(
            $percent >= 0.0 && $percent <= 1.0,
            "Percent value must be between 0.0 and 1.0 inclusive!"
        );
        Sizing::Percent($percent)
    }};
}

use ClipMode::{ClipX, ClipY, Clip, Scroll};
use Direction::*;

pub const Id: Id = Id { id: 0, offset: 0, base_id: 0, len: 0, chars: std::ptr::null() };

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Decl {
    id: Id,
    direction: Direction,
    floating: Floating,
    colour: (u8, u8, u8, u8),
    radius: (f32, f32, f32, f32),
    padding: (f32, f32, f32, f32),
    clip: ClipMode,
    child_gap: f32,
    align: Align,
    width:  Sizing,
    height: Sizing,
}
// Ease-of-use constant for the builder pattern thing, so you can write Decl{..Decl} to get a default Decl.
// I can't do #[derive_const(Default)] because that's only on Rust nightly. And it would probably be complex anyway.
pub const Decl: Decl = Decl {
    id:        Id,
    direction: Direction::LeftToRight,
    floating:  Floating::None,
    colour:    (0,   0,   0,   0),
    radius:    (0.0, 0.0, 0.0, 0.0),
    padding:   (0.0, 0.0, 0.0, 0.0),
    clip:      ClipMode::None,
    child_gap: 0.0,
    align:     TopLeft,
    width:     Sizing::Fit(0.0, f32::MAX),
    height:    Sizing::Fit(0.0, f32::MAX),
};

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct TextDecl {
    font: FontKind,
    h: f32,
    colour: (u8, u8, u8, u8),
    align: AlignX,
    wrap: Wrap,
}
pub const TextDecl: TextDecl = TextDecl {
    font: FontKind::Normal,
    h: 0.0,
    colour: WHITE,
    align: AlignX::Left,
    wrap: Wrap::Words,
};



impl Id {
    pub const VIZ_GUI: Self = Self { id: 1, ..Id };
    pub const CHAIN_MINIMAP_POW: Self = Self { id: 0x6d69_6e6d, ..Id };
    pub const CHAIN_MINIMAP_POS: Self = Self { id: 0x6d70_6f73, ..Id };
    fn clay(&self) -> clay::id::Id {
        clay::id::Id {
            id: clay::Clay_ElementId {
                id: self.id,
                offset: self.offset,
                baseId: self.base_id,
                stringId: clay::Clay_String {
                    isStaticallyAllocated: false,
                    length: self.len as i32,
                    chars: self.chars as *const std::ffi::c_char
                }
            }
        }
    }
}
pub fn id(label: &str) -> Id {
    let id = unsafe { clay::Clay__HashString(label.into(), 0, clay::Clay__GetParentElementId()) };
    Id {
        id: id.id,
        offset: id.offset,
        base_id: id.baseId,
        len: id.stringId.length as usize,
        chars: id.stringId.chars as *const u8
    }
}

pub fn id_index(label: &str, index: u32) -> Id {
    let id = unsafe { clay::Clay__HashString(label.into(), index, clay::Clay__GetParentElementId()) };
    Id {
        id: id.id,
        offset: id.offset,
        base_id: id.baseId,
        len: id.stringId.length as usize,
        chars: id.stringId.chars as *const u8
    }
}

pub const GROWS_WIDE: usize = 1;
pub const GROWS_TALL: usize = 2;

#[derive(Default)] pub struct Element { decl: Decl }
pub fn elem() -> Element { elem_bgn(); Element::default() }
impl Drop for Element { fn drop(&mut self) { elem_end(); } }

pub fn elem_bgn() { unsafe { clay::Clay__OpenElement();  } }
pub fn elem_end() { unsafe { clay::Clay__CloseElement(); } }

pub const Clay_ElementId_ZERO: clay::Clay_ElementId = clay::Clay_ElementId { id: 0, offset: 0, baseId: 0, stringId: clay::Clay_String { isStaticallyAllocated: false, length: 0, chars: std::ptr::null() } };
pub const Clay_SizingMinMax_ZERO: clay::Clay_SizingMinMax = clay::Clay_SizingMinMax { min: 0f32, max: f32::MAX };
pub const Clay_SizingAxis_ZERO: clay::Clay_SizingAxis = clay::Clay_SizingAxis {
    size: clay::Clay_SizingAxis__bindgen_ty_1 { minMax: Clay_SizingMinMax_ZERO },
    type_: clay::Clay__SizingType_CLAY__SIZING_TYPE_FIT
};
pub const Clay_Sizing_ZERO: clay::Clay_Sizing = clay::Clay_Sizing { width: Clay_SizingAxis_ZERO, height: Clay_SizingAxis_ZERO };
pub const Clay_Padding_ZERO: clay::Clay_Padding = clay::Clay_Padding { left: 0, right: 0, top: 0, bottom: 0 };
pub const Clay_ChildAlignment_ZERO: clay::Clay_ChildAlignment = clay::Clay_ChildAlignment { x: 0 as _, y: 0 as _ };
pub const Clay_LayoutConfig_ZERO: clay::Clay_LayoutConfig = clay::Clay_LayoutConfig {
    sizing: Clay_Sizing_ZERO,
    padding: Clay_Padding_ZERO,
    childGap: 0,
    childAlignment: Clay_ChildAlignment_ZERO,
    layoutDirection: clay::Clay_LayoutDirection_CLAY_LEFT_TO_RIGHT,
};
pub const Clay_Color_ZERO: clay::Clay_Color = clay::Clay_Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
pub const Clay_CornerRadius_ZERO: clay::Clay_CornerRadius = clay::Clay_CornerRadius { topLeft: 0f32, topRight: 0f32, bottomLeft: 0f32, bottomRight: 0f32 };
pub const Clay_ElementDeclaration_ZERO: clay::Clay_ElementDeclaration = clay::Clay_ElementDeclaration {
    id: Clay_ElementId_ZERO,
    layout: Clay_LayoutConfig_ZERO,
    backgroundColor: Clay_Color_ZERO,
    cornerRadius: Clay_CornerRadius_ZERO,
    aspectRatio: clay::Clay_AspectRatioElementConfig { aspectRatio: 0.0 },
    image: clay::Clay_ImageElementConfig { imageData: std::ptr::null_mut() },
    floating: clay::Clay_FloatingElementConfig {
        offset: clay::Clay_Vector2 { x: 0f32, y: 0f32 },
        expand: clay::Clay_Dimensions { width: 0f32, height: 0f32 },
        parentId: 0,
        zIndex: 0,
        attachPoints: clay::Clay_FloatingAttachPoints {
            element: clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_LEFT_TOP,
            parent:  clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_LEFT_TOP,
        },
        pointerCaptureMode: clay::Clay_PointerCaptureMode_CLAY_POINTER_CAPTURE_MODE_CAPTURE,
        attachTo: clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_NONE,
        clipTo: clay::Clay_FloatingClipToElement_CLAY_CLIP_TO_NONE
    },
    custom: clay::Clay_CustomElementConfig { customData: std::ptr::null_mut() },
    clip: clay::Clay_ClipElementConfig { horizontal: false, vertical: false, childOffset: clay::Clay_Vector2 { x: 0f32, y: 0f32 } },
    border: clay::Clay_BorderElementConfig {
        color: Clay_Color_ZERO,
        width: clay::Clay_BorderWidth { left: 0, right: 0, top: 0, bottom: 0, betweenChildren: 0 }
    },
    userData: std::ptr::null_mut(),
};

    pub fn decl(item: Decl) {
        fn sizing(sizing: Sizing) -> clay::layout::Sizing {
            match sizing {
                Sizing::Fit(min, max)  => { clay::layout::Sizing::Fit(min, max) }
                Sizing::Grow(min, max) => { clay::layout::Sizing::Grow(min, max) }
                Sizing::Fixed(x)       => { clay::layout::Sizing::Fixed(x) }
                Sizing::Percent(p)     => { clay::layout::Sizing::Percent(p) }
            }
        }

        let mut decl = Clay_ElementDeclaration_ZERO;
        decl.backgroundColor = clay::Clay_Color {
            r: item.colour.0 as f32,
            g: item.colour.1 as f32,
            b: item.colour.2 as f32,
            a: (item.colour.3 | 0x01) as f32
        };
        decl.id = item.id.clay().id;
        let (clip_x, clip_y) = match item.clip {
            ClipMode::None         => (false, false, ),
            ClipMode::ClipX        => (true,  false, ),
            ClipMode::ClipY        => (false, true,  ),
            ClipMode::Clip         => (true,  true,  ),
            ClipMode::Scroll(_)    => (false, true,  ),
            ClipMode::ScrollBoth(_, _) => (true,  true,  ),
        };
        decl.clip = clay::Clay_ClipElementConfig {
            horizontal: clip_x,
            vertical:   clip_y,
            childOffset: match item.clip {
                ClipMode::Scroll(y) => clay::Clay_Vector2 { x: 0.0, y },
                ClipMode::ScrollBoth(y, x) => clay::Clay_Vector2 { x, y },
                _                   => clay::Clay_Vector2 { x: 0.0, y: 0.0 },
            }
        };
        match item.floating {
            Floating::Parent => {
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_PARENT;
                decl.floating.clipTo = clay::Clay_FloatingClipToElement_CLAY_CLIP_TO_ATTACHED_PARENT;
                decl.floating.attachPoints = clay::Clay_FloatingAttachPoints {
                    element: clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_CENTER_CENTER,
                    parent:  clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_CENTER_CENTER,
                };
                // TODO: decl.floating.pointerCaptureMode = clay::Clay_PointerCaptureMode_CLAY_POINTER_CAPTURE_MODE_PASSTHROUGH;
            },
            Floating::Below(gap) => {
                // Hangs under its parent's bottom edge, right sides aligned, and takes no room
                // in the layout: a dropdown.
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_PARENT;
                decl.floating.offset.y = gap;
                decl.floating.attachPoints = clay::Clay_FloatingAttachPoints {
                    element: clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_RIGHT_TOP,
                    parent:  clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_RIGHT_BOTTOM,
                };
            },
            Floating::Corner => {
                // Sits in its parent's bottom right corner: a resize grip.
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_PARENT;
                decl.floating.clipTo = clay::Clay_FloatingClipToElement_CLAY_CLIP_TO_ATTACHED_PARENT;
                decl.floating.attachPoints = clay::Clay_FloatingAttachPoints {
                    element: clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_RIGHT_BOTTOM,
                    parent:  clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_RIGHT_BOTTOM,
                };
            },
            Floating::Root(x, y) => {
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_ROOT;
                decl.floating.offset.x = x;
                decl.floating.offset.y = y;
                decl.floating.attachPoints = clay::Clay_FloatingAttachPoints {
                    element: clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_LEFT_TOP,
                    parent:  clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_LEFT_TOP,
                };
                decl.floating.pointerCaptureMode = clay::Clay_PointerCaptureMode_CLAY_POINTER_CAPTURE_MODE_PASSTHROUGH;
            },
            // A modal's shade covers the whole window above every other floating element, the
            // Network Info card's drop-down among them, and keeps the pointer from what it covers.
            // Only a tooltip goes above it.
            Floating::Modal => {
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_ROOT;
                decl.floating.zIndex = 1;
                decl.floating.pointerCaptureMode = clay::Clay_PointerCaptureMode_CLAY_POINTER_CAPTURE_MODE_CAPTURE;
            },
            Floating::ModalCentre => {
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_PARENT;
                decl.floating.zIndex = 1;
                decl.floating.attachPoints = clay::Clay_FloatingAttachPoints {
                    element: clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_CENTER_CENTER,
                    parent:  clay::Clay_FloatingAttachPointType_CLAY_ATTACH_POINT_CENTER_CENTER,
                };
            },
            Floating::Tooltip(x, y) => {
                decl.floating.attachTo = clay::Clay_FloatingAttachToElement_CLAY_ATTACH_TO_ROOT;
                decl.floating.offset.x = x;
                decl.floating.offset.y = y;
                decl.floating.zIndex = 2;
                decl.floating.pointerCaptureMode = clay::Clay_PointerCaptureMode_CLAY_POINTER_CAPTURE_MODE_PASSTHROUGH;
            },
            _ => {},
        }
        decl.layout.sizing.width  = clay::Clay_SizingAxis::from(sizing(item.width));
        decl.layout.sizing.height = clay::Clay_SizingAxis::from(sizing(item.height));
        // Which sides take whatever room the layout leaves, which is no size the scale sets.
        // The scripted runs read it back from the render command (`GROWS_WIDE`).
        decl.userData = (matches!(item.width, Sizing::Grow(..)) as usize * GROWS_WIDE | matches!(item.height, Sizing::Grow(..)) as usize * GROWS_TALL) as *mut std::ffi::c_void;
        decl.layout.padding = clay::Clay_Padding::from(clay::Clay_Padding {
            left:   item.padding.0 as u16,
            right:  item.padding.1 as u16,
            top:    item.padding.2 as u16,
            bottom: item.padding.3 as u16,
        });
        decl.layout.childGap = item.child_gap as u16;
        decl.layout.childAlignment = clay::Clay_ChildAlignment { x: item.align.x as _, y: item.align.y as _ };
        decl.layout.layoutDirection = item.direction as _;
        decl.cornerRadius = clay::Clay_CornerRadius {
            topLeft:     item.radius.0,
            topRight:    item.radius.1,
            bottomLeft:  item.radius.2,
            bottomRight: item.radius.3
        };

        unsafe { clay::Clay__ConfigureOpenElement(decl); }
    }

impl Element {
    fn decl(&mut self, item: Decl) -> &mut Self {
        decl(item);
        self.decl = item;
        self
    }
}


pub const WHITE:            (u8, u8, u8, u8) = (0xff, 0xff, 0xff, 0xff);
// pub const PANE_COL:         (u8, u8, u8, u8) = (0x12, 0x12, 0x12, 0xff); // @FigmaScreenshot
pub const PANE_COL:         (u8, u8, u8, u8) = (0x13, 0x13, 0x13, 0xff); // @FigmaScreenshot
pub const INACTIVE_TAB_COL: (u8, u8, u8, u8) = (0x0f, 0x0f, 0x0f, 0xff);
pub const ACTIVE_TAB_COL:   (u8, u8, u8, u8) = PANE_COL;

pub const BUTTON_GREY:      (u8, u8, u8, u8) = (0x24, 0x24, 0x24, 0xff); // @FigmaScreenshot
pub const BUTTON_BLUE:      (u8, u8, u8, u8) = (0x1a, 0x36, 0x51, 0xff); // @FigmaScreenshot
pub const BUTTON_ORANGE:    (u8, u8, u8, u8) = (0x59, 0x41, 0x11, 0xff); // @FigmaScreenshot

pub const MODAL_COL: (u8, u8, u8, u8) = (0x1e, 0x1e, 0x1e, 0xff); // @FigmaScreenshot

pub const TRANSACTION_HISTORY_CONTAINER_COL: (u8, u8, u8, u8) = (0x22, 0x22, 0x24, 0xff); // @FigmaScreenshot

pub const fn clay_colour(colour: (u8, u8, u8, u8)) -> clay::Color { clay::Color::rgba(colour.0 as f32, colour.1 as f32, colour.2 as f32, colour.3 as f32) }

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub enum Modal {
    #[default] None,
    Jump,
    Send,
    Receive,
    Stake,
    Unstake,
    Retarget,
    ConvertRewards, // own finalizer commission -> bond
    User, // settings
    MemoLayout, // one memo, and how it sits in its transaction
}

pub fn rgba_to_hsva(r: u8, g: u8, b: u8, a: u8) -> (u8, u8, u8, u8) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    // Compute Hue (0–1)
    let h = if delta == 0.0 {
        0.0
    } else if max == rf {
        ((gf - bf) / delta).rem_euclid(6.0)
    } else if max == gf {
        (bf - rf) / delta + 2.0
    } else {
        (rf - gf) / delta + 4.0
    } / 6.0;

    // Compute Saturation and Value (0–1)
    let s = if max == 0.0 { 0.0 } else { delta / max };
    let v = max;

    // Convert to u8 range
    let h8 = (h * 255.0).round().clamp(0.0, 255.0) as u8;
    let s8 = (s * 255.0).round().clamp(0.0, 255.0) as u8;
    let v8 = (v * 255.0).round().clamp(0.0, 255.0) as u8;

    (h8, s8, v8, a)
}

pub fn hsva_to_rgba(h: u8, s: u8, v: u8, a: u8) -> (u8, u8, u8, u8) {
    let hf = (h as f32 / 255.0) * 6.0;  // 0..6
    let sf = s as f32 / 255.0;          // 0..1
    let vf = v as f32 / 255.0;          // 0..1

    let c = vf * sf;
    let x = c * (1.0 - ((hf % 2.0) - 1.0).abs());
    let m = vf - c;

    let (rf, gf, bf) = match hf as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x), // covers sector 5
    };

    let r = ((rf + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = ((gf + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = ((bf + m) * 255.0).round().clamp(0.0, 255.0) as u8;

    (r, g, b, a)
}

pub trait HSVA_RGBA {
    #[inline(always)] fn hsva(self) -> Self;
    #[inline(always)] fn rgba(self) -> Self;
}
impl HSVA_RGBA for (u8, u8, u8, u8) {
    #[inline(always)] fn hsva(self) -> Self { rgba_to_hsva(self.0, self.1, self.2, self.3) }
    #[inline(always)] fn rgba(self) -> Self { hsva_to_rgba(self.0, self.1, self.2, self.3) }
}

const DEFAULT_AUDIO_VOLUME: f32 = 0.4;
const JUMP_INPUT: &str = "Goto Height Input";
const EDIT_STAKE_SCROLL: &str = "Edit Stake Scroll Container";

impl Context {
    pub fn new() -> Context { Context { scale: 1f32, zoom: 1f32, dpi_scale: 1f32, global_audio_volume: DEFAULT_AUDIO_VOLUME, left_pane_width: LEFT_PANE_W, right_pane_width: RIGHT_PANE_W, ..Default::default() } }
    pub fn draw(&self)  -> &DrawCtx  { unsafe { &*self.draw     } }
    pub fn input(&self) -> &InputCtx { unsafe { &*self.input    } }

    pub fn scale(&self, size: f32) -> f32 { (size * self.scale).floor() }
    pub fn scale32(&self, size: f32) -> u32 { self.scale(size) as u32 }
    pub fn scale16(&self, size: f32) -> u16 { self.scale(size) as u16 }

    pub fn hovered_raw(&self, id: Id) -> bool { unsafe { clay::Clay_PointerOver(id.clay().id) } }
    pub fn hovered(&self, id: Id) -> bool {
        self.mouse_pressed_id == Id::default() && self.hovered_raw(id)
    }
    pub fn hovered_uniquely(&self, id: Id) -> bool {
        self.mouse_pressed_id == Id::default() && self.hovered_id == id
    }

    pub fn checkbox(
        &mut self,
        id: Id,
        checked: &mut bool,
        label: &str,
        width: f32,
    ) {
        let icon = if *checked { ICON_CHECK } else { ICON_CIRCLE_EMPTY };
        let (clicked, colour, text_colour) = self.button_ex(
            true, BUTTON_GREY, id, true, CursorIcon::Pointer,
        );
        if let _ = elem().decl(Decl {
            id,
            colour,
            child_gap: self.scale(8.0),
            radius: self.scale(4.0).dup4(),
            align: Center,
            direction: LeftToRight,
            width: fit!(width),
            height: fixed!(self.scale(BUTTON_H)),
            ..Decl
        }) {
            self.text(icon, TextDecl {
                font: Icons,
                h: self.scale(TEXT_BODY),
                colour: text_colour,
                align: AlignX::Center,
                ..TextDecl
            });
            self.text(label, TextDecl {
                h: self.scale(TEXT_BODY),
                colour: text_colour,
                align: AlignX::Left,
                ..TextDecl
            });
            if clicked { *checked = !*checked; }
        }
    }

    // TODO(Giovanni): We should probably merge the two checkboxes and make
    // a single more __customizabile__ one
    pub fn checkbox_pill(
        &mut self,
        id: Id,
        checked: &mut bool,
        label: &str,
        width: Sizing,
    ) {
        self.checkbox_pill_ex(id, checked, label, width, true)
    }

    /// A pill checkbox that, unless `enabled`, shows its state and cannot be pressed.
    pub fn checkbox_pill_ex(
        &mut self,
        id: Id,
        checked: &mut bool,
        label: &str,
        width: Sizing,
        enabled: bool,
    ) {
        let icon = if *checked { ICON_CHECK } else { ICON_CIRCLE_EMPTY };
        let base = BUTTON_GREY.mul(if *checked { 0.95 } else { 0.85 });
        let (clicked, colour, text_colour) = self.button_ex(
            true, base, id, enabled, if enabled { CursorIcon::Pointer } else { CursorIcon::Default },
        );
        let radius = self.scale(18.0);
        if let _ = elem().decl(Decl {
            id, colour,
            child_gap: self.scale(8.0),
            padding: self.scale(10.0).dup4(),
            radius: radius.dup4(),
            align: Left,
            direction: LeftToRight,
            width,
            height: fit!(radius * 2.0),
            ..Decl
        }) {
            self.text(icon, TextDecl {
                font: Icons,
                h: self.scale(TEXT_BODY),
                colour: text_colour,
                align: AlignX::Center,
                ..TextDecl
            });
            self.text(label, TextDecl {
                h: self.scale(TEXT_BODY),
                colour: text_colour,
                align: AlignX::Center,
                ..TextDecl
            });
            if clicked { *checked = !*checked; }
        }
    }

    /// `grip` names something dragged to resize what is beside it, and is empty for all else.
    fn log_target(&mut self, id: Id, enabled: bool, pointer: bool, grip: &str) {
        let Some(log) = self.targets.as_mut() else { return };
        let e = unsafe { clay::Clay_GetElementData(id.clay().id) };
        if !e.found { return; }
        let b = e.boundingBox;
        log.push(crate::script::LoggedTarget { b: [b.x as i32, b.y as i32, (b.x + b.width) as i32, (b.y + b.height) as i32], enabled, pointer, grip: grip.to_string() });
    }

    pub fn button_ex(&mut self, act_on_press: bool, colour: (u8, u8, u8, u8), id: Id, enabled: bool, pointer_on_hover: CursorIcon) -> (bool, (u8, u8, u8, u8), (u8, u8, u8, u8)) {

        let mouse_hover = self.hovered_raw(id);
        let key_hover   = self.nav_enable && self.nav_id == id.id;

        let mouse_held     = mouse_hover && self.input().mouse_held(BTN_LEFT);
        let mouse_pressed  = mouse_hover && self.input().mouse_pressed(BTN_LEFT);
        let mouse_released = mouse_hover && self.input().mouse_released(BTN_LEFT);

        let key_held     = key_hover && self.input().key_held(KEY_ENTER);
        let key_pressed  = key_hover && self.input().key_pressed(KEY_ENTER);
        let key_released = key_hover && self.input().key_released(KEY_ENTER);

        if mouse_pressed { self.mouse_pressed_id = id; }
        if key_pressed   { self.key_pressed_id   = id; }
        let mouse_activated  = enabled && self.mouse_pressed_id == id && if act_on_press { mouse_pressed } else { mouse_released };
        let key_activated    = enabled && self.key_pressed_id   == id && if act_on_press { key_pressed   } else { key_released   };

        if mouse_hover && pointer_on_hover != CursorIcon::Default &&
            (self.mouse_pressed_id == Id::default() || self.mouse_pressed_id == id) {
            self.cursor = pointer_on_hover;
        }
        self.log_target(id, enabled, pointer_on_hover != CursorIcon::Default, "");

        let held      = mouse_held      || key_held;
        let hover     = mouse_hover     || key_hover;
        let pressed   = mouse_pressed   || key_pressed;
        let released  = mouse_released  || key_released;
        let activated = mouse_activated || key_activated;


        let mut hsva = colour.hsva();
        if !enabled {
            hsva.2 = hsva.2.mul(0.75);
            hsva.1 = hsva.1.mul(0.75);
        } else if !held && hover {
            hsva.2 = ((hsva.2 as f32) * 1.25).min(255.0) as u8;
        } else if held && (self.mouse_pressed_id == id || self.key_pressed_id == id) {
            hsva.2 = hsva.2.mul(0.85);
        }
        let colour = hsva.rgba();

        // let mut text_hsva = hsva; // WHITE.hsva();
        // // text_hsva.1 = text_hsva.1.mul(0.5);
        // text_hsva.2 = ((text_hsva.2 as f32) * 3.0).min(255.0) as u8;

        let mut text_hsva = WHITE.hsva();

        text_hsva.0 = hsva.0;
        text_hsva.1 = hsva.1.mul(0.45);
        text_hsva.2 = 0xf8;

        if !enabled {
            text_hsva.2 = text_hsva.2.mul(0.5);
        }
        let text_colour = text_hsva.rgba();

        if !self.nav_skip && !self.nav_id_to_idx.contains_key(&id.id) {
            let n = self.nav_id_to_idx.len();
            assert!(n == self.nav_idx_to_id.len());
            self.nav_id_to_idx.insert(id.id, n);
            self.nav_idx_to_id.push(id.id);
        }

        (activated, colour, text_colour)
    }

    pub fn button(&mut self, id: Id) -> (bool, (u8, u8, u8, u8), (u8, u8, u8, u8)) { return self.button_ex(true, BUTTON_GREY, id, true, CursorIcon::Default); }

    pub fn text(&self, label: &str, decl: TextDecl) {
        let config = clay::text::TextConfig::new()
            .font_id(decl.font as u16)
            .font_size(decl.h as u16)
            .color(clay_colour(decl.colour))
            .alignment(match decl.align {
                AlignX::Left   => clay::text::TextAlignment::Left,
                AlignX::Right  => clay::text::TextAlignment::Right,
                AlignX::Center => clay::text::TextAlignment::Center,
            })
            .wrap_mode(match decl.wrap {
                Wrap::Words   => clay::text::TextElementConfigWrapMode::Words,
                Wrap::Newline => clay::text::TextElementConfigWrapMode::Newline,
                Wrap::None    => clay::text::TextElementConfigWrapMode::None,
                Wrap::Chars   => clay::text::TextElementConfigWrapMode::Chars
            })
            .end();
        unsafe { clay::Clay__OpenTextElement(label.into(), config.into()) };
    }

    pub fn tab_ex(&mut self,
              radius: (f32, f32, f32, f32),
              padding: (f32, f32, f32, f32),
              tab_id: &mut Id,
              id: Id,
              label: &str) -> Id {
        let tab_text_h = self.scale(TEXT_BODY);
        let padding = (padding.0, padding.1, self.scale(10.0), self.scale(10.0));

        let radius = (radius.0, radius.1, 0.0, 0.0);

        let (clicked, _, _) = self.button(id);
        if clicked || *tab_id == Id::default() {
            *tab_id = id;
        }

        if let _ = elem().decl(Decl {
            id,
            radius, padding,
            colour: if *tab_id == id { ACTIVE_TAB_COL } else { INACTIVE_TAB_COL },
            width: grow!(),
            height: grow!(),
            align: Center,
            ..Decl
        }) {
            let colour = WHITE.mul(if *tab_id == id { 1.0 } else { 0.6 });
            self.text(label, TextDecl { colour, h: tab_text_h, align: AlignX::Center, ..TextDecl });
        }

        id
    }

    pub fn tab(&mut self,
           radius:  (f32, f32, f32, f32),
           padding: (f32, f32, f32, f32),
           tab_id: &mut Id,
           label: &str) -> Id {
        let id = id(label);
        self.tab_ex(radius, padding, tab_id, id, label)
    }

    pub fn textbox(&mut self, data: &mut UiData, id: Id, hint: &str, text_decl: TextDecl) -> String {
        self.textbox_inner(data, id, hint, text_decl, 1)
    }

    fn textbox_inner(&mut self, data: &mut UiData, id: Id, hint: &str, text_decl: TextDecl, lines: usize) -> String {
        let child_gap = self.scale(12.0); // @Duplicate :TextBox
        let padding   = child_gap.dup4(); // @Duplicate :TextBox
        let radius    = child_gap.dup4(); // @Duplicate :TextBox

        let (activated, colour, text_colour) = self.button_ex(true, BUTTON_GREY, id, true, CursorIcon::Text);

        if activated {
            self.nav_id = id.id;
            self.nav_enable = true;
        }

        // While a press is held, the frame loop gives the focus to what was pressed, so a
        // request from a control that acts on press waits for the release.
        let focus_now = self.mouse_pressed_id == Id::default() && self.focus_request.is_some_and(|label| ui::id(label).id == id.id);
        if focus_now {
            self.focus_request = None;
            self.nav_id = id.id;
            self.nav_enable = true;
        }

        let text = {
            let mut textbox_state = &mut data.textboxes.entry(id.id).or_default();
            if focus_now {
                textbox_state.selection = (textbox_state.text_buf.len(), 0);
            }

            textbox_state.h = text_decl.h;
            textbox_state.font = text_decl.font;
            textbox_state.lines = lines;

            if self.nav_id == id.id {
                let mut moved = false;

                let shift = (self.input().key_held(KEY_LEFTSHIFT)   || self.input().key_held(KEY_RIGHTSHIFT));
                let ctrl  = (self.input().key_held(KEY_LEFTCTRL) || self.input().key_held(KEY_RIGHTCTRL));

                if !shift && textbox_state.selection.1 != textbox_state.selection.0 {
                    let (min, max) = (textbox_state.selection.0.min(textbox_state.selection.1),
                                      textbox_state.selection.0.max(textbox_state.selection.1));
                    if self.input().key_pressed(KEY_RIGHT) { moved = true; textbox_state.selection.0 = max; }
                    if self.input().key_pressed(KEY_LEFT)  { moved = true; textbox_state.selection.0 = min; }
                } else {
                    if self.input().key_pressed(KEY_RIGHT) { moved = true;                                      { textbox_state.selection.0 += 1; }   }
                    if self.input().key_pressed(KEY_LEFT)  { moved = true; { if (textbox_state.selection.0 > 0) { textbox_state.selection.0 -= 1; } } }
                }

                if self.input().key_pressed(KEY_HOME)       { moved = true; textbox_state.selection.0 = 0; }
                if self.input().key_pressed(KEY_UP)    { moved = true; textbox_state.selection.0 = 0; }

                if self.input().key_pressed(KEY_END)        { moved = true; textbox_state.selection.0 = textbox_state.text_buf.len(); }
                if self.input().key_pressed(KEY_DOWN)  { moved = true; textbox_state.selection.0 = textbox_state.text_buf.len(); }

                textbox_state.selection.0 = textbox_state.selection.0.min(textbox_state.text_buf.len());
                textbox_state.selection.1 = textbox_state.selection.1.min(textbox_state.text_buf.len());

                if moved && !shift {
                    textbox_state.selection.1 = textbox_state.selection.0;
                }

                let has_selection = (textbox_state.selection.1 != textbox_state.selection.0);

                let select_all = (ctrl && self.input().key_pressed(KEY_A)) || activated;
                let copy       = (ctrl && self.input().key_pressed(KEY_C));
                let cut        = (ctrl && self.input().key_pressed(KEY_X)) || (shift && self.input().key_pressed(KEY_DELETE));

                let backspace = self.input().key_pressed(KEY_BACKSPACE);
                let delete    = self.input().key_pressed(KEY_DELETE);
                let has_input = self.input().text_input.is_some();

                let should_copy = has_selection && (copy || cut);
                let should_cut  = has_selection && cut;

                if select_all {
                    textbox_state.selection.1 = 0;
                    textbox_state.selection.0 = textbox_state.text_buf.len();
                }

                // Sort selection
                let (mut min, mut max) = (textbox_state.selection.0.min(textbox_state.selection.1),
                                          textbox_state.selection.0.max(textbox_state.selection.1));

                if min == max {
                    if backspace   { min = min.saturating_sub(1); }
                    else if delete { max = max.saturating_add(1); }
                }

                min = min.min(textbox_state.text_buf.len());
                max = max.min(textbox_state.text_buf.len());

                if should_copy {
                    // Send text at selection to clipboard
                    let slice = &textbox_state.text_buf[min..max];

                    let mut text = String::with_capacity(slice.len() * 4);
                    text.extend(slice.iter().copied());
                    self.input().send_to_clipboard(&text);
                }

                if (backspace || delete || should_cut || has_input) {
                    // Replace text at selection with text input
                    let pre_slice = &textbox_state.text_buf[..min];
                    let pst_slice = &textbox_state.text_buf[max..];

                    let input_len = if let Some(input) = &self.input().text_input { input.len() } else { 0 };

                    let mut new_buf = Vec::with_capacity(pre_slice.len() + input_len + pst_slice.len());
                    new_buf.extend_from_slice(pre_slice);
                    if let Some(input) = &self.input().text_input {
                        new_buf.extend_from_slice(input);
                    }
                    new_buf.extend_from_slice(pst_slice);

                    textbox_state.text_buf = new_buf;
                    textbox_state.selection.0 = min + input_len;

                    textbox_state.selection.1 = textbox_state.selection.0;
                }
            }

            let mut text = String::with_capacity(textbox_state.text_buf.len() * 4);
            text.extend(textbox_state.text_buf.iter().copied());

            text
        };

        let str = frame_strf!(data, "{} ", text);

        if let _ = elem().decl(Decl {
            id,
            padding, child_gap, radius,
            width: grow!(),
            height: Sizing::Fit(text_decl.h * lines as f32 + padding.1 + padding.3, f32::MAX),
            clip: if lines > 1 { ClipMode::None } else { ClipX },
            colour,
            ..Decl
        }) {

            let use_hint  = text.len() <= 0;
            let str       = if use_hint { hint } else { str };
            // Clay emits one text command per wrapped line, borrowing a slice of this string.
            let text_start = str.as_ptr() as usize;
            let colour    = if use_hint { let mut hsva = text_colour.hsva(); hsva.2 /= 2; hsva.rgba() } else { text_colour };
            let text_decl = TextDecl { colour, ..text_decl };

            self.text(&str, text_decl);
            data.textboxes.get_mut(&id.id).unwrap().text_start = text_start;
        }

        text
    }

    pub fn slider(&mut self, id: Id, value: f32, horizontal: bool, length: Sizing) -> f32 {
        let track_thickness = self.scale(10.0);
        let grab_thickness = self.scale(24.0);
        let mut new_value = value;
        let mouse_hover = self.hovered_raw(id);
        self.log_target(id, true, true, "");
        if mouse_hover && self.input().mouse_pressed(BTN_LEFT) {
            self.mouse_pressed_id = id;
        }
        if self.mouse_pressed_id == id &&
           (self.input().mouse_held(BTN_LEFT) || self.input().mouse_pressed(BTN_LEFT)) {
            let element_data = unsafe { clay::Clay_GetElementData(id.clay().id) };
            if element_data.found {
                if horizontal && element_data.boundingBox.width > 0.0 {
                    new_value = ((self.input().mouse_pos().0 as f32 - element_data.boundingBox.x) / element_data.boundingBox.width).clamp(0.0, 1.0);
                } else if !horizontal && element_data.boundingBox.height > 0.0 {
                    new_value = 1.0 - ((self.input().mouse_pos().1 as f32 - element_data.boundingBox.y) / element_data.boundingBox.height).clamp(0.0, 1.0);
                }
            }
        }
        if mouse_hover {
            self.cursor = CursorIcon::Pointer;
        }
        let active = self.mouse_pressed_id == id;
        let track_colour = if active { (0x40, 0x40, 0x45, 0xff) } else if mouse_hover { (0x35, 0x35, 0x3a, 0xff) } else { (0x28, 0x28, 0x2c, 0xff) };
        let fill_colour = if active { (0x55, 0x95, 0xdf, 0xff) } else { (0x3a, 0x7a, 0xc7, 0xff) };
        if let _ = elem().decl(Decl {
            id,
            width: if horizontal { length } else { fixed!(grab_thickness) },
            height: if horizontal { fixed!(grab_thickness) } else { length },
            align: Center,
            ..Decl
        }) {
            if let _ = elem().decl(Decl {
                colour: track_colour,
                radius: (track_thickness / 2.0).dup4(),
                width: if horizontal { grow!() } else { fixed!(track_thickness) },
                height: if horizontal { fixed!(track_thickness) } else { grow!() },
                direction: if horizontal { LeftToRight } else { TopToBottom },
                align: if horizontal { Left } else { Bottom },
                clip: if horizontal { ClipX } else { ClipY },
                ..Decl
            }) {
                if let _ = elem().decl(Decl {
                    colour: fill_colour,
                    radius: (track_thickness / 2.0).dup4(),
                    width: if horizontal { Sizing::Percent(new_value) } else { grow!() },
                    height: if horizontal { grow!() } else { Sizing::Percent(new_value) },
                    ..Decl
                }) {}
            }
        }
        new_value
    }

    pub fn scroll_container<'data>(&mut self, data: &'data mut UiData, id: Id, scroll_end_height: f32) -> (Id, ClipMode, &'data mut f32, f32, f32, f32) {
        let mut scroll_container_state = data.scroll_containers.entry(id.id).or_insert(Default::default());

        scroll_container_state.content_height = {
            let scroll_container_data: clay::Clay_ScrollContainerData = unsafe { clay::Clay_GetScrollContainerData(id.clay().id) };
            if scroll_container_data.found {
                scroll_container_data.contentDimensions.height
            } else {
                0.0
            }
        };

        scroll_container_state.content_width = {
            let scroll_container_data: clay::Clay_ScrollContainerData = unsafe { clay::Clay_GetScrollContainerData(id.clay().id) };
            if scroll_container_data.found {
                scroll_container_data.contentDimensions.width
            } else {
                0.0
            }
        };

        scroll_container_state.viewport_width = {
            let scroll_container_data: clay::Clay_ScrollContainerData = unsafe { clay::Clay_GetScrollContainerData(id.clay().id) };
            if scroll_container_data.found {
                scroll_container_data.scrollContainerDimensions.width
            } else {
                0.0
            }
        };

        let max = scroll_container_state.content_height / self.scale - scroll_end_height;
        let max_x = (scroll_container_state.content_width - scroll_container_state.viewport_width) / self.scale;

        if self.hovered(id) && !self.suppress_scroll_for_clay {
            let shift = self.input().key_held(KEY_LEFTSHIFT) || self.input().key_held(KEY_RIGHTSHIFT);
            // A touchpad pans by the distance the fingers moved; a wheel steps a
            // fixed WHEEL_LINE per click. Which device is which was decided upstream.
            let dy = self.input().scroll_delta.1 as f32 + self.input().wheel_delta.1 as f32 * WHEEL_LINE;
            let dx = self.input().scroll_delta.0 as f32 + self.input().wheel_delta.0 as f32 * WHEEL_LINE;
            if shift {
                scroll_container_state.scroll_x -= dy / self.scale;
            } else {
                scroll_container_state.scroll -= dy;
            }
            scroll_container_state.scroll_x -= dx / self.scale;

            if self.input().key_pressed(KEY_PAGEUP) {
                scroll_container_state.scroll -= scroll_container_state.viewport_height / self.scale;
            }
            if self.input().key_pressed(KEY_PAGEDOWN) {
                scroll_container_state.scroll += scroll_container_state.viewport_height / self.scale;
            }
            if self.input().key_pressed(KEY_HOME) {
                scroll_container_state.scroll = 0.0;
            }
            if self.input().key_pressed(KEY_END) {
                scroll_container_state.scroll = max;
            }
        }

        if scroll_container_state.scroll > max {
            scroll_container_state.scroll = max;
        }
        if scroll_container_state.scroll < 0.0 {
            scroll_container_state.scroll = 0.0;
        }
        if scroll_container_state.scroll_x > max_x {
            scroll_container_state.scroll_x = max_x;
        }
        if scroll_container_state.scroll_x < 0.0 {
            scroll_container_state.scroll_x = 0.0;
        }

        let clip = if max_x > 0.0 {
            ClipMode::ScrollBoth(-scroll_container_state.scroll * self.scale, -scroll_container_state.scroll_x * self.scale)
        } else {
            Scroll(-scroll_container_state.scroll * self.scale)
        };

        (id,
         clip,
         &mut scroll_container_state.scroll,
         scroll_container_state.content_height,
         scroll_container_state.viewport_height,
         max)
    }

    pub fn scroll_container_bgn(
        &mut self,
        data: &mut UiData,
        padding: (f32, f32, f32, f32), child_gap: f32,
        id: Id, clip: ClipMode, scroll: f32, content_h: f32, viewport_h: f32, max: f32
    ) {
        elem_bgn();
        decl(Decl {
            id: id_index("Outer Container", id.id),
            colour: TRANSACTION_HISTORY_CONTAINER_COL,
            radius: padding.0.dup4(),
            width:  percent!(1.0),
            height: grow!(),
            direction: LeftToRight,
            align: TopLeft,
            ..Decl
        });
        elem_bgn();
        decl(Decl {
            id,
            padding: (padding.0, 0.0, padding.2, padding.3),
            child_gap,
            width:  grow!(),
            height: percent!(1.0),
            direction: TopToBottom,
            clip,
            align: Top,
            ..Decl
        });
    }
    pub fn scroll_container_end(
        &mut self,
        data: &mut UiData,
        padding: (f32, f32, f32, f32),
        id: Id, clip: ClipMode, scroll: f32, content_h: f32, viewport_h: f32, max: f32
    ) {
        elem_end();

        let radius = self.scale(6.0);

        let scrollbar_region_h = viewport_h - padding.2 - padding.3;

        let handle_height = {
            let handle_pct = if content_h == 0.0 { 1.0 } else { viewport_h / content_h };
            let handle_height = handle_pct * scrollbar_region_h;
            handle_height.max(radius * 3.0).min(scrollbar_region_h)
        };

        let scroll_pct = (if max == 0.0 { 0.0 } else { scroll / max }).max(0.0).min(1.0);

        let handle_offset = scroll_pct * (scrollbar_region_h - handle_height);

        self.nav_skip = true; // @Hack.

        if max > 0.0 && handle_height < scrollbar_region_h && let _ = elem().decl(Decl {
            id:      id_index("Scrollbar Region", id.id as u32),
            width:   fixed!(self.scale(SCROLLBAR_W)),
            // The handle is placed from last frame's viewport, so in the first frame after a
            // resize it can reach past the list; the track holds it in.
            height:  grow!(),
            clip:    ClipMode::Clip,
            padding: (self.scale(4.0), 0.0, padding.2, 0.0),
            direction: TopToBottom,
            align: TopLeft,
            ..Decl
        }) {
            let button_id = ui::id("Scrollbar Handle");
            let colour = (0x60, 0x60, 0x60, 0);
            let (activated, mut colour, _) = self.button_ex(true, colour, button_id, true, CursorIcon::Default);
            colour.3 = colour.2;

            if self.mouse_pressed_id == button_id {
                let mut scroll_container_state = data.scroll_containers.entry(id.id).or_insert(Default::default());

                let delta_viewport_px  = self.input().mouse_delta().1 as f32;
                let delta_viewport_pct = delta_viewport_px / (scrollbar_region_h - handle_height);

                let content_scrollable_h = max;

                let delta_content_pct = delta_viewport_pct;
                let delta_content_px  = delta_content_pct * content_scrollable_h;

                scroll_container_state.scroll += delta_content_px;
            }

            let _ = elem().decl(Decl {                                                                            height: fixed!(handle_offset), ..Decl });
            let _ = elem().decl(Decl { id: button_id, colour, radius: radius.dup4(), width: fixed!(radius * 2.0), height: fixed!(handle_height), ..Decl });
        } else {
            // As wide as the scroll bar, so a list that comes to need one does not shift.
            let _ = elem().decl(Decl { width: fixed!(self.scale(SCROLLBAR_W)), ..Decl });
        }

        self.nav_skip = false; // @Hack.
        elem_end();
    }

    pub fn openable(&mut self, data: &mut UiData, id: Id, activated: bool, open_by_default: bool) -> bool {
        let mut openable_state = &mut data.openables.entry(id.id).or_insert(OpenableState { open: open_by_default });
        if activated {
            openable_state.open = !openable_state.open;
        }

        openable_state.open
    }
}

pub trait     Dup2: Copy { fn dup2(self) -> (Self, Self); }
impl<T: Copy> Dup2 for T { fn dup2(self) -> (Self, Self) { (self, self) } }
pub trait     Dup3: Copy { fn dup3(self) -> (Self, Self, Self); }
impl<T: Copy> Dup3 for T { fn dup3(self) -> (Self, Self, Self) { (self, self, self) } }
pub trait     Dup4: Copy { fn dup4(self) -> (Self, Self, Self, Self); }
impl<T: Copy> Dup4 for T { fn dup4(self) -> (Self, Self, Self, Self) { (self, self, self, self) } }

// Implementation of `tuple.mul(scalar)`. Helper "AsF32" trait to get it working.
// This would literally be a two-liner, if Rust generics had C++-style SFINAE.
pub trait AsF32         { #[inline(always)] fn to_f32(self) -> f32;                #[inline(always)] fn from_f32(x: f32) -> Self; }
impl      AsF32 for u8  { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for u16 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for u32 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for u64 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for i8  { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for i16 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for i32 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for i64 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for f32 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }
impl      AsF32 for f64 { #[inline(always)] fn to_f32(self) -> f32 { self as f32 } #[inline(always)] fn from_f32(x: f32) -> Self { x as Self } }

pub trait                            Mul                  { #[inline(always)] fn mul(self, f: f32) -> Self; }
impl<T: AsF32>                       Mul for T            { #[inline(always)] fn mul(self, f: f32) -> Self { T::from_f32(self.to_f32() * f) } }
impl<A: Mul, B: Mul>                 Mul for (A, B)       { #[inline(always)] fn mul(self, f: f32) -> Self { (self.0.mul(f), self.1.mul(f)) } }
impl<A: Mul, B: Mul, C: Mul>         Mul for (A, B, C)    { #[inline(always)] fn mul(self, f: f32) -> Self { (self.0.mul(f), self.1.mul(f), self.2.mul(f)) } }
impl<A: Mul, B: Mul, C: Mul, D: Mul> Mul for (A, B, C, D) { #[inline(always)] fn mul(self, f: f32) -> Self { (self.0.mul(f), self.1.mul(f), self.2.mul(f), self.3.mul(f)) } }

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextboxState {
    pub text_buf: Vec<char>,
    pub lines: usize,
    pub text_start: usize,
    pub selection: (usize, usize),
    pub bbox: (isize, isize, isize, isize),
    pub h: f32,
    pub font: FontKind,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScrollContainerState {
    pub scroll: f32,
    pub content_height: f32,
    pub viewport_height: f32,
    pub scroll_x: f32,
    pub content_width: f32,
    pub viewport_width: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OpenableState {
    pub open: bool,
}

fn display_str_with_edge_bytes(chunks: &[u64; 4], edge_bytes: usize) -> String {
    let mut bytes = {
        let mut out = [0u8; 32];
        let mut i = 0;
        for &chunk in chunks {
            let le = chunk.to_le_bytes(); // linear memory bytes for a LE u64
            out[i..i + 8].copy_from_slice(&le);
            i += 8;
        }
        out
    };

    let mut str = String::new();
    bytes.reverse();

    let edge = edge_bytes.min(bytes.len() / 2).max(1);
    for b in &bytes[0..edge] {
        str.push_str(&format!("{:02x}", b));
    }
    str.push_str("..");
    for b in &bytes[bytes.len() - edge..] {
        str.push_str(&format!("{:02x}", b));
    }

    str
}

fn display_str(chunks: &[u64; 4]) -> String {
    display_str_with_edge_bytes(chunks, 4)
}

/// Bond-row amount, in the same cTAZ text as the section totals.
///
/// The fraction is zero-padded (`str_from_ctaz`). Printing `part` without that
/// padding shifts the decimal: 0.01 cTAZ reads `0.100 cTAZ`.
fn format_stake_amount(stake_amount: u64) -> String {
    format!("{} cTAZ", str_from_ctaz(stake_amount))
}

fn chunkify(bytes: &[u8; 32]) -> [u64; 4] {
    let mut chunks = [0u64; 4];
    for i in 0..4 {
        let start = i * 8;
        let end = start + 8;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[start..end]);
        chunks[i] = u64::from_le_bytes(buf);
    }

    chunks
}

/// Words longer than this in a memo (addresses, hashes) are drawn on their own, broken between characters.
const MEMO_LONG_TOKEN_CHARS: usize = 32;

/// `text` split into runs to draw one after another: ordinary words, joined by their spaces and word-wrapped, and
/// each word longer than `max` on its own, wrapped between characters. Nothing is added to the text, so an address
/// in a memo is shown exactly as sent.
fn memo_text_runs(text: &str, max: usize) -> Vec<(String, Wrap)> {
    let mut runs = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    for word in text.split(' ') {
        if word.chars().count() > max {
            if !words.is_empty() { runs.push((words.join(" "), Wrap::Words)); words.clear(); }
            runs.push((word.to_owned(), Wrap::Chars));
        } else {
            words.push(word);
        }
    }
    if !words.is_empty() { runs.push((words.join(" "), Wrap::Words)); }
    runs
}

/// An element's size in the last frame's layout, if it was laid out.
fn element_size(id: Id) -> Option<(f32, f32)> {
    let e = unsafe { clay::Clay_GetElementData(id.clay().id) };
    e.found.then(|| (e.boundingBox.width, e.boundingBox.height))
}

/// The colour a memo diagram draws a run of bytes in, and what its legend calls it. Encrypted bytes, as everyone
/// but the recipient sees them, are noise.
fn byte_style(run: &wallet::ByteRun, everyone: bool) -> ((u8, u8, u8, u8), &'static str) {
    use wallet::ByteRole::*;
    if everyone && run.encrypted {
        return (NOISE_BYTES, "encrypted, looks random");
    }
    match run.role {
        MemoText => (MEMO_TEXT, "memo text"),
        Header => (MEMO_FRAME, "length"),
        Marker => (MEMO_FRAME, "marker"),
        Salt => (MEMO_FRAME, "salt"),
        Tweak => (MEMO_FRAME, "epk tweak"),
        Unused => (MEMO_UNUSED, "unused memo room"),
        Filler => (MEMO_FILLER, "filler"),
        KeyAgreement => (KEY_AGREEMENT, "key agreement"),
        Note | Tag => (NOTE_BYTES, "note"),
        Spare | OutCiphertext => (SPARE_BYTES, "unreadable ciphertext"),
        Ids => (ACTION_IDS, "nullifier, commitments"),
        Proof => (PROOF_BYTES, "proof and signature"),
    }
}

/// What a run of bytes is, exactly, as a column's tooltip lists it.
fn run_name(run: &wallet::ByteRun, everyone: bool) -> &'static str {
    use wallet::ByteRole::*;
    if everyone && run.encrypted { return "random"; }
    match run.role {
        MemoText => "memo text",
        Header => "memo length",
        Marker => "MEMO marker",
        Salt => "salt",
        Tweak => "epk tweak byte",
        Unused => "unused memo room",
        Filler => "filler",
        KeyAgreement => "key agreement (epk)",
        Note => "note value and seed",
        Tag => "note tag",
        Spare => "unreadable ciphertext",
        OutCiphertext => "out ciphertext",
        Ids => "nullifier and commitments",
        Proof => "proof share and signature",
    }
}

/// What a memo diagram calls an action of its transaction.
fn action_role_name(role: wallet::ActionRole) -> &'static str {
    match role {
        wallet::ActionRole::Payment => "payment",
        wallet::ActionRole::Change => "change",
        wallet::ActionRole::Memo(_) => "memo",
        wallet::ActionRole::Filler => "filler",
        wallet::ActionRole::SpendOnly => "spend",
        wallet::ActionRole::Other => "other",
    }
}

/// The bytes of an action in `role` that hold its memo: a magic memo's data and framing, a normal memo's field.
fn memo_bytes(role: wallet::ActionRole, runs: &[wallet::ByteRun], kind: wallet::MemoKind) -> usize {
    use wallet::ByteRole::*;
    let holds = |run: &&wallet::ByteRun| match (role, kind) {
        (wallet::ActionRole::Memo(_), _) => matches!(run.role, MemoText | Header | Marker | Salt | Tweak | Unused),
        (wallet::ActionRole::Payment, wallet::MemoKind::Normal) => matches!(run.role, MemoText | Unused),
        _ => false,
    };
    runs.iter().filter(holds).map(|run| run.len).sum()
}

/// The runs of consecutive actions of one role, with their first action and count.
fn memo_role_groups(layout: &wallet::TxLayout) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < layout.actions.len() {
        let name = action_role_name(layout.actions[i]);
        let k = layout.actions[i..].iter().take_while(|&&role| action_role_name(role) == name).count();
        groups.push((i, k));
        i += k;
    }
    groups
}

/// One strip of a memo diagram: a column for each of the transaction's actions, each the same number of bytes tall,
/// split into the runs of bytes it holds, in the order the transaction (or, with `compact`, a compact block) holds
/// them. `everyone` draws it as everyone but the memo's recipient sees it.
fn draw_memo_strip(ui: &mut Context, data: &mut UiData, layout: &wallet::TxLayout, compact: bool, everyone: bool, label: &str, h: f32) -> Id {
    let strip_id = id(label);
    if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), align: Left, width: grow!(), height: fixed!(h), ..Decl }) {
        if let _ = elem().decl(Decl { width: fixed!(ui.scale(MEMO_LENS_W)), height: grow!(), align: Left, ..Decl }) {
            ui.text(label, TextDecl { h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.6), wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
        }
        let n = layout.actions.len() as f32;
        if let _ = elem().decl(Decl { id: strip_id, direction: LeftToRight, width: grow!(), height: grow!(), ..Decl }) {
          for (first, k) in memo_role_groups(layout) {
           if let _ = elem().decl(Decl { direction: LeftToRight, width: Sizing::Percent(k as f32 / n), height: grow!(), ..Decl }) {
            for (i, &role) in layout.actions.iter().enumerate().skip(first).take(k) {
                let runs = layout.runs(i, compact);
                let total: usize = runs.iter().map(|run| run.len).sum();
                let column_id = id_index(label, i as u32);
                // Each column keeps its gap on its right, so every column is the same width.
                if let _ = elem().decl(Decl { id: column_id, direction: TopToBottom, padding: (0.0, ui.scale(MEMO_COLUMN_GAP), 0.0, 0.0), width: grow!(), height: grow!(), ..Decl }) {
                    for run in &runs {
                        let (colour, _) = byte_style(run, everyone);
                        let _ = elem().decl(Decl { colour, width: grow!(), height: Sizing::Percent(run.len as f32 / total as f32), ..Decl });
                    }
                }
                if ui.hovered(column_id) {
                    let mut tip = format!("Action {}: {}", i + 1, action_role_name(role));
                    if let wallet::ActionRole::Memo(k) = role {
                        tip += &format!(", {} of {}", k + 1, layout.memo_actions_n());
                    }
                    // Runs next to each other that read the same, as random bytes do, are one line.
                    let mut lines: Vec<(&str, usize)> = Vec::new();
                    for run in &runs {
                        let name = run_name(run, everyone);
                        match lines.last_mut() {
                            Some((last, len)) if *last == name => *len += run.len,
                            _ => lines.push((name, run.len)),
                        }
                    }
                    for (name, len) in lines {
                        tip += &format!("\n  {name}: {len} B");
                    }
                    let carried = memo_bytes(role, &runs, layout.kind);
                    if carried > 0 {
                        tip += &format!("\n{carried} of its {total} bytes hold the memo.");
                    }
                    set_tooltip_text!(data, "{}", tip);
                }
            }
           }
          }
        }
    }
    strip_id
}

/// A memo's layout in its transaction: a strip as its recipient reads it, and one as everyone else sees it (a public
/// memo's are the same, so it has one), the actions' roles under them, what the transaction costs, and a legend. The
/// "Compact tx view" switch shows only what compact blocks carry of each action, where a magic memo's bytes are.
fn draw_memo_diagram(ui: &mut Context, data: &mut UiData, layout: &wallet::TxLayout, strip_h: f32) {
    let inset = ui.scale(8.0);
    if let _ = elem().decl(Decl { direction: TopToBottom, child_gap: ui.scale(6.0), padding: (inset, inset, 0.0, 0.0), width: grow!(), height: fit!(), ..Decl }) {
        draw_memo_diagram_body(ui, data, layout, strip_h);
    }
}

fn draw_memo_diagram_body(ui: &mut Context, data: &mut UiData, layout: &wallet::TxLayout, strip_h: f32) {
    let note_col = WHITE.mul(0.75);
    let small = ui.scale(TEXT_SMALL);
    let compact = data.memo_compact_view;
    let memo_n = layout.memo_actions_n();

    // What the memo is and where it is, beside the switch that changes how much of each action is drawn.
    if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), align: Left, width: grow!(), height: fit!(), ..Decl }) {
        let title = match layout.kind {
            wallet::MemoKind::Normal => "Normal memo",
            wallet::MemoKind::MagicPublic => "Magic memo",
            wallet::MemoKind::MagicEncrypted => "Encrypted magic memo",
        };
        if let _ = elem().decl(Decl { width: grow!(), height: fit!(), align: Left, ..Decl }) {
            ui.text(title, TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
        }
        ui.checkbox_pill(id("Compact tx view"), &mut data.memo_compact_view, "Compact tx view", fit!());
    }
    let size = match layout.kind {
        wallet::MemoKind::Normal => format!("{} bytes", layout.memo_len),
        _ => format!("{} bytes in {} action{}", layout.memo_len, memo_n, if memo_n == 1 { "" } else { "s" }),
    };
    let summary = match (layout.kind, compact) {
        (wallet::MemoKind::Normal, true) => "Compact blocks leave a normal memo out: a light wallet downloads the full transaction to read it.",
        (wallet::MemoKind::Normal, false) => "It is encrypted in the payment's note, after the part compact blocks carry.",
        (wallet::MemoKind::MagicPublic, _) => "Anyone reads it from compact blocks, which carry the bright bytes below.",
        (wallet::MemoKind::MagicEncrypted, _) => "Only the recipient reads it, from compact blocks; to everyone else its bytes are random.",
    };
    ui.text(frame_strf!(data, "{}. {}", size, summary), TextDecl { h: small, colour: note_col, wrap: Wrap::Words, align: AlignX::Left, ..TextDecl });

    let strip_id = if layout.kind == wallet::MemoKind::MagicPublic {
        draw_memo_strip(ui, data, layout, compact, true, "Everyone", strip_h)
    } else {
        draw_memo_strip(ui, data, layout, compact, false, "Recipient", strip_h);
        draw_memo_strip(ui, data, layout, compact, true, "Everyone else", strip_h)
    };

    // The actions' roles, under the columns they name: a line over each run of one role, in the same shares of the
    // width as the strip's, named where the name fits (judged from the strip's last width; the boxes do not wait).
    let strip_w = element_size(strip_id).map_or(0.0, |(w, _)| w);
    let n = layout.actions.len() as f32;
    if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), width: grow!(), height: fit!(), ..Decl }) {
        let _ = elem().decl(Decl { width: fixed!(ui.scale(MEMO_LENS_W)), ..Decl });
        if let _ = elem().decl(Decl { direction: LeftToRight, width: grow!(), height: fit!(), ..Decl }) {
            for (first, k) in memo_role_groups(layout) {
                let name = action_role_name(layout.actions[first]);
                if let _ = elem().decl(Decl { direction: TopToBottom, child_gap: ui.scale(2.0), padding: (0.0, ui.scale(MEMO_COLUMN_GAP), 0.0, 0.0), width: Sizing::Percent(k as f32 / n), height: fit!(), ..Decl }) {
                    let _ = elem().decl(Decl { colour: MEMO_GROUP_LINE, width: grow!(), height: fixed!(ui.scale(1.0)), ..Decl });
                    let label = if k > 1 { format!("{name} ×{k}") } else { name.to_string() };
                    if ui.draw().measure_text_line(Normal, small, &label) <= strip_w * k as f32 / n - ui.scale(MEMO_COLUMN_GAP) {
                        ui.text(frame_strf!(data, "{}", label), TextDecl { h: small, colour: note_col, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                    }
                }
            }
        }
    }

    // What the transaction costs, and what can't be sent.
    let warn = GOLD;
    let size = if layout.whole_tx {
        let actions_n = layout.actions.len();
        format!("{} action{} · about {:.1} KB of a 100 KB block · {} B in compact blocks",
            actions_n, if actions_n == 1 { "" } else { "s" }, layout.tx_bytes() as f32 / 1000.0, layout.compact_bytes())
    } else {
        "The rest of its transaction is not shown.".to_string()
    };
    let fee = layout.fee_zats.map_or(String::new(), |fee| format!(" · fee {} cTAZ", str_from_ctaz(fee)));
    ui.text(frame_strf!(data, "{}{}", size, fee), TextDecl { h: small, colour: note_col, wrap: Wrap::Words, align: AlignX::Left, ..TextDecl });
    if layout.planned && layout.kind != wallet::MemoKind::Normal {
        ui.text("Sending shuffles the actions, keeping the memo's together.", TextDecl { h: small, colour: note_col, wrap: Wrap::Words, align: AlignX::Left, ..TextDecl });
    }
    if let Some(why) = &layout.unplaceable {
        ui.text(frame_strf!(data, "{}", why), TextDecl { h: small, colour: warn, wrap: Wrap::Words, align: AlignX::Left, ..TextDecl });
    }
    if layout.planned && !layout.fits_block() {
        ui.text(frame_strf!(data, "Too big to send: a transaction must fit in a 100 KB block, so it can have at most {} actions.", wallet::MAX_TX_ACTIONS), TextDecl { h: small, colour: warn, wrap: Wrap::Words, align: AlignX::Left, ..TextDecl });
    }

    // Legend: each colour the strips use, named by what it holds, two to a row so the names line up.
    let mut legend: Vec<((u8, u8, u8, u8), Vec<&'static str>)> = Vec::new();
    let lenses: &[bool] = if layout.kind == wallet::MemoKind::MagicPublic { &[true] } else { &[false, true] };
    for &everyone in lenses {
        for i in 0..layout.actions.len() {
            for run in layout.runs(i, compact) {
                let (colour, name) = byte_style(&run, everyone);
                match legend.iter_mut().find(|(c, _)| *c == colour) {
                    Some((_, names)) => if !names.contains(&name) { names.push(name); },
                    None => legend.push((colour, vec![name])),
                }
            }
        }
    }
    for pair in legend.chunks(2) {
        if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), align: Left, width: grow!(), height: fit!(), ..Decl }) {
            for (colour, names) in pair {
                if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(6.0), align: Left, width: percent!(0.5), height: fit!(), ..Decl }) {
                    let _ = elem().decl(Decl { colour: *colour, radius: ui.scale(2.0).dup4(), width: fixed!(ui.scale(10.0)), height: fixed!(ui.scale(10.0)), ..Decl });
                    ui.text(frame_strf!(data, "{}", names.join(", ")), TextDecl { h: small, colour: note_col, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                }
            }
        }
    }
}

fn modal_action_button(
    ui: &mut Context,
    padding: (f32, f32, f32, f32),
    child_gap: f32,
    label: &str,
    act_on_press: bool,
    enabled: bool,
) -> bool {
    let id = id(label);
    let (clicked, colour, text_colour) = ui.button_ex(act_on_press, BUTTON_GREY, id, enabled, CursorIcon::Default);
    if let _ = elem().decl(Decl {
        id,
        child_gap,
        align: Center,
        direction: TopToBottom,
        width: fit!(),
        height: fit!(),
        ..Decl
    }) {
        let radius = ui.scale(24.0);
        if let _ = elem().decl(Decl {
            colour,
            padding,
            child_gap,
            radius: radius.dup4(),
            align: Center,
            width: fit!(ui.scale(192.0)),
            height: fit!(radius * 2.0),
            ..Decl
        }) {
            let h = ui.scale(TEXT_BODY);
            ui.text(label, TextDecl { h, colour: text_colour, align: AlignX::Center, ..TextDecl });
        }
    }
    clicked
}

fn modal_clickable_icon(
    ui: &mut Context,
    child_gap: f32,
    id: Id,
    icon: &str,
    icon_hovered: &str,
    enabled: bool,
) -> bool {
    let cursor = if enabled { CursorIcon::Pointer } else { CursorIcon::Default };
    let (clicked, colour, _) = ui.button_ex(true, (0xcc, 0xcc, 0xcc, 0xff), id, enabled, cursor);
    let icon = if ui.hovered(id) { icon_hovered } else { icon };
    if let _ = elem().decl(Decl {
        id,
        child_gap,
        align: Center,
        direction: TopToBottom,
        width: fixed!(ui.scale(BUTTON_H)),
        height: fixed!(ui.scale(BUTTON_H)),
        ..Decl
    }) {
        ui.text(icon, TextDecl { font: Icons, colour, h: ui.scale(TEXT_HEADING), align: AlignX::Center, ..TextDecl });
    }
    clicked
}

fn scroll_container_begin(
    ui: &mut Context,
    data: &mut UiData,
    padding: (f32, f32, f32, f32),
    top_pad: f32,
    id: Id,
    clip: ClipMode,
    scroll: f32,
    content_h: f32,
    viewport_h: f32,
    max: f32,
) {
    ui.scroll_container_bgn(data, padding, top_pad, id, clip, scroll, content_h, viewport_h, max);
}

fn scroll_container_finish(
    ui: &mut Context,
    data: &mut UiData,
    padding: (f32, f32, f32, f32),
    id: Id,
    clip: ClipMode,
    scroll: f32,
    content_h: f32,
    viewport_h: f32,
    max: f32,
) {
    ui.scroll_container_end(data, padding, id, clip, scroll, content_h, viewport_h, max);
}


fn colour_from_hash(hash: &[u8; 32], is_online:bool) -> (u8, u8, u8, u8) {
    // let (mut h, mut s, mut v) = (0u8, 0u8, 0u8);
    // for i in 0..32 {
    //     h = ((h ^ hash[i]) as u32).wrapping_mul(hash[i] as u32).wrapping_mul(17*i as u32).wrapping_mul(402653189) as u8;
    //     s = ((s ^ hash[i]) as u32).wrapping_mul(hash[i] as u32).wrapping_mul(37*i as u32).wrapping_mul(805306457) as u8;
    //     v = ((v ^ hash[i]) as u32).wrapping_mul(hash[i] as u32).wrapping_mul(77*i as u32).wrapping_mul(1610612741) as u8;
    // }

    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(hash);
    let val = hasher.finish();

    let h = (val) as u8;
    let mut s = 50;
    let mut v = 60;
    if is_online {
        s = 130;
        v = 170;
    }
    // TODO(Giovanni): flashing effect

    (h, s, v, 0xff).rgba()
}

fn roster_member_identity(member: &WalletRosterMember) -> (&'static str, String, String, String) {
    if let Some(address) = member.finalizer_address.filter(|address| address.pub_key == member.pub_key && address.verify()) {
        let full = address.encode();
        let prefix = "zfinv1";
        let unique = &full["zfinv1".len()..];
        let label = format!("{}..{}", &unique[..10], &unique[unique.len() - 10..]);
        let tooltip = format!("Finalizer address {full}");
        (prefix, label, full, tooltip)
    } else {
        let pk = member.pub_key.to_string();
        let label = format!("Unknown (raw pk: {pk})");
        let tooltip = format!("Finalizer address unknown (raw pk: {pk})");
        ("", label, pk, tooltip)
    }
}

fn finalizer_identity(pub_key: PubKeyID, address: Option<wallet::bft::FinalizerAddress>) -> (&'static str, String, String, String) {
    roster_member_identity(&WalletRosterMember {
        pub_key,
        voting_power: 0,
        txids: Vec::new(),
        finalizer_address: address,
    })
}

/// The roster row as one string: `zfinv1` plus the truncated unique part, or the unknown label.
fn finalizer_identity_inline(pub_key: &PubKeyID, address: Option<wallet::bft::FinalizerAddress>) -> String {
    let (prefix, label, _, _) = finalizer_identity(*pub_key, address);
    if prefix.is_empty() { label } else { format!("{prefix}{label}") }
}

fn shown_finalizer(
    addresses: &HashMap<PubKeyID, wallet::bft::FinalizerAddress>,
    pk: &PubKeyID,
    address: Option<wallet::bft::FinalizerAddress>,
) -> String {
    finalizer_identity_inline(pk, address.or_else(|| addresses.get(pk).copied()))
}

fn remember_finalizer_address(map: &mut HashMap<PubKeyID, wallet::bft::FinalizerAddress>, address: Option<wallet::bft::FinalizerAddress>) {
    let Some(address) = address else { return };
    if map.contains_key(&address.pub_key) { return; }
    if address.verify() {
        map.insert(address.pub_key, address);
    }
}

/// Small `zfinv1` prefix plus the truncated unique part, matching the roster row.
fn ui_roster_identity_text(ui: &Context, data: &mut UiData, prefix: &str, label: &str, colour: (u8, u8, u8, u8), label_h: f32) {
    if !prefix.is_empty() {
        ui.text(frame_strf!(data, "{}", prefix), TextDecl { font: Mono, colour, h: ui.scale(TEXT_SMALL), wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
    }
    ui.text(frame_strf!(data, "{}", label), TextDecl { font: Mono, colour, h: label_h, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
}

fn get_finalizer_status(bft_status: &wallet::TFLRecencyStatus, pub_key: PubKeyID) -> Option<&FinalizerRecencyStatus> {
    bft_status.finalizer_statuses.iter().find(|(pk,_)| *pk == pub_key).map(|st| &st.1)
}

fn finalizer_is_online_ex(f: &FinalizerRecencyStatus, bft_status: &wallet::TFLRecencyStatus, filters: &FinalizerFilters) -> bool {
    let mut ok: bool = true;
    if filters.filter_height {
        ok &= f.no_yes_votes_in_my_height[0][0]
            + f.no_yes_votes_in_my_height[0][1]
            + f.no_yes_votes_in_my_height[1][0]
            + f.no_yes_votes_in_my_height[1][1] > 0;
    }

    if filters.filter_seconds_since_connected != 0 {
        let Some(last_direct_connection_utc) = f.last_direct_connection_utc else {
            return false;
        };

        if bft_status.now_utc < last_direct_connection_utc {
            println!("Saw direct connection in future: now: {}; seen: {}", bft_status.now_utc, last_direct_connection_utc);
            return false;
        }

        let secs_since_direct_connection = bft_status.now_utc - last_direct_connection_utc;
        ok &= secs_since_direct_connection <= filters.filter_seconds_since_connected as i64;
    }
    ok
}

fn finalizer_is_online(pub_key: PubKeyID, bft_status: &wallet::TFLRecencyStatus, filters: &FinalizerFilters) -> bool {
    let mut ok:bool = true;
    let Some(f) = get_finalizer_status(bft_status, pub_key) else {
        // println!("Didn't find finalizer in list: {}", pub_key);
        return false;
    };

    finalizer_is_online_ex(&f, bft_status, filters)
}


pub fn finalizer_ratio_bar(ui: &mut Context, data: &mut UiData, bft_status: &wallet::TFLRecencyStatus, finalizers: &[WalletRosterMember], total_val: u64, height:u32, seconds_since_connected:u64, filters:&FinalizerFilters, id:ui::Id, is_real_finalizers: bool) {
    let mut rem_hovered = false;
    let finalizer_pill_rad = ui.scale(8.0);
    if finalizers.len() > 0 && total_val > 0 && let _ = elem().decl(Decl {
        id,
        child_gap: ui.scale(5.0),
        align: Left,
        direction: LeftToRight,
        width: percent!(1.0),
        height: fixed!(finalizer_pill_rad * 4.0),
        ..Decl
    }) {
        let mut rem = 0; // TODO: online_rem & offline_rem (or show %mixed)
        let mut done_once = false; // need for the left pill rad
        let mut seen_voting_power = 0;
        for (i, finalizer) in finalizers.iter().enumerate() {
            seen_voting_power += finalizer.voting_power;
            let pct = finalizer.voting_power as f32 / total_val as f32;
            let is_hovered_finalizer = is_real_finalizers && data.hovered_finalizer_pk == finalizer.pub_key;

            let tail_val = total_val - seen_voting_power + finalizer.voting_power; // @Note: Assumes finalizers are sorted.
            if pct <= 0.01 && tail_val <= total_val / 50 {
                rem += finalizer.voting_power;
                rem_hovered |= is_hovered_finalizer;
                continue;
            }
            let is_online = if is_real_finalizers {
                finalizer_is_online(finalizer.pub_key, bft_status, filters)
            } else {
                i == 0
            };

            let final_decl = Decl {
                colour: if is_real_finalizers {
                    colour_from_hash(&finalizer.pub_key.0, is_online)
                } else {
                    // ALT: (0xff, 0xaf, 0x0e, 0xff)
                    [(160, 64, 128, 0xff), (5, 64, 32, 0xff)][i].rgba() // [online, offline]
                },

                radius: {
                    let l = if !done_once { finalizer_pill_rad } else { 0.0 };
                    let r = if seen_voting_power == total_val { finalizer_pill_rad } else { 0.0 };
                    (r, l, r, l) // TODO: order??
                },
                align: Center,
                height: grow!(),
                ..Decl
            };

            if let el = elem().decl(Decl {
                id: id_index("finalizer bar", i as u32),
                colour: if is_hovered_finalizer {
                    WHITE
                } else {
                    final_decl.colour
                },
                width:  Sizing::Percent(pct),
                padding: ui.scale(2.0).dup4(),
                ..final_decl
            }) {
                if is_hovered_finalizer {
                    elem_bgn();
                    decl(Decl {
                        id: id_index("finalizer bar inner", final_decl.id.id),
                        radius: (
                            0.0_f32.max(final_decl.radius.0 - ui.scale(1.0)),
                            0.0_f32.max(final_decl.radius.1 - ui.scale(1.0)),
                            0.0_f32.max(final_decl.radius.2 - ui.scale(1.0)),
                            0.0_f32.max(final_decl.radius.3 - ui.scale(1.0)),
                        ),
                        width: grow!(),
                        ..final_decl
                    });
                }

                let icon = [ICON_ATTENTION_1, ICON_WIFI][is_online as usize];
                let text_col = [WHITE.mul(0.5), WHITE][is_online as usize];

                let text_decl = TextDecl { h: ui.scale(TEXT_BODY), /*font: Mono,*/ wrap: Wrap::None, colour: text_col, align: AlignX::Left, ..TextDecl };
                let icon_decl = TextDecl { font: Icons, ..text_decl };

                if pct > 0.05 { // TODO: account for scaling
                    ui.text(icon, icon_decl);

                    if ! is_real_finalizers {
                        ui.text([" Offline ", " Online"][is_online as usize], text_decl);
                    }
                }

                if ui.hovered(el.decl.id)  {
                    if is_real_finalizers {
                        data.hovered_finalizer_pk = finalizer.pub_key;
                    }

                    let online_str = ["OFFLINE", "ONLINE"][is_online as usize];
                    if is_real_finalizers{
                        let bank = bank_balance(&data.finalizer_banks, &finalizer.pub_key);
                        let name = finalizer_identity_inline(&finalizer.pub_key, finalizer.finalizer_address);
                        set_tooltip_text!(data, "{}  {}  {} cTAZ    {:.2}%    commission bank: {} cTAZ", name, online_str, str_from_ctaz(finalizer.voting_power), 100.0*pct, str_from_ctaz(bank));
                        data.tooltip_font = Mono;
                    } else {
                        set_tooltip_text!(data, "Total: {}  {} cTAZ    {:.2}%", str_from_ctaz(finalizer.voting_power), online_str, 100.0*pct);
                    }
                    data.tooltip_wrap = Wrap::None;
                }

                if is_hovered_finalizer {
                    elem_end();
                }
            }

            done_once = true;
        }

        if rem != 0 {
            let pct = rem as f32 / total_val as f32;
            if let _ = elem() {
                let id = id_index("final bar", !0u32);
                let hovered = ui.hovered(id);

                let radius = {
                    let l = if rem == total_val { finalizer_pill_rad } else { 0.0 };
                    let r = finalizer_pill_rad;
                    (r, l, r, l) // TODO: order??
                };

                let rem_grey = (0x40, 0x40, 0x40, 0xff);
                decl(Decl {
                    id,
                    colour: if hovered || rem_hovered { WHITE } else { rem_grey },
                    radius,
                    align: Left,
                    padding: ui.scale(2.0).dup4(),
                    width:  Sizing::Percent(pct),
                    height: grow!(),
                    ..Decl
                });

                if hovered {
                    set_tooltip_text!(data, "(Other)    {} cTAZ    {:.2}%", str_from_ctaz(rem), 100.0*pct);
                }

                let _ = elem().decl(Decl {
                    id: id_index("finalizer bar inner", id.id),
                    colour: rem_grey,
                    radius: (
                        0.0_f32.max(radius.0 - ui.scale(1.0)),
                        0.0_f32.max(radius.1 - ui.scale(1.0)),
                        0.0_f32.max(radius.2 - ui.scale(1.0)),
                        0.0_f32.max(radius.3 - ui.scale(1.0)),
                    ),
                    width: grow!(),
                    height: grow!(),
                    ..Decl
                });
            }
        }
    }
}

fn edit_stake_openable(ui: &mut Context, data: &mut UiData, id: Id, activated: bool, open_by_default: bool) -> bool {
    if !data.edit_stake_openables.contains(&id.id) { data.edit_stake_openables.push(id.id); }
    ui.openable(data, id, activated, open_by_default)
}

pub fn ui_left_pane(ui: &mut Context,
                wallet_state: Arc<Mutex<WalletState>>,
                data: &mut UiData,
                viz: &mut VizState,
                child_gap: f32,
                padding: (f32, f32, f32, f32),
                radius:  (f32, f32, f32, f32),
                tab_id: &mut Id) {
    let bft_status = &viz.bft_recency_status;

    let mut tab_id_user_wallet  = Id::default();
    let mut tab_id_miner_wallet = Id::default();

    // @Hack.
    ui.nav_skip = (ui.modal != Modal::None);
    if let _ = elem().decl(Decl {
        id: id("Tab Bar"),
        child_gap,
        width: percent!(1.0),
        height: fit!(),
        align: Center,
        ..Decl
    }) {
        tab_id_user_wallet  = ui.tab((radius.0, 0.0, radius.2, radius.3), padding, tab_id, "Your Wallet");
        tab_id_miner_wallet = ui.tab(radius, padding, tab_id, "Faucet Wallet");
    }
    ui.nav_skip = false;

    let shift_held = (ui.input().key_held(KEY_LEFTSHIFT)   || ui.input().key_held(KEY_RIGHTSHIFT));
    let ctrl_held  = (ui.input().key_held(KEY_LEFTCTRL) || ui.input().key_held(KEY_RIGHTCTRL));

    // CTRL-TAB to switch between user and miner wallet.
    if ui.input().key_pressed(KEY_TAB) && ctrl_held {
        if *tab_id == tab_id_miner_wallet {
            *tab_id = tab_id_user_wallet;
        } else {
            *tab_id = tab_id_miner_wallet;
        }
    }

    let (wallet_is_init, filters) = {
        let state = wallet_state.lock().unwrap();
        (state.wallet_is_init, state.filters)
    };

    // You can't operate on the miner, so you can't open any modals. // @Todo: maybe you can open Receive?
    if *tab_id == tab_id_miner_wallet {
        ui.modal = Modal::None;
    }
    if ui.modal != Modal::Unstake && ui.modal != Modal::Retarget {
        for open_id in data.edit_stake_openables.drain(..) {
            data.openables.remove(&open_id);
        }
        data.scroll_containers.remove(&id(EDIT_STAKE_SCROLL).id);
    }
    const deemph_mul: f32 = 0.6;
    let grey: (u8, u8, u8, u8) = WHITE.mul(deemph_mul);

    let is_staking_day = viz.bc_tip_height % STAKING_PERIOD < STAKING_DAY_WINDOW;
    data.finalizer_banks = viz.finalizer_banks.clone();

    // USER STAKING POSITIONS
    // TODO: phillip audaciously deleted the accumulated bond amount field, bring that back
    // Verified zfinv1 capabilities for names in this pane. A key's address is
    // deterministic, so the first source that verifies wins: this wallet's stake
    // txs, then the BFT roster, then the PoW-tip roster.
    let mut finalizer_addresses: HashMap<PubKeyID, wallet::bft::FinalizerAddress> = HashMap::new();
    let mut staked_roster_unbonded: Vec<(wallet::bft::BondKey, u64 /* unbonded height */, u64 /* current estimated */)>;
    let mut staked_roster_bonded: Vec<(wallet::bft::BondKey, PubKeyID /* target finalizer */, u64 /* current estimated */)>;
    let mut bonded_finalizers = Vec::<WalletRosterMember>::new();
    let (mut total_bonded, mut total_unbonded) = (0, 0);
    {
        let mut address_candidates: Vec<wallet::bft::FinalizerAddress> = Vec::new();
        {
            let lock = wallet_state.lock().unwrap();
            for tx in lock.user_txs.iter().chain(lock.miner_txs.iter()) {
                if let Some(action) = tx.staking_action {
                    if let Some(address) = action.target_finalizer_address() { address_candidates.push(address); }
                    if let Some(address) = action.from_finalizer_address() { address_candidates.push(address); }
                }
            }
            for tx in lock.user_local_txs.iter().chain(lock.miner_local_txs.iter()) {
                if let Some(action) = tx.staking_action {
                    if let Some(address) = action.target_finalizer_address() { address_candidates.push(address); }
                    if let Some(address) = action.from_finalizer_address() { address_candidates.push(address); }
                }
            }
            for member in &lock.roster {
                if let Some(address) = member.finalizer_address { address_candidates.push(address); }
            }
            staked_roster_unbonded = lock.stake_positions_unbonded.iter().map(|(bond, latest_zats, unbonded_h)| (bond.pk, *unbonded_h as u64, *latest_zats)).collect();
            staked_roster_bonded = lock.stake_positions_bonded.iter().map(|(bond, finalizer, latest_zats)| (bond.pk, *finalizer, *latest_zats)).collect();
        }
        for member in &viz.bc_tip_roster {
            if let Some(address) = member.finalizer_address { address_candidates.push(address); }
        }
        for address in address_candidates {
            remember_finalizer_address(&mut finalizer_addresses, Some(address));
        }

        staked_roster_unbonded.sort_by_key(|x| (x.1, std::cmp::Reverse(x.2)));
        staked_roster_bonded.sort_by_key(|x| std::cmp::Reverse((x.1, x.2)));

        for position in &staked_roster_unbonded {
            // u64::MAX marks a value-unknown placeholder (unbond seen before its create);
            // summing it would overflow (aborts under overflow-checks)
            if position.2 != u64::MAX {
                total_unbonded += position.2;
            }
        }

        let mut prev_finalizer: Option<PubKeyID> = None;
        for i in 0..staked_roster_bonded.len() {
            let &(bond_key, finalizer, position) = &staked_roster_bonded[i];

            if Some(finalizer) == prev_finalizer {
                bonded_finalizers.last_mut().unwrap().voting_power += position;
            } else {
                prev_finalizer = Some(finalizer);
                bonded_finalizers.push(WalletRosterMember {
                    pub_key: finalizer,
                    voting_power: position,
                    txids: Vec::new(),
                    finalizer_address: finalizer_addresses.get(&finalizer).copied(),
                });
            }

            total_bonded += position;
        }
    }
    let modal_container_direction = if ui.modal == Modal::Jump { TopToBottom } else { LeftToRight };
    let modal_container_floating = if ui.modal == Modal::Jump {
        Floating::Modal
    } else {
        Floating::Parent
    };
    let modal_container_width = if ui.modal == Modal::Jump {
        fixed!(ui.draw().window_width as f32)
    } else {
        grow!()
    };
    let modal_container_height = if ui.modal == Modal::Jump {
        fixed!(ui.draw().window_height as f32)
    } else {
        grow!()
    };
    if ui.modal != Modal::None && let _elem = elem().decl(Decl {
        child_gap,
        id: id("Modal Container"),
        padding,
        radius: (radius.0, 0.0, radius.2, 0.0),
        floating: modal_container_floating,
        colour: crate::style::SHADE,
        direction: modal_container_direction,
        align: Center,
        width:  modal_container_width,
        height: modal_container_height,
        ..Decl
    }) {
        let container_id = _elem.decl.id;
        let container_hovered = ui.hovered(container_id);

        if container_hovered { ui.capture = true; }

        let mut height = grow!(ui.scale(192.0), ui.scale(384.0));
        if ui.modal == Modal::Stake || ui.modal == Modal::Send || ui.modal == Modal::Jump || ui.modal == Modal::ConvertRewards {
            height = fit!();
        }
        if ui.modal == Modal::Unstake || ui.modal == Modal::MemoLayout {
            height = percent!(0.9);
        }

        let modal_align = if ui.modal == Modal::Jump { Center } else { Top };
        let modal_floating = if ui.modal == Modal::Jump { Floating::ModalCentre } else { Floating::None };
        let modal_width = if ui.modal == Modal::Jump {
            fit!(ui.scale(520.0))
        } else {
            grow!(ui.scale(192.0)/* , ui.scale(384.0) */)
        };
        if let _elem = elem().decl(Decl {
            child_gap, radius,
            id: id("Modal Contents"),
            padding: (ui.scale(16.0), ui.scale(16.0), ui.scale(12.0), ui.scale(16.0)),
            colour: MODAL_COL,
            width:  modal_width,
            height,
            floating: modal_floating,
            align: modal_align,
            direction: TopToBottom,
            ..Decl
        }) {

            let balance = {
                let state = wallet_state.lock().unwrap();
                if *tab_id == tab_id_user_wallet { state.user_balance() } else { state.miner_balance() }
            };

            let contents_id = _elem.decl.id;
            let contents_hovered = ui.hovered(contents_id);

            if container_hovered { ui.capture = true; }

            let text_h = ui.scale(TEXT_HEADING);
            let title_bar = |ui: &mut Context, closeable, title, title_bar_id| {
                if let _ = elem().decl(Decl {
                    id: title_bar_id,
                    child_gap,
                    width:  grow!(),
                    height: fit!(),
                    align: Center,
                    direction: LeftToRight,
                    ..Decl
                }) {
                    if let _ = elem().decl(Decl { width: grow!(), align: Left, ..Decl }) {}
                    if let _ = elem().decl(Decl { width: grow!(), align: Center, ..Decl }) {
                        ui.text(title, TextDecl { h: text_h, align: AlignX::Center, ..TextDecl });
                    }
                    if let _ = elem().decl(Decl { id: id("Title Bar Right Side"), width: grow!(), align: Right, ..Decl }) && closeable {
                        let id = id("Close This Modal");

                        let (clicked, colour, _) = ui.button_ex(false, BUTTON_GREY, id, true, CursorIcon::Default);
                        if clicked || ui.input().key_pressed(KEY_ESC) {
                            ui.modal = Modal::None;
                            ui.nav_enable = false;
                        }

                        // Click background to exit -- the code could be placed farther outside but it is here so it can be gated by `closeable`
                        if ui.hovered(container_id) && !ui.hovered(contents_id) && ui.input().mouse_pressed(BTN_LEFT) {
                            ui.modal = Modal::None;
                            ui.mouse_pressed_id = id;
                        }

                        let radius = ui.scale(BUTTON_H / 2.0);

                        // Button circle
                        if let _ = elem().decl(Decl {
                            id, colour, radius: radius.dup4(), align: Center,
                            width:  fixed!(radius * 2.0),
                            height: fixed!(radius * 2.0),
                            ..Decl
                        }) {
                            let temp_letter_symbol_h = ui.scale(TEXT_BODY);
                            ui.text(ICON_CANCEL, TextDecl { font: Icons, h: temp_letter_symbol_h, align: AlignX::Center, ..TextDecl });
                        }
                    }
                }
            };

            let button_ex = |ui: &mut Context, id, label, enabled: bool| {
                let colour = {
                    let mut hsva = BUTTON_GREY.hsva();
                    hsva.2 = ((hsva.2 as f32) * 1.25).min(255.0) as u8;
                    hsva.rgba()
                };
                let (clicked, colour, text_colour) = ui.button_ex(false, colour, id, enabled, CursorIcon::Default);
                let radius = ui.scale(BUTTON_H / 2.0);
                if let _ = elem().decl(Decl {
                    id,
                    colour,
                    radius: radius.dup4(),
                    padding: (ui.scale(12.0), ui.scale(12.0), 0.0, 0.0),
                    align: Align::Center,
                    direction: TopToBottom,
                    width:  grow!(ui.scale(96.0)),
                    height: fixed!(radius * 2.0),
                    ..Decl
                }) {
                    let h = ui.scale(TEXT_BODY);
                    ui.text(label, TextDecl { h, colour: text_colour, align: AlignX::Center, ..TextDecl });
                }

                clicked
            };
            let button = |ui: &mut Context, label, enabled: bool| {
                let id = id(label);
                button_ex(ui, id, label, enabled)
            };

            match ui.modal {
                Modal::None => {}
                Modal::Jump => {
                    title_bar(ui, true, "Jump To Height", id("Jump To Height Title Bar"));

                    if let _ = elem().decl(Decl {
                        child_gap,
                        width: grow!(),
                        height: fit!(),
                        align: Center,
                        direction: TopToBottom,
                        ..Decl
                    }) {
                        if let _ = elem().decl(Decl {
                            direction: LeftToRight,
                            child_gap: ui.scale(8.0),
                            width: fit!(),
                            height: fit!(),
                            align: Center,
                            ..Decl
                        }) {
                            let pow_id = id("Jump To Pow");
                            let (pow_clicked, pow_col, pow_txt) = ui.button_ex(true, BUTTON_GREY.mul(if !data.jump_target_pos { 1.0 } else { 0.8 }), pow_id, true, CursorIcon::Pointer);
                            if let _ = elem().decl(Decl {
                                id: pow_id,
                                colour: pow_col,
                                radius: ui.scale(14.0).dup4(),
                                padding: (ui.scale(8.0), ui.scale(14.0), ui.scale(8.0), ui.scale(14.0)),
                                width: fit!(),
                                height: fit!(),
                                ..Decl
                            }) {
                                ui.text("PoW", TextDecl { h: ui.scale(TEXT_BODY), colour: pow_txt, align: AlignX::Center, ..TextDecl });
                            }

                            let pos_id = id("Jump To Pos");
                            let (pos_clicked, pos_col, pos_txt) = ui.button_ex(true, BUTTON_GREY.mul(if data.jump_target_pos { 1.0 } else { 0.8 }), pos_id, true, CursorIcon::Pointer);
                            if let _ = elem().decl(Decl {
                                id: pos_id,
                                colour: pos_col,
                                radius: ui.scale(14.0).dup4(),
                                padding: (ui.scale(8.0), ui.scale(14.0), ui.scale(8.0), ui.scale(14.0)),
                                width: fit!(),
                                height: fit!(),
                                ..Decl
                            }) {
                                ui.text("PoS", TextDecl { h: ui.scale(TEXT_BODY), colour: pos_txt, align: AlignX::Center, ..TextDecl });
                            }

                            if pow_clicked {
                                data.jump_target_pos = false;
                            }
                            if pos_clicked {
                                data.jump_target_pos = true;
                            }
                            if pow_clicked || pos_clicked {
                                ui.focus_request = Some(JUMP_INPUT);
                            }
                        }

                        let jump_input_id = id(JUMP_INPUT);
                        let jump_text = ui.textbox(
                            data,
                            jump_input_id,
                            if data.jump_target_pos { "Enter PoS height..." } else { "Enter PoW height..." },
                            TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                        );

                        let can_jump = jump_text.trim().len() > 0;
                        if button_ex(ui, id("Jump To Selected Height"), "Jump", can_jump) || (ui.input().key_pressed(KEY_ENTER) && ui.nav_id == jump_input_id.id) {
                            if let Ok(h) = jump_text.trim().parse::<u64>() {
                                if data.jump_target_pos {
                                    viz.request_pos_height(h);
                                } else {
                                    viz.goto_pow_height(h);
                                }
                                ui.modal = Modal::None;
                            }
                        }
                    }
                }

                Modal::Send => {
                    title_bar(ui, true, "Send",    id("Send Title Bar"));

                    // Where the window is too short for the dialog, as with a memo's preview at minspec, it scrolls.
                    let (scroll_id, clip, scroll, content_h, viewport_h, max) = ui.scroll_container(data, id("Send Scroll Container"), 48.0);
                    let scroll = *scroll;
                    elem_bgn();
                    decl(Decl { id: id_index("Outer Container", scroll_id.id), direction: LeftToRight, align: TopLeft, width: grow!(), height: grow!(), ..Decl });
                    elem_bgn();
                    decl(Decl {
                        child_gap, radius,
                        id: scroll_id,
                        colour: MODAL_COL,
                        // Text that wraps to the width keeps clear of the sides.
                        padding: (ui.scale(4.0), ui.scale(4.0), 0.0, 0.0),
                        width:  grow!(),
                        height: grow!(),
                        clip,
                        align: Center,
                        direction: TopToBottom,
                        ..Decl
                    });
                    {
                        // spacer
                        if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(4.0)), ..Default::default() }) {}

                        if true {
                            if data.send_address.is_empty() {
                                ui.text("No address pasted", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.6), align: AlignX::Center, ..TextDecl });
                            } else {
                                ui.text(frame_strf!(data, "{}", abbreviate_ends(&data.send_address, 8)), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                            }
                            if button(ui, "Paste Address", true) {
                                if let Some(text) = ui.input().get_from_clipboard() {
                                    data.send_address = pasted_address(&text);
                                }
                            }

                        } else {
                            // New version: TODO: finish
                            let send_address_id = id("Send Address Textbox");
                            if data.send_address.len() != 0 {
                                let send_address_buf: Vec<char> = data.send_address.chars().collect();
                                let textbox_state = data.textboxes.entry(send_address_id.id).or_default();
                                if textbox_state.text_buf != send_address_buf {
                                    textbox_state.text_buf = send_address_buf;
                                    let len = textbox_state.text_buf.len();
                                    textbox_state.selection.0 = textbox_state.selection.0.min(len);
                                    textbox_state.selection.1 = textbox_state.selection.1.min(len);
                                }
                            }
                            if let _ = elem().decl(Decl {
                                width: grow!(),
                                height: fit!(),
                                ..Decl
                            }) {
                                data.send_address = ui.textbox(
                                    data,
                                    send_address_id,
                                    "Enter recipient address...",
                                    TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                                ).trim().to_string();
                            }
                            if button(ui, "Paste Address", true) {
                                if let Some(text) = ui.input().get_from_clipboard() {
                                    data.send_address = pasted_address(&text);
                                    let send_address_buf: Vec<char> = data.send_address.chars().collect();
                                    let textbox_state = data.textboxes.entry(send_address_id.id).or_default();
                                    textbox_state.text_buf = send_address_buf;
                                    let len = textbox_state.text_buf.len();
                                    textbox_state.selection.0 = len;
                                    textbox_state.selection.1 = len;
                                }
                            }
                        }

                        if data.send_address != data.send_address_checked {
                            data.send_address_checked = data.send_address.clone();
                            match wallet::decode_send_address(&data.send_address) {
                                Ok(ua) => {
                                    data.send_address_ua = Some(ua);
                                    data.send_address_err.clear();
                                }
                                Err(err) => {
                                    data.send_address_ua = None;
                                    data.send_address_err = err;
                                }
                            }
                        }
                        if !data.send_address.is_empty() && !data.send_address_err.is_empty() {
                            ui.text(frame_strf!(data, "{}", data.send_address_err), TextDecl { h: ui.scale(TEXT_BODY), colour: (0xff, 0xaf, 0x0e, 0xff), align: AlignX::Center, ..TextDecl });
                        }

                        // A memo, sent with the payment or alone, and how it rides in the transaction.
                        let mut memo_box = Id::default();
                        if let _ = elem().decl(Decl { width: grow!(), height: fit!(), ..Decl }) {
                            memo_box = id("Send Memo Textbox");
                            data.send_memo = ui.textbox_inner(
                                data,
                                memo_box,
                                "Memo (optional)...",
                                TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                                MEMO_LINES,
                            );
                        }
                        if !data.send_memo.is_empty() {
                            if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), align: Center, width: grow!(), height: fit!(), ..Decl }) {
                                let kinds = [
                                    (wallet::MemoKind::Normal,         "Normal"),
                                    (wallet::MemoKind::MagicPublic,    "Magic, public"),
                                    (wallet::MemoKind::MagicEncrypted, "Magic, encrypted"),
                                ];
                                for (i, (kind, label)) in kinds.into_iter().enumerate() {
                                    let kind_id = id_index("Send Memo Kind", i as u32);
                                    let chosen = data.send_memo_kind == kind;
                                    let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY.mul(if chosen { 1.0 } else { 0.8 }), kind_id, true, CursorIcon::Pointer);
                                    if let _ = elem().decl(Decl {
                                        id: kind_id, colour,
                                        radius: ui.scale(14.0).dup4(),
                                        padding: (ui.scale(8.0), ui.scale(12.0), ui.scale(8.0), ui.scale(12.0)),
                                        align: Center,
                                        width: grow!(),
                                        height: fit!(),
                                        ..Decl
                                    }) {
                                        ui.text(label, TextDecl { h: ui.scale(TEXT_BODY), colour: text_colour, wrap: Wrap::None, align: AlignX::Center, ..TextDecl });
                                    }
                                    if clicked { data.send_memo_kind = kind; }
                                }
                            }
                            let magic = data.send_memo_kind != wallet::MemoKind::Normal;
                            let pad_id = id("Send Memo Pad");
                            ui.checkbox_pill_ex(pad_id, &mut data.send_memo_pad, "Pad to a power of 2 actions", fit!(), magic);
                            if !magic && ui.hovered_raw(pad_id) {
                                set_tooltip_text!(data, "Only a magic memo's transaction takes filler actions.");
                            }
                            let padding = if magic && data.send_memo_pad { wallet::MemoPadding::PowerOfTwo } else { wallet::MemoPadding::None };
                            // Previewed with a payment when there is a recipient to pay; "Send memo only" leaves it out.
                            let preview_amount = if data.send_address_ua.is_some() { ONE_cTAZ / 10 } else { 0 };
                            let plan = wallet_state.lock().unwrap().memo_send_plan(&data.send_memo, data.send_memo_kind, padding, preview_amount);
                            match plan {
                                Ok(layout) => { draw_memo_diagram(ui, data, &layout, ui.scale(MEMO_STRIP_SEND_H)); }
                                Err(reason) => { ui.text(frame_strf!(data, "{}", reason), TextDecl { h: ui.scale(TEXT_BODY), colour: GOLD, align: AlignX::Center, ..TextDecl }); }
                            }
                        }

                        // spacer
                        if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(16.0)), ..Default::default() }) {}

                        if (balance as u64) < ONE_cTAZ / 100 {
                            let colour = (0xff, 0xaf, 0x0e, 0xff);
                            ui.text("Insufficient funds. Try the faucet!", TextDecl { h: ui.scale(TEXT_BODY), colour, align: AlignX::Center, ..TextDecl });
                        }
                        // Explicit merge (#300): the funding planner says whether the wallet can pay amount + fee from
                        // one spendable set of notes; merging is only ever done when the user presses the button.
                        {
                            let (quote, mergeable, waiting_for_merge, merge_status, merge_error, op_error) = {
                                let ws = wallet_state.lock().unwrap();
                                ({
            // Any fixed amount the total balance covers but the planner cannot fund from one
            // spendable set of notes makes merging relevant; the largest such amount's reason is shown.
            let mut found = None;
            for amt in [ONE_cTAZ / 100, ONE_cTAZ / 10, ONE_cTAZ, 5 * ONE_cTAZ, 10 * ONE_cTAZ, 31 * ONE_cTAZ, 100 * ONE_cTAZ, 141 * ONE_cTAZ, 1000 * ONE_cTAZ, 10000 * ONE_cTAZ] {
                if (balance as u64) < amt { break; }
                let quote = ws.send_funding(amt);
                // Prefer a merge-fixable shortfall; otherwise keep the first unfundable one (pending funds etc).
                if matches!(quote, Err(Unfunded::NeedsMerge { .. })) || (found.is_none() && quote.is_err()) { found = Some(quote); }
            }
            found.unwrap_or_else(|| ws.send_funding(ONE_cTAZ / 100))
        }, ws.eligible_notes() > 1, ws.waiting_for_merge, ws.merge_status.clone(), ws.merge_error.clone(), ws.send_error.clone())
                            };
                            let warn = (0xff, 0xaf, 0x0e, 0xff);
                            if !op_error.is_empty() {
                                ui.text(frame_strf!(data, "{}", op_error), TextDecl { h: ui.scale(TEXT_BODY), colour: warn, align: AlignX::Center, ..TextDecl });
                            }
                            if let Err(reason) = &quote {
                                ui.text(frame_strf!(data, "{}", reason), TextDecl { h: ui.scale(TEXT_BODY), colour: warn, align: AlignX::Center, ..TextDecl });
                            }
                            if mergeable || waiting_for_merge {
                                // Explain cost before approval; while waiting, the progress below
                                // replaces this paragraph so the amount buttons still fit the dialog.
                                if !waiting_for_merge {
                                    ui.text("Your funds are spread over several notes. Merging notes pays a network fee (your balance drops only by that fee) and then waits for 3 confirmations before the combined note can be spent. Larger amounts may be disabled until then.", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                                }
                                if button(ui, "Merge notes", mergeable && !waiting_for_merge) {
                                    wallet_state.lock().unwrap().merge_notes();
                                }
                            }
                            if !merge_status.is_empty() {
                                ui.text(frame_strf!(data, "Merge: {}", merge_status), TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                            }
                            if !merge_error.is_empty() {
                                ui.text(frame_strf!(data, "Merge failed: {}", merge_error), TextDecl { h: ui.scale(TEXT_BODY), colour: warn, align: AlignX::Center, ..TextDecl });
                            }
                        }

                        if let _ = elem().decl(Decl {
                            child_gap, radius,
                            id: id("Send Buttons"),
                            colour: MODAL_COL,
                            width:  grow!(),
                            height: grow!(),
                            align: Center,
                            direction: TopToBottom,
                            ..Decl
                        }) {
                            let (
                                balance,
                                waiting_for_send
                            ) = {
                                let wallet_state = wallet_state.lock().unwrap();
                                (
                                    wallet_state.user_balance(),
                                    wallet_state.waiting_for_send,
                                )
                            };

                            let can = !waiting_for_send && data.send_address_ua.is_some();
                            let sends = [
                                ("0.1", ONE_cTAZ/10),
                                // ("0.2", 2*(ONE_cTAZ/10)),
                                ("0.6", 6*(ONE_cTAZ/10)),
                                ("1",   ONE_cTAZ),
                                // ("2",   2*ONE_cTAZ),
                                ("5",   5*ONE_cTAZ),
                                // ("10",  10*ONE_cTAZ),
                                ("31",  31*ONE_cTAZ),
                                // ("75",  75*ONE_cTAZ),
                                ("141", 141*ONE_cTAZ),
                                // ("250", 250*ONE_cTAZ),
                            ];

                            if true {
                                // With a memo, a send can go ahead when the plan it would be built from is funded and
                                // fits in a block.
                                let memo = data.send_memo.clone();
                                let kind = data.send_memo_kind;
                                let padding = if kind != wallet::MemoKind::Normal && data.send_memo_pad { wallet::MemoPadding::PowerOfTwo } else { wallet::MemoPadding::None };
                                let can_send = |amount: u64| {
                                    let ws = wallet_state.lock().unwrap();
                                    if memo.is_empty() { return ws.send_funding(amount).is_ok(); }
                                    ws.memo_send_plan(&memo, kind, padding, amount).is_ok_and(|plan| plan.unfunded.is_none() && plan.unplaceable.is_none() && plan.fits_block())
                                };
                                let labels = ["Send 0.1 cTAZ", "Send 0.6 cTAZ", "Send 1 cTAZ", "Send 5 cTAZ", "Send 31 cTAZ", "Send 141 cTAZ"];
                                for (pair, pair_labels) in sends.chunks(2).zip(labels.chunks(2)) {
                                    if let _ = elem().decl(Decl { direction: LeftToRight, child_gap, width: grow!(), height: fit!(), ..Decl }) {
                                        for (send, &label) in pair.iter().zip(pair_labels) {
                                            if button_ex(ui, id(send.0), label, can && can_send(send.1)) {
                                                let ua = data.send_address_ua.clone().expect("the button is disabled until the address decodes");
                                                if memo.is_empty() {
                                                    wallet_state.lock().unwrap().send_to_address(ua, send.1);
                                                } else {
                                                    wallet_state.lock().unwrap().send_with_memo(Some(ua), send.1, memo.clone(), kind, padding);
                                                    data.send_memo.clear();
                                                    data.textboxes.remove(&memo_box.id);
                                                }
                                                // The pending row in the history confirms it; a build failure shows on the wallet tab.
                                                ui.modal = Modal::None;
                                            }
                                        }
                                    }
                                }
                                // A magic memo with no payment. A public one needs no recipient; a normal memo rides on
                                // a payment, so it has none to send alone.
                                if !memo.is_empty() {
                                    let memo_only_id = id("Send memo only");
                                    let memo_only_ok = !waiting_for_send && kind != wallet::MemoKind::Normal
                                        && (data.send_address_ua.is_some() || kind == wallet::MemoKind::MagicPublic) && can_send(0);
                                    if button_ex(ui, memo_only_id, "Send memo only", memo_only_ok) {
                                        wallet_state.lock().unwrap().send_with_memo(data.send_address_ua.clone(), 0, memo.clone(), kind, padding);
                                        data.send_memo.clear();
                                        data.textboxes.remove(&memo_box.id);
                                        ui.modal = Modal::None;
                                    }
                                    if kind == wallet::MemoKind::Normal && ui.hovered_raw(memo_only_id) {
                                        set_tooltip_text!(data, "A normal memo rides on a payment: choose an amount.");
                                    }
                                }

                            } else {
                                // new version: TODO: finish
                                if data.send_amount_index >= sends.len() {
                                    data.send_amount_index = 0;
                                }
                                if let _ = elem().decl(Decl {
                                    direction: LeftToRight,
                                    align: Center,
                                    child_gap,
                                    width: fit!(),
                                    height: fit!(),
                                    ..Decl
                                }) {
                                    if button_ex(ui, id("Send Amount Down"), "-", data.send_amount_index > 0) {
                                        data.send_amount_index = data.send_amount_index.saturating_sub(1);
                                    }
                                    if let _ = elem().decl(Decl {
                                        colour: BUTTON_GREY,
                                        radius: ui.scale(18.0).dup4(),
                                        padding: (ui.scale(8.0), ui.scale(18.0), ui.scale(8.0), ui.scale(18.0)),
                                        width: fit!(),
                                        height: fit!(),
                                        align: Center,
                                        ..Decl
                                    }) {
                                        ui.text(frame_strf!(data, "Amount: {}", sends[data.send_amount_index].0), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                                    }
                                    if button_ex(ui, id("Send Amount Up"), "+", data.send_amount_index + 1 < sends.len()) {
                                        data.send_amount_index += 1;
                                    }
                                }
                                let selected = sends[data.send_amount_index];
                                if button(
                                    ui,
                                    frame_strf!(data, "Send {}", selected.0),
                                    can && wallet_state.lock().unwrap().send_funding(selected.1).is_ok(),
                                ) {
                                    let ua = data.send_address_ua.clone().expect("the button is disabled until the address decodes");
                                    wallet_state.lock().unwrap().send_to_address(ua, selected.1);
                                    ui.modal = Modal::None;
                                }
                            }
                        }
                    }
                    ui.scroll_container_end(data, padding, scroll_id, clip, scroll, content_h, viewport_h, max);
                }

                Modal::Receive => {
                    title_bar(ui, true, "Receive", id("Receive Title Bar"));

                    if let _ = elem().decl(Decl {
                        child_gap, radius,
                        id: id("Receive Container"),
                        colour: MODAL_COL,
                        width:  grow!(),
                        height: grow!(),
                        align: Center,
                        direction: TopToBottom,
                        ..Decl
                    }) {
                        let ua = &wallet_state.lock().unwrap().user_recv_ua;
                        if ua.len() != 0 {
                            if true {
                                ui.text(frame_strf!(data, "[{}..{}]", &ua[..8], &ua[ua.len() - 8..]), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                            } else {
                                // TODO: finish new version
                                let recv_address_id = id("Receive Address Textbox");
                                let recv_address_buf: Vec<char> = ua.chars().collect();
                                {
                                    let textbox_state = data.textboxes.entry(recv_address_id.id).or_default();
                                    textbox_state.text_buf = recv_address_buf.clone();
                                    let len = textbox_state.text_buf.len();
                                    textbox_state.selection.0 = textbox_state.selection.0.min(len);
                                    textbox_state.selection.1 = textbox_state.selection.1.min(len);
                                }
                                if let _ = elem().decl(Decl {
                                    width: grow!(),
                                    height: fit!(),
                                    ..Decl
                                }) {
                                    let _ = ui.textbox(
                                        data,
                                        recv_address_id,
                                        "Loading...",
                                        TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                                    );
                                }
                                {
                                    let textbox_state = data.textboxes.entry(recv_address_id.id).or_default();
                                    textbox_state.text_buf = recv_address_buf;
                                    let len = textbox_state.text_buf.len();
                                    textbox_state.selection.0 = textbox_state.selection.0.min(len);
                                    textbox_state.selection.1 = textbox_state.selection.1.min(len);
                                }
                            }

                            if button(ui, "Copy Address", true) {
                                ui.input().send_to_clipboard(&ua);
                            }
                        } else {
                            ui.text("Loading...", TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                        }
                    }
                }

                Modal::ConvertRewards => {
                    title_bar(ui, true, "Convert Commission", id("Convert Rewards Title Bar"));

                    let my_pk = *wallet::TENDERLINK_PUBLIC_KEY.lock().unwrap();
                    let available = bank_balance(&data.finalizer_banks, &my_pk);

                    ui.text(frame_strf!(data, "Available: {} cTAZ", str_from_ctaz(available)), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                    ui.text("Moves earned commission into a new bond targeting your own finalizer. Allowed at any height.", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.6), align: AlignX::Center, ..TextDecl });

                    // spacer
                    if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(8.0)), ..Default::default() }) {}

                    let convert_amount_id = id("Convert Amount Textbox");
                    if let _ = elem().decl(Decl {
                        width: grow!(),
                        height: fit!(),
                        ..Decl
                    }) {
                        data.convert_amount = ui.textbox(
                            data,
                            convert_amount_id,
                            "Amount in cTAZ...",
                            TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                        ).trim().to_string();
                    }

                    let parsed = parse_ctaz(&data.convert_amount);
                    let waiting = wallet_state.lock().unwrap().waiting_for_stake_to_finalizer;
                    let can = !waiting && parsed.map_or(false, |z| z > 0 && z <= available);

                    if !data.convert_amount.is_empty() && parsed.is_none() {
                        ui.text("Enter a number of cTAZ, e.g. 1.5", TextDecl { h: ui.scale(TEXT_BODY), colour: (0xff, 0xaf, 0x0e, 0xff), align: AlignX::Center, ..TextDecl });
                    } else if parsed.map_or(false, |z| z > available) {
                        ui.text("More than the available commission.", TextDecl { h: ui.scale(TEXT_BODY), colour: (0xff, 0xaf, 0x0e, 0xff), align: AlignX::Center, ..TextDecl });
                    } else if waiting {
                        ui.text("A staking transaction is already in flight.", TextDecl { h: ui.scale(TEXT_BODY), colour: (0xff, 0xaf, 0x0e, 0xff), align: AlignX::Center, ..TextDecl });
                    }

                    // spacer
                    if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(8.0)), ..Default::default() }) {}

                    if let _ = elem().decl(Decl {
                        child_gap, radius,
                        id: id("Convert Buttons"),
                        colour: MODAL_COL,
                        width:  grow!(),
                        height: fit!(),
                        align: Center,
                        direction: LeftToRight,
                        ..Decl
                    }) {
                        if button(ui, "Convert", can) {
                            wallet_state.lock().unwrap().convert_finalizer_reward(parsed.unwrap());
                            ui.modal = Modal::None;
                        }
                        if button(ui, "Convert All", !waiting && available > 0) {
                            wallet_state.lock().unwrap().convert_finalizer_reward(available);
                            ui.modal = Modal::None;
                        }
                    }
                }

                Modal::Stake => {
                    title_bar(ui, true, "Stake", id("Stake Title Bar"));

                    if true {
                        if data.stake_address.is_empty() {
                            ui.text("No identity pasted", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.6), align: AlignX::Center, ..TextDecl });
                        } else {
                            ui.text(frame_strf!(data, "{}", abbreviate_ends(&data.stake_address, 8)), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                        }
                        if button(ui, "Paste Identity", true) {
                            if let Some(text) = ui.input().get_from_clipboard() {
                                data.stake_address = pasted_address(&text);
                            }
                        }

                    } else {
                        // new version: TODO: finish
                        let stake_address_id = id("Stake Address Textbox");
                        if data.stake_address.len() != 0 {
                            let stake_address_buf: Vec<char> = data.stake_address.chars().collect();
                            let textbox_state = data.textboxes.entry(stake_address_id.id).or_default();
                            if textbox_state.text_buf != stake_address_buf {
                                textbox_state.text_buf = stake_address_buf;
                                let len = textbox_state.text_buf.len();
                                textbox_state.selection.0 = textbox_state.selection.0.min(len);
                                textbox_state.selection.1 = textbox_state.selection.1.min(len);
                            }
                        }
                        if let _ = elem().decl(Decl {
                            width: grow!(),
                            height: fit!(),
                            ..Decl
                        }) {
                            data.stake_address = ui.textbox(
                                data,
                                stake_address_id,
                                "Enter validator identity...",
                                TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                            ).trim().to_string();
                        }
                        if button(ui, "Paste Identity", true) {
                            if let Some(text) = ui.input().get_from_clipboard() {
                                data.stake_address = pasted_address(&text);
                                let stake_address_buf: Vec<char> = data.stake_address.chars().collect();
                                let textbox_state = data.textboxes.entry(stake_address_id.id).or_default();
                                textbox_state.text_buf = stake_address_buf;
                                let len = textbox_state.text_buf.len();
                                textbox_state.selection.0 = len;
                                textbox_state.selection.1 = len;
                            }
                        }
                    }

                    // spacer
                    if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(16.0)), ..Default::default() }) {}

                    if (balance as u64) < ONE_cTAZ / 100 {
                        let colour = (0xff, 0xaf, 0x0e, 0xff);
                        ui.text("Insufficient funds. Try the faucet!", TextDecl { h: ui.scale(TEXT_BODY), colour, align: AlignX::Center, ..TextDecl });
                    }
                    // Explicit merge (#300): the funding planner says whether the wallet can pay amount + fee from
                    // one spendable set of notes; merging is only ever done when the user presses the button.
                    {
                        let (quote, mergeable, waiting_for_merge, merge_status, merge_error, op_error) = {
                            let ws = wallet_state.lock().unwrap();
                            ({
            // Any fixed amount the total balance covers but the planner cannot fund from one
            // spendable set of notes makes merging relevant; the largest such amount's reason is shown.
            let mut found = None;
            for amt in [ONE_cTAZ / 100, ONE_cTAZ / 10, ONE_cTAZ, 10 * ONE_cTAZ, 100 * ONE_cTAZ, 1000 * ONE_cTAZ, 10000 * ONE_cTAZ] {
                if (balance as u64) < amt { break; }
                let quote = ws.stake_funding(amt);
                // Prefer a merge-fixable shortfall; otherwise keep the first unfundable one (pending funds etc).
                if matches!(quote, Err(Unfunded::NeedsMerge { .. })) || (found.is_none() && quote.is_err()) { found = Some(quote); }
            }
            found.unwrap_or_else(|| ws.stake_funding(ONE_cTAZ / 100))
        }, ws.eligible_notes() > 1, ws.waiting_for_merge, ws.merge_status.clone(), ws.merge_error.clone(), ws.stake_error.clone())
                        };
                        let warn = (0xff, 0xaf, 0x0e, 0xff);
                        if !op_error.is_empty() {
                            ui.text(frame_strf!(data, "{}", op_error), TextDecl { h: ui.scale(TEXT_BODY), colour: warn, align: AlignX::Center, ..TextDecl });
                        }
                        if let Err(reason) = &quote {
                            ui.text(frame_strf!(data, "{}", reason), TextDecl { h: ui.scale(TEXT_BODY), colour: warn, align: AlignX::Center, ..TextDecl });
                        }
                        if mergeable || waiting_for_merge {
                            // Progress replaces the pre-approval explanation while waiting;
                            // otherwise the seven stake amounts crowd the text off the dialog.
                            if !waiting_for_merge {
                                ui.text("Your funds are spread over several notes. Merging notes pays a network fee (your balance drops only by that fee) and then waits for 3 confirmations before the combined note can be spent. Larger amounts may be disabled until then.", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                            }
                            if button(ui, "Merge notes", mergeable && !waiting_for_merge) {
                                wallet_state.lock().unwrap().merge_notes();
                            }
                        }
                        if !merge_status.is_empty() {
                            ui.text(frame_strf!(data, "Merge: {}", merge_status), TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                        }
                        if !merge_error.is_empty() {
                            ui.text(frame_strf!(data, "Merge failed: {}", merge_error), TextDecl { h: ui.scale(TEXT_BODY), colour: warn, align: AlignX::Center, ..TextDecl });
                        }
                    }

                    let waiting_for_stake_to_finalizer = wallet_state.lock().unwrap().waiting_for_stake_to_finalizer;

                    {
                        // if (balance as u64) < ONE_cTAZ / 100 {
                        //     let colour = (0xff, 0xaf, 0x0e, 0xff);
                        //     ui.text("Insufficient funds. Try the faucet!", TextDecl { h: ui.scale(TEXT_BODY), colour, align: AlignX::Center, ..TextDecl });
                        // }

                        if data.stake_address != data.stake_address_checked {
                            data.stake_address_checked = data.stake_address.clone();
                            data.stake_address_cap = wallet::bft::FinalizerAddress::decode(&data.stake_address).filter(|a| a.verify());
                        }
                        let hex_dest = data.stake_address_cap;

                        let can = is_staking_day && !waiting_for_stake_to_finalizer && hex_dest.is_some();

                        let mut hover = false;

                        if true {
                            let stakes = [
                                ("Stake 0.01 cTAZ", ONE_cTAZ / 100), ("Stake 0.1 cTAZ", ONE_cTAZ / 10), ("Stake 1 cTAZ", ONE_cTAZ), ("Stake 10 cTAZ", ONE_cTAZ * 10),
                                ("Stake 100 cTAZ", ONE_cTAZ * 100), ("Stake 1000 cTAZ", ONE_cTAZ * 1000), ("Stake 10000 cTAZ", ONE_cTAZ * 10000),
                            ];
                            for pair in stakes.chunks(2) {
                                if let _ = elem().decl(Decl { direction: LeftToRight, child_gap, width: grow!(), height: fit!(), ..Decl }) {
                                    for &(label, zats) in pair {
                                        let id = id(label);
                                        if button_ex(ui, id, label, can && wallet_state.lock().unwrap().stake_funding(zats).is_ok()) {
                                            wallet_state.lock().unwrap().stake_to_finalizer(zats, hex_dest.unwrap());
                                        }
                                        hover |= ui.hovered(id);
                                    }
                                }
                            }

                        } else {
                            // TODO: finish new version

                            if !can && !is_staking_day && hover {
                                set_tooltip_text!(data, "You can only stake during Staking Day.");
                            }
                            let stakes = [
                                ("0.01", ONE_cTAZ / 100),
                                ("0.1", ONE_cTAZ / 10),
                                ("1", ONE_cTAZ),
                                ("10", ONE_cTAZ * 10),
                                ("100", ONE_cTAZ * 100),
                                ("1000", ONE_cTAZ * 1000),
                                ("10000", ONE_cTAZ * 10000),
                            ];
                            if data.stake_amount_index >= stakes.len() {
                                data.stake_amount_index = 0;
                            }

                            if let _ = elem().decl(Decl {
                                direction: LeftToRight,
                                align: Center,
                                child_gap,
                                width: fit!(),
                                height: fit!(),
                                ..Decl
                            }) {
                                let down_id = id("Stake Amount Down");
                                if button_ex(ui, down_id, "-", data.stake_amount_index > 0) {
                                    data.stake_amount_index = data.stake_amount_index.saturating_sub(1);
                                }
                                hover |= ui.hovered(down_id);
                                if let _ = elem().decl(Decl {
                                    colour: BUTTON_GREY,
                                    radius: ui.scale(18.0).dup4(),
                                    padding: (ui.scale(8.0), ui.scale(18.0), ui.scale(8.0), ui.scale(18.0)),
                                    width: fit!(),
                                    height: fit!(),
                                    align: Center,
                                    ..Decl
                                }) {
                                    ui.text(frame_strf!(data, "Amount: {} cTAZ", stakes[data.stake_amount_index].0), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                                }
                                let up_id = id("Stake Amount Up");
                                if button_ex(ui, up_id, "+", data.stake_amount_index + 1 < stakes.len()) {
                                    data.stake_amount_index += 1;
                                }
                                hover |= ui.hovered(up_id);
                            }
                            let selected = stakes[data.stake_amount_index];
                            let stake_id = id("Stake Selected Amount");
                            if button_ex(
                                ui,
                                stake_id,
                                frame_strf!(data, "+{} cTAZ", selected.0),
                                can && wallet_state.lock().unwrap().stake_funding(selected.1).is_ok(),
                            ) {
                                wallet_state.lock().unwrap().stake_to_finalizer(selected.1, hex_dest.unwrap());
                            }
                            hover |= ui.hovered(stake_id);
                        }

                        if !can && !is_staking_day && hover {
                            set_tooltip_text!(data, "You can only stake during Staking Day.");
                        }
                    }
                }

                Modal::Retarget => {
                    title_bar(ui, true, "Retarget Delegation Bond", id("Retarget Title Bar"));

                    if data.stake_address.is_empty() {
                        ui.text("No identity pasted", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.6), align: AlignX::Center, ..TextDecl });
                    } else {
                        ui.text(frame_strf!(data, "{}", abbreviate_ends(&data.stake_address, 8)), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });
                    }
                    if button(ui, "Paste Identity", true) {
                        if let Some(text) = ui.input().get_from_clipboard() {
                            data.stake_address = pasted_address(&text);
                        }
                    }

                    // spacer
                    if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(16.0)), ..Default::default() }) {}

                    if (balance as u64) < 10_000 {
                        let colour = (0xff, 0xaf, 0x0e, 0xff);
                        ui.text("Insufficient funds. Try the faucet!", TextDecl { h: ui.scale(TEXT_BODY), colour, align: AlignX::Center, ..TextDecl });
                    }

                    if data.stake_address != data.stake_address_checked {
                        data.stake_address_checked = data.stake_address.clone();
                        data.stake_address_cap = wallet::bft::FinalizerAddress::decode(&data.stake_address).filter(|a| a.verify());
                    }
                    let hex_dest = data.stake_address_cap;

                    let can = hex_dest.is_some();
                    let label = "Retarget";
                    let id = id(label);
                    if button_ex(ui, id, label, can) {
                        wallet_state.lock().unwrap().retarget_bond(ui.retarget_modal_bond_key, hex_dest.unwrap());
                        ui.modal = Modal::None;
                    }
                }

                Modal::Unstake => {
                    title_bar(ui, true, "Edit Stake", id("Edit Stake Title Bar"));

                    let can = is_staking_day;

                    let (id, mut clip, mut scroll, content_h, viewport_h, max) = ui.scroll_container(data, id(EDIT_STAKE_SCROLL), 48.0);
                    if (staked_roster_unbonded.len() + staked_roster_bonded.len()) == 0 {
                        clip = ClipMode::None;
                        *scroll = 0.0;
                    }
                    let scroll = *scroll;
                    scroll_container_begin(ui, data, padding, 0.0, id, clip, scroll, content_h, viewport_h, max);
                    {
                        if (staked_roster_unbonded.len() + staked_roster_bonded.len()) == 0 {
                            let h = ui.scale(TEXT_BODY);
                            if let _ = elem().decl(Decl {
                                direction: TopToBottom,
                                width:  percent!(1.0),
                                height: percent!(1.0),
                                child_gap,
                                align:  Center,
                                ..Decl
                            }) {
                                ui.text(ICON_EYE_OFF, TextDecl { font: Icons, colour: WHITE.mul(0.6), h: ui.scale(ICON_EMPTY), align: AlignX::Center, ..TextDecl });
                                ui.text("You have not staked to any finalizers yet.", TextDecl { colour: WHITE.mul(0.6), h, align: AlignX::Center, ..TextDecl });
                            }
                        } else {
                            if staked_roster_unbonded.len() > 0 {
                                let id = id_index("WithdrawableBondsContainer", 0);
                                let colour = BUTTON_GREY.mul(0.8);
                                elem_bgn();
                                decl(Decl {
                                    colour,
                                    radius,
                                    child_gap,
                                    padding,
                                    width:  grow!(),
                                    height: fit!(),
                                    align: TopLeft,
                                    direction: TopToBottom,
                                    ..Decl
                                });

                                let (activated, colour, text_colour) = ui.button_ex(true, colour, id, true, CursorIcon::Pointer);

                                if let _ = elem().decl(Decl {
                                    id,
                                    colour,
                                    radius,
                                    padding,
                                    width:  grow!(),
                                    height: fit!(),
                                    align:  Left,
                                    ..Decl
                                })
                                {
                                    ui.text("Withdrawable Bonds", TextDecl { colour: text_colour, h: ui.scale(TEXT_BODY), align: AlignX::Left, ..TextDecl });
                                    let _ = elem().decl(Decl { width: grow!(), ..Decl });
                                    let colour = (0xff, 0xaf, 0x0e, 0xff); // @todo color
                                    ui.text(frame_strf!(data, "{} cTAZ", str_from_ctaz(total_unbonded)), TextDecl { font: Mono, colour, h: ui.scale(TEXT_BODY), align: AlignX::Right, ..TextDecl });
                                }

                                if edit_stake_openable(ui, data, id, activated, true) {
                                    for &(bond_key, unbonded_h, initial) in &staked_roster_unbonded {
                                        let wait = withdraw_wait(&wallet::bft::PROTOTYPE_STAKING, wallet::bft::WITHDRAWAL_FINALITY, unbonded_h, viz.bc_tip_height + 1, viz.bc_finalized_tip_height);
                                        let (explainer, tooltip) = match wait {
                                            WithdrawWait::Ready => (None, Some("Withdraw this bond into your wallet.".to_string())),
                                            WithdrawWait::Calendar { from_h } => {
                                                let eta = str_from_blocks(from_h - viz.bc_tip_height);
                                                (Some(format!("Opens at block {}, in {}", from_h, eta)),
                                                 Some(format!("A bond can be withdrawn only in a staking day after the one it was unstaked in. This one can be withdrawn from block {}, {} from now.", from_h, eta)))
                                            }
                                            WithdrawWait::Finality { needs_h } => {
                                                let eta = str_from_blocks(needs_h - viz.bc_finalized_tip_height.min(needs_h));
                                                let eta = eta.trim_start_matches("about ");
                                                (Some(format!("Waits for block {} to be final", needs_h)),
                                                 Some(format!("The unstake must be final before the bond can be withdrawn.\nUnstake Height: {}\nFinality Height: {} (~{} away)", unbonded_h, viz.bc_finalized_tip_height, eta)))
                                            }
                                        };
                                        let can = wait == WithdrawWait::Ready;
                                        let index: u32 = {
                                            use std::hash::{Hash, Hasher};
                                            let mut h = std::collections::hash_map::DefaultHasher::new();
                                            0x890452908345u64.hash(&mut h);
                                            bond_key.hash(&mut h);
                                            h.finish() as u32
                                        };

                                        if index > 0 { // separator
                                            let colour = {
                                                let mut col = TRANSACTION_HISTORY_CONTAINER_COL;
                                                col = col.hsva();
                                                col.2 = col.2.mul(1.5).min(255);
                                                col.rgba()
                                            };

                                            let _ = elem().decl(Decl { colour, height: fixed!(ui.scale(2.0)), width: percent!(1.0), ..Decl });
                                        }
                                        // One box holds the row and its explainer, so the list's gap does not part them.
                                        elem_bgn();
                                        decl(Decl {
                                            id: id_index("Unstake Roster Member Box", index as u32),
                                            width: percent!(1.0),
                                            height: fit!(),
                                            direction: TopToBottom,
                                            ..Decl
                                        });
                                        if let _ = elem().decl(Decl {
                                            id: id_index("Unstake Roster Member", index as u32),
                                            padding: if explainer.is_some() { (padding.0, padding.1, padding.2, 0.0) } else { padding },
                                            child_gap,
                                            height: if explainer.is_some() { fit!() } else { fixed!(ui.scale(48.0)) },
                                            width: percent!(1.0),
                                            direction: LeftToRight,
                                            align: Center,
                                            ..Decl
                                        }) {
                                            // left icon
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Left Icon", index as u32),
                                                height: fit!(),
                                                width: fixed!(ui.scale(32.0)),
                                                direction: TopToBottom,
                                                align: Center,
                                                ..Decl
                                            }) {
                                                let (icon, icon_hovered) = if can { (ICON_MONEY, ICON_WALLET) } else { (ICON_LOCK_1, ICON_LOCK_1) };
                                                let id = id_index("Unstake Button", index as u32);
                                                if modal_clickable_icon(ui, child_gap, id, icon, icon_hovered, can) {
                                                    wallet_state.lock().unwrap().claim_bond(bond_key);
                                                }
                                                if let Some(tooltip) = &tooltip && ui.hovered(id) {
                                                    set_tooltip_text!(data, "{}", tooltip);
                                                }
                                            }

                                            // info
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Info", index as u32),
                                                height: fit!(),
                                                width: grow!(),
                                                direction: TopToBottom,
                                                align: Left,
                                                ..Decl
                                            }) {
                                                let key_w = {
                                                    let h = ui.scale(TEXT_BODY);
                                                    let amount_w = ui.draw().measure_text_line(Mono, h, "0000.000 cTAZ");
                                                    ui.left_pane_px - ui.scale(236.0) - amount_w
                                                };
                                                let key = fit_text(ui, &display_str(&chunkify(&bond_key.0)), Mono, ui.scale(TEXT_BODY), key_w);
                                                ui.text(frame_strf!(data, "{}", key), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                                            }

                                            // right info
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Amounts", index as u32),
                                                height: fit!(),
                                                width: fit!(),
                                                direction: TopToBottom,
                                                align: Right,
                                                ..Decl
                                            }) {
                                                let id = id_index("Unstake Clickable Text", index as u32);
                                                let mut colour = (0xff, 0xaf, 0x0e, 0xff); // @todo color
                                                if !can { colour = GOLD_DARK; }
                                                // a bond discovered out of order carries a u64::MAX
                                                // placeholder until the wallet learns the real value
                                                let str = if initial == u64::MAX {
                                                    frame_strf!(data, "...")
                                                } else {
                                                    frame_strf!(data, "{}", format_stake_amount(initial))
                                                };
                                                if ui.hovered(id) {
                                                    colour = WHITE;
                                                }

                                                if let _ = elem().decl(Decl {
                                                    id,
                                                    width: fit!(),
                                                    height: fit!(),
                                                    ..Decl
                                                }) {
                                                    ui.text(str, TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour, wrap: Wrap::None, align: AlignX::Right, ..TextDecl });
                                                }
                                            }
                                        }
                                        if let Some(explainer) = explainer {
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Wait", index as u32),
                                                padding: (padding.0 + ui.scale(32.0) + child_gap, padding.1, 0.0, padding.3),
                                                width: percent!(1.0),
                                                height: fit!(),
                                                ..Decl
                                            }) {
                                                ui.text(frame_strf!(data, "{}", explainer), TextDecl { colour: grey, h: ui.scale(TEXT_SMALL), align: AlignX::Left, ..TextDecl });
                                            }
                                        }
                                        elem_end();
                                    }
                                }
                                elem_end();
                            }


                            if staked_roster_bonded.len() > 0 {
                                let string = "Staked Bonds";
                                let id = id_index("StakedBondsContainer", 0);
                                let colour = BUTTON_GREY.mul(0.8);
                                elem_bgn();
                                decl(Decl {
                                    colour,
                                    radius,
                                    child_gap: child_gap * 0.5,
                                    padding,
                                    width:  grow!(),
                                    height: fit!(),
                                    align: TopLeft,
                                    direction: TopToBottom,
                                    ..Decl
                                });

                                let (activated, colour, text_colour) = ui.button_ex(true, colour, id, true, CursorIcon::Pointer);
                                /*@TODO(Giovanni) FILL THESEEEEEE WTH ACTUAL DATA*/
                                let height = 3000;
                                let seconds_since_connected = 300;
                                /*-------------------------------------*/
                                if let _ = elem().decl(Decl {
                                    id,
                                    colour,
                                    radius,
                                    padding,
                                    width:  grow!(),
                                    height: fit!(),
                                    align:  Left,
                                    ..Decl
                                })
                                {
                                    ui.text(string, TextDecl { colour: text_colour, h: ui.scale(TEXT_BODY), align: AlignX::Left, ..TextDecl });
                                    let _ = elem().decl(Decl { width: grow!(), ..Decl });
                                    let colour = (0xff, 0xaf, 0x0e, 0xff); // @todo color
                                    ui.text(frame_strf!(data, "{} cTAZ", str_from_ctaz(total_bonded)), TextDecl { font: Mono, colour, h: ui.scale(TEXT_BODY), align: AlignX::Right, ..TextDecl });
                                }


                                finalizer_ratio_bar(ui, data, bft_status, &bonded_finalizers, total_bonded, height, seconds_since_connected, &filters, ui::id("Left Pane Ratio Bar"), true);


                                if edit_stake_openable(ui, data, id, activated, true) {
                                    let mut prev_finalizer:   Option<PubKeyID> = None;
                                    let mut open_finalizer:   bool = false;
                                    for (bond_i, &(bond_key, finalizer, initial)) in staked_roster_bonded.iter().enumerate() {
                                        let index: u32 = {
                                            use std::hash::{Hash, Hasher};
                                            let mut h = std::collections::hash_map::DefaultHasher::new();
                                            0x3953467893478u64.hash(&mut h);
                                            bond_key.hash(&mut h);
                                            finalizer.hash(&mut h);
                                            h.finish() as u32
                                        };
                                        if prev_finalizer != Some(finalizer) {
                                            if prev_finalizer.is_some() {
                                                elem_end();
                                            }
                                            prev_finalizer = Some(finalizer);

                                            let finalizer_status = get_finalizer_status(bft_status, finalizer);
                                            let is_online = if let Some(f) = finalizer_status {
                                                finalizer_is_online_ex(&f, &bft_status, &filters)
                                            } else {
                                                false
                                            };

                                            let mut total_bonded_to_finalizer = 0;
                                            for i in bond_i..staked_roster_bonded.len() {
                                                if staked_roster_bonded[i].1 != finalizer {
                                                    break;
                                                }
                                                total_bonded_to_finalizer += staked_roster_bonded[i].2;
                                            }

                                            let mut is_hovered = data.hovered_finalizer_pk == finalizer;
                                            // Id stays on the raw key so the open state doesn't reset when an address arrives.
                                            let id_label = frame_strf!(data, "{}", display_str(&chunkify(&finalizer.0)));
                                            let id = id_index(id_label, index);
                                            let header_hovered = ui.hovered(id);
                                            is_hovered |= header_hovered;
                                            let (address_prefix, address_label, _, address_tooltip) = finalizer_identity(finalizer, finalizer_addresses.get(&finalizer).copied());

                                            let colour = BUTTON_GREY.mul(0.6);

                                            let (activated, colour, text_colour) = ui.button_ex(true, colour, id, true, CursorIcon::Pointer);

                                            elem_bgn();
                                            decl(Decl {
                                                colour,
                                                radius,
                                                child_gap,
                                                padding,
                                                width:  grow!(),
                                                height: fit!(),
                                                align: TopLeft,
                                                direction: TopToBottom,
                                                ..Decl
                                            });


                                            if let _ = elem().decl(Decl {
                                                id,
                                                colour,
                                                radius,
                                                padding,
                                                child_gap,
                                                width:  percent!(1.0),
                                                height: fit!(),
                                                align:  Left,
                                                direction: LeftToRight,
                                                ..Decl
                                            })
                                            {
                                                // ui.text("Staked to:", TextDecl { colour: text_colour, h: ui.scale(TEXT_BODY), align: AlignX::Center, ..TextDecl });
                                                let h      = ui.scale(TEXT_BODY);
                                                let chip_h = ui.scale(24.0);
                                                let pct = 100.0 * (total_bonded_to_finalizer as f64 / total_bonded as f64);
                                                let amount = frame_strf!(data, "{} cTAZ", str_from_ctaz(total_bonded_to_finalizer)).clone();
                                                let share = frame_strf!(data, "({:.2}%)", pct).clone();
                                                let label = {
                                                    let small = ui.scale(TEXT_SMALL);
                                                    let draw = ui.draw();
                                                    let used = draw.measure_text_line(Mono, small, &amount).max(draw.measure_text_line(Mono, small, &share)) + draw.measure_text_line(Mono, small, address_prefix);
                                                    let label_w = ui.left_pane_px - ui.scale(224.0) - used;
                                                    fit_text(ui, &address_label, Mono, h, label_w)
                                                };

                                                let (chip_icon_colour, chip_icon) = if is_online {
                                                    (WHITE, ICON_WIFI)
                                                } else {
                                                    (WHITE.mul(0.5), ICON_ATTENTION_1)
                                                };

                                                ui_colour_chip(ui, chip_h, colour_from_hash(&finalizer.0, is_online), is_hovered, chip_icon, chip_icon_colour);

                                                if let _ = elem().decl(Decl {
                                                    id: id_index("Edit Stake Finalizer Name", index),
                                                    height: fixed!(h),
                                                    width: grow!(),
                                                    direction: LeftToRight,
                                                    align: TopLeft,
                                                    clip: ClipX,
                                                    ..Decl
                                                }) {
                                                    ui_roster_identity_text(ui, data, address_prefix, &label, text_colour, h);
                                                }
                                                let colour = (0xff, 0xaf, 0x0e, 0xff);
                                                if let _ = elem().decl(Decl { direction: TopToBottom, align: Right, width: fit!(), height: fit!(), ..Decl }) {
                                                    ui.text(frame_strf!(data, "{}", amount), TextDecl { font: Mono, colour, h: ui.scale(TEXT_SMALL), wrap: Wrap::None, align: AlignX::Right, ..TextDecl });
                                                    ui.text(frame_strf!(data, "{}", share), TextDecl { font: Mono, colour, h: ui.scale(TEXT_SMALL), wrap: Wrap::None, align: AlignX::Right, ..TextDecl });
                                                }
                                            }

                                            if header_hovered {
                                                set_tooltip_text!(data, "{}", address_tooltip);
                                                data.tooltip_wrap = Wrap::None;
                                                data.tooltip_font = Mono;
                                            }
                                            if is_hovered {
                                                data.hovered_finalizer_pk = finalizer;
                                            }
                                            open_finalizer = edit_stake_openable(ui, data, id, activated, false);
                                        }

                                        if !open_finalizer {
                                            continue;
                                        }

                                        if index > 0 { // separator
                                            let colour = {
                                                let mut col = TRANSACTION_HISTORY_CONTAINER_COL;
                                                col = col.hsva();
                                                col.2 = col.2.mul(1.5).min(255);
                                                col.rgba()
                                            };

                                            let _ = elem().decl(Decl { colour, height: fixed!(ui.scale(2.0)), width: percent!(1.0), ..Decl });
                                        }
                                        if let _ = elem().decl(Decl {
                                            id: id_index("Unstake Roster Member", index as u32),
                                            padding,
                                            child_gap,
                                            height: fixed!(ui.scale(48.0)),
                                            width: percent!(1.0),
                                            direction: LeftToRight,
                                            align: Center,
                                            ..Decl
                                        }) {
                                            // left icon
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Left Icon", index as u32),
                                                height: fit!(),
                                                width: fixed!(ui.scale(32.0)),
                                                direction: TopToBottom,
                                                align: Center,
                                                ..Decl
                                            }) {
                                                let (icon, icon_hovered) = (ICON_LINK_1, ICON_UNLINK);
                                                let id = id_index("Unstake Button", index as u32);
                                                if modal_clickable_icon(ui, child_gap, id, icon, icon_hovered, can) {
                                                    wallet_state.lock().unwrap().unstake_from_finalizer(bond_key);
                                                }
                                                if !can && !is_staking_day && ui.hovered(id) {
                                                    set_tooltip_text!(data, "You can only unstake during Staking Day.");
                                                }
                                            }
                                            // left-right icon
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Retarget Roster Member Right Icon", index as u32),
                                                height: fit!(),
                                                width: fixed!(ui.scale(32.0)),
                                                direction: TopToBottom,
                                                align: Center,
                                                ..Decl
                                            }) {
                                                let (icon, icon_hovered) = (ICON_MOVE, ICON_RESIZE_FULL_ALT);
                                                let id = id_index("Retarget Button", index as u32);
                                                if modal_clickable_icon(ui, child_gap, id, icon, icon_hovered, true) {
                                                    ui.modal = Modal::Retarget;
                                                    ui.retarget_modal_bond_key = bond_key;
                                                }
                                            }

                                            // info
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Info", index as u32),
                                                height: fit!(),
                                                width: grow!(),
                                                direction: TopToBottom,
                                                align: Left,
                                                ..Decl
                                            }) {
                                                let key_w = {
                                                    let h = ui.scale(TEXT_BODY);
                                                    let amount_w = ui.draw().measure_text_line(Mono, h, "0000.000 cTAZ");
                                                    ui.left_pane_px - ui.scale(236.0) - amount_w
                                                };
                                                let key = fit_text(ui, &display_str(&chunkify(&bond_key.0)), Mono, ui.scale(TEXT_BODY), key_w);
                                                ui.text(frame_strf!(data, "{}", key), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                                            }

                                            // right info
                                            if let _ = elem().decl(Decl {
                                                id: id_index("Unstake Roster Member Amounts", index as u32),
                                                height: fit!(),
                                                width: fit!(),
                                                direction: TopToBottom,
                                                align: Right,
                                                ..Decl
                                            }) {
                                                let id = id_index("Unstake Clickable Text", index as u32);
                                                let mut colour = (0xff, 0xaf, 0x0e, 0xff); // @todo color
                                                // a bond discovered out of order carries a u64::MAX
                                                // placeholder until the wallet learns the real value
                                                let str = if initial == u64::MAX {
                                                    frame_strf!(data, "...")
                                                } else {
                                                    frame_strf!(data, "{}", format_stake_amount(initial))
                                                };
                                                if ui.hovered(id) {
                                                    colour = WHITE;
                                                }

                                                if let _ = elem().decl(Decl {
                                                    id,
                                                    width: fit!(),
                                                    height: fit!(),
                                                    ..Decl
                                                }) {
                                                    ui.text(str, TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour, wrap: Wrap::None, align: AlignX::Right, ..TextDecl });
                                                }
                                            }
                                        }
                                    }
                                    if prev_finalizer.is_some() {
                                        elem_end();
                                    }
                                }
                                elem_end();
                            }
                        }
                    }
                    scroll_container_finish(ui, data, padding, id, clip, scroll, content_h, viewport_h, max);
                }

                Modal::User => {
                    title_bar(ui, true, "User", id("User Title Bar"));
                    let decrypt_memos_id = id("Decrypt Magic Memos");

                    let (id, mut clip, mut scroll, content_h, viewport_h, max) = ui.scroll_container(data, id("User Scroll Container"), 48.0);
                    let scroll = *scroll;
                    scroll_container_begin(ui, data, padding, 0.0, id, clip, scroll, content_h, viewport_h, max);
                    {
                        let (seed, ufvk) = {
                            let state = wallet_state.lock().unwrap();
                            (state.user_seed_mnemonic.clone(), state.user_ufvk.clone())
                        };
                        if modal_action_button(ui, padding, child_gap, "Copy Seed", true, true) {
                            ui.input().send_to_clipboard(&seed);
                        }

                        if modal_action_button(ui, padding, child_gap, "Copy Viewing Key", true, true) {
                            ui.input().send_to_clipboard(&ufvk);
                        }

                        // Trying each scanned action as an encrypted magic memo costs a key agreement per action.
                        let mut decrypt = wallet::MAGIC_MEMO_DECRYPT.load(std::sync::atomic::Ordering::Relaxed);
                        ui.checkbox_pill(decrypt_memos_id, &mut decrypt, "Decrypt magic memos sent to me", fit!());
                        wallet::MAGIC_MEMO_DECRYPT.store(decrypt, std::sync::atomic::Ordering::Relaxed);
                    }
                    scroll_container_finish(ui, data, padding, id, clip, scroll, content_h, viewport_h, max);
                }

                Modal::MemoLayout => {
                    title_bar(ui, true, "Memo", id("Memo Title Bar"));
                    let copy_id = id("Copy Memo");

                    let (id, mut clip, mut scroll, content_h, viewport_h, max) = ui.scroll_container(data, id("Memo Scroll Container"), 48.0);
                    let scroll = *scroll;
                    scroll_container_begin(ui, data, padding, 0.0, id, clip, scroll, content_h, viewport_h, max);
                    if let Some(view) = data.memo_layout_view.clone() {
                        if let _ = elem().decl(Decl { direction: TopToBottom, child_gap, width: grow!(), height: fit!(), ..Decl }) {
                            // The memo whole, then what it is, then where it is. A long token (an address, a hash)
                            // breaks between characters rather than widen the dialog.
                            if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), align: TopLeft, width: grow!(), height: fit!(), ..Decl }) {
                                if let _ = elem().decl(Decl { direction: TopToBottom, width: grow!(), height: fit!(), ..Decl }) {
                                    for (run, wrap) in memo_text_runs(&view.text, MEMO_LONG_TOKEN_CHARS) {
                                        ui.text(frame_strf!(data, "{}", run), TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, wrap, align: AlignX::Left, ..TextDecl });
                                    }
                                }
                                let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, copy_id, true, CursorIcon::Pointer);
                                if let _ = elem().decl(Decl { id: copy_id, colour, radius: ui.scale(BUTTON_H / 2.0).dup4(), align: Center, width: fixed!(ui.scale(64.0)), height: fixed!(ui.scale(BUTTON_H)), ..Decl }) {
                                    ui.text("Copy", TextDecl { h: ui.scale(TEXT_BODY), colour: text_colour, align: AlignX::Center, ..TextDecl });
                                }
                                if clicked { ui.input().send_to_clipboard(&view.text); }
                            }
                            if !view.how.is_empty() {
                                ui.text(frame_strf!(data, "{}", view.how), TextDecl { h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.6), align: AlignX::Left, ..TextDecl });
                            }
                            draw_memo_diagram(ui, data, &view.layout, ui.scale(MEMO_STRIP_H));
                        }
                    }
                    scroll_container_finish(ui, data, padding, id, clip, scroll, content_h, viewport_h, max);
                }
            }
        }
    }

    // @TODO: MAKE SOME OF THESE NOT USE TABS, JUST USE HEADERS


    // @Todo: How to avoid doing this? Clearing the nav array when there is a modal?
    ui.nav_skip = (ui.modal != Modal::None);

    // Main contents
    if let _ = elem().decl(Decl {
        id: id("Main Contents"),
        colour: PANE_COL,
        padding, child_gap,
        radius: (0.0, 0.0, radius.2, 0.0),
        direction: TopToBottom,
        align: Top,
        width: percent!(1.0),
        height: grow!(),
        clip: ClipX,
        ..Decl
    }) {
        let (
            balance,
            pending_balance,
            staked_balance,
            withdrawable_balance,
        ) = {
            let wallet_state = wallet_state.lock().unwrap();
            if *tab_id == tab_id_user_wallet {(
                wallet_state.user_balance(),
                wallet_state.user_pending_balance(),
                wallet_state.staked_balance,
                wallet_state.withdrawable_balance,
            )} else {(
                wallet_state.miner_balance(),
                wallet_state.miner_pending_balance(),
                0u64,
                0u64,
            )}
        };

        {
            let decl = TextDecl { h: ui.scale(TEXT_HERO), wrap: Wrap::None, align: AlignX::Center, ..TextDecl };
            ui.text(&frame_strf!(data, "{} cTAZ", str_from_ctaz(balance.try_into().unwrap())), decl);
        }
        // The three parts of the balance that cannot be spent now, side by side: each its
        // number over its name, so a glance compares the numbers.
        if let _ = elem().decl(Decl {
            id: id("Balance Parts"),
            direction: LeftToRight,
            child_gap,
            align: Top,
            width: grow!(),
            height: fit!(),
            ..Decl
        }) {
            let parts = [(pending_balance, "Pending"), (staked_balance, "Staked"), (withdrawable_balance, "Withdrawable")];
            for (zats, name) in parts {
                if let _ = elem().decl(Decl { direction: TopToBottom, align: Top, child_gap: ui.scale(2.0), width: grow!(), height: fit!(), ..Decl }) {
                    ui.text(&frame_strf!(data, "{}", str_from_ctaz(zats.try_into().unwrap())), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), wrap: Wrap::None, align: AlignX::Center, colour: WHITE.mul(0.8), ..TextDecl });
                    ui.text(name, TextDecl { h: ui.scale(TEXT_SMALL), wrap: Wrap::None, align: AlignX::Center, colour: (0x90, 0x90, 0x90, 0xff) /* @todo colors */, ..TextDecl });
                }
            }
        }

        // spacer
        // if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(32.0)), ..Default::default() }) {}

        let child_gap = child_gap as f32;
        let padding = child_gap.dup4();

        // buttons container
        let can = (*tab_id == tab_id_user_wallet);
        // Five equal columns across the pane: each column, circle and label and the room
        // around them, takes the press, so no gap between them is dead.
        if can && let _ = elem().decl(Decl {
            id: id("Buttons Container"),
            align: Center,
            width: grow!(),
            ..Decl
        }) {

            let button = |ui: &mut Context, enabled: bool, icon: &'static str, label: &'static str| {
                let id = id(label);
                let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_BLUE, id, enabled, CursorIcon::Default);
                if let _ = elem().decl(Decl {
                    id, child_gap: ui.scale(4.0), align: Center,
                    direction: TopToBottom,
                    width: grow!(),
                    height: fit!(),
                    ..Decl
                }) {

                    let radius = ui.scale(ACTION_D / 2.0);

                    // Button circle
                    if let _ = elem().decl(Decl {
                        colour, radius: radius.dup4(), align: Center,
                        width:  fixed!(radius * 2.0),
                        height: fixed!(radius * 2.0),
                        ..Decl
                    }) {
                        ui.text(icon, TextDecl { colour: text_colour, font: Icons, h: ui.scale(ICON_ACTION), align: AlignX::Center, ..TextDecl });
                    }

                    let button_text_h = ui.scale(TEXT_SMALL);
                    let mut hsva = WHITE.hsva();
                    if !enabled {
                        hsva.2 = hsva.2.mul(0.5);
                    }
                    let text_colour = hsva.rgba();
                    ui.text(label, TextDecl { colour: text_colour, h: button_text_h, align: AlignX::Center, ..TextDecl });
                }
                clicked
            };

            // TODO: send should use ICON_PAPER_PLANE but it would be nice to support negative glyph advance first
            if button(ui, can, ICON_UP_BIG, "Send")       { ui.modal = Modal::Send;    }
            if button(ui, can, ICON_QRCODE, "Receive")    { ui.modal = Modal::Receive; }
            if button(ui, can, ICON_LINK_1, "Stake")      { ui.modal = Modal::Stake;   }
            if button(ui, can, ICON_UNLINK, "Edit Stake") { ui.modal = Modal::Unstake; }
            if button(ui, can, ICON_COG_1,  "User")       { ui.modal = Modal::User;    } // TODO: person icon
        }

        if can {
            let send_error = wallet_state.lock().unwrap().send_error.clone();
            if !send_error.is_empty() {
                ui.text(frame_strf!(data, "{}", send_error), TextDecl { h: ui.scale(TEXT_BODY), colour: (0xff, 0xaf, 0x0e, 0xff), align: AlignX::Center, ..TextDecl });
            }
        }

        // if let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(32.0)), ..Default::default() }) {}

        let txs = {
            let (mut txs, locals, local_n) = {
                let state = wallet_state.lock().unwrap();
                if *tab_id == tab_id_user_wallet {
                    (state.user_txs.clone(), state.user_local_txs, state.user_local_txs_n)
                } else {
                    (state.miner_txs.clone(), state.miner_local_txs, state.miner_local_txs_n)
                }
            };
            for i in 0..local_n {
                txs.push(locals[i]);
            }
            txs.reverse();
            txs
        };
        // The magic memos this tab's wallet can read, to show with their transactions' rows.
        let magic_memos = wallet_state.lock().unwrap().magic_memos.clone();
        let tab_wallet = if *tab_id == tab_id_user_wallet { "user" } else { "miner" };

        let DOUBLE_ICON_OK_CIRCLED_1  = { (&*frame_strf!(magic(data), "{}{}", ICON_OK_CIRCLED_1,  ICON_OK_CIRCLED_1).as_str()) };
        let DOUBLE_ICON_OK_CIRCLED2_1 = { (&*frame_strf!(magic(data), "{}{}", ICON_OK_CIRCLED2_1, ICON_OK_CIRCLED2_1).as_str()) };

        let (id, mut clip, mut scroll, content_h, viewport_h, max) = ui.scroll_container(data, id("History Scroll Container"), 96.0);
        if txs.len() == 0 {
            clip = ClipMode::None;
            *scroll = 0.0;
        }

        let scroll = *scroll;
        ui.scroll_container_bgn(data, padding, 0.0, id, clip, scroll, content_h, viewport_h, max);
        {
            {
                if wallet_is_init == false || txs.len() == 0 {
                    let h = ui.scale(TEXT_BODY);
                    if let _ = elem().decl(Decl {
                        direction: TopToBottom,
                        width:  percent!(1.0),
                        height: percent!(1.0),
                        child_gap,
                        align:  Center,
                        ..Decl
                    }) {
                        let (icon, text, font) = if ! wallet_is_init {
                            (ICON_EYE_OFF, animated_loading_icon(ui), FontKind::Icons)
                        } else {
                            (ICON_DROPBOX_1, "There are no transactions yet.", FontKind::Normal)
                        };
                        ui.text(icon, TextDecl { font: Icons, colour: WHITE.mul(0.6), h: ui.scale(ICON_EMPTY), align: AlignX::Center, ..TextDecl });
                        ui.text(text, TextDecl { colour: WHITE.mul(0.6), h, align: AlignX::Center, font, ..TextDecl });
                    }
                }
                else {
                    let kind_text_h        = ui.scale(TEXT_BODY);
                    let transaction_text_h = ui.scale(TEXT_SMALL);

                    let transaction_element_height = ui.scale(HISTORY_ROW_H);
                    let separator_height           = ui.scale(1.0);
                    // A row's width, from the pane's: its divider, the pane's padding, the
                    // list's left padding and its scroll bar. Known before the layout, so a
                    // title cut to fit is cut to this frame's width and not the last one's.
                    let row_pad = ui.scale(8.0);
                    let row_gap = ui.scale(8.0);
                    let row_w = ui.left_pane_px - ui.scale(8.0) - 2.0 * padding.0 - padding.0 - ui.scale(SCROLLBAR_W);
                    let icon_w = ui.scale(20.0);
                    let status_w = ui.scale(14.0);
                    let transaction_inner_height   = transaction_element_height - separator_height;

                    let culled_pre_n    = ((ui.scale(scroll) / transaction_element_height).floor() as usize).saturating_sub(1);
                    let culled_in_bgn_o = culled_pre_n;
                    let culled_in_n     = 1 + (viewport_h / transaction_element_height).ceil() as usize + 1;
                    let culled_in_end_o = (culled_pre_n + culled_in_n).min(txs.len());
                    let culled_post_n   = (txs.len() - culled_in_end_o);

                    // culling preamble spacer
                    let _ = elem().decl(Decl { height: Sizing::Fixed(culled_pre_n as f32 * transaction_element_height), ..Decl });

                    let culled_txs = &txs[culled_in_bgn_o .. culled_in_end_o];
                    for (index, tx) in culled_txs.iter().enumerate() {
                        if index + culled_pre_n > 0 { // separator
                            let colour = {
                                let mut col = TRANSACTION_HISTORY_CONTAINER_COL;
                                col = col.hsva();
                                col.2 = col.2.mul(1.5).min(255);
                                col.rgba()
                            };

                            let _ = elem().decl(Decl { colour, height: fixed!(separator_height), width: percent!(1.0), ..Decl });
                        }

                        let tx_h           = tx.reported_height();
                        let tx_is_in_block = tx_h.is_in_block();
                        // reported_height() is the stage a failed tx fell from (drives the
                        // tooltips below); for a chain position use the block it fell from if
                        // it had one, otherwise where the wallet pinned it (a real height)
                        let tx_chain_h     = if tx_is_in_block { tx_h } else { tx.h };

                        let id = id_index("Transaction", index as u32);
                        let (clicked, hovered) = {
                            let skip_before = ui.nav_skip;
                            ui.nav_skip = true;

                            let (clicked, _, _) = ui.button_ex(true, BLACK, id, true, CursorIcon::Pointer);
                            let hovered = ui.hovered(id);
                            ui.nav_skip = skip_before;

                            (clicked, hovered)
                        };

                        // A press on the row's memo opens the memo; the row is everything else, so its press is
                        // acted on below, once the memo has been drawn and has said whether the press was its own.
                        let mut memo_pressed = false;

                        if hovered {
                            viz.ui_hovered_height = Some(tx_chain_h);
                        }

                        if let _ = elem().decl(Decl {
                            id,
                            padding: (row_pad, row_pad, 0.0, 0.0),
                            child_gap: row_gap,
                            colour: if hovered {
                                TRANSACTION_HISTORY_CONTAINER_COL.mul(0.25)
                            } else {
                                (0, 0, 0, 0)
                            },
                            height:     fixed!(transaction_inner_height),
                            width:      percent!(1.0),
                            direction:  LeftToRight,
                            align:      Center,
                            ..Decl
                        }) {
                            let mut error_text_buf = String::new();
                            let (text_colour, mut icon_colour, status_icon, tooltip) = {
                                let confirmations_n = tx_h.confirmations(BlockHeight(viz.bc_tip_height as u32));

                                pub const RED:  (u8, u8, u8, u8) = (255, 64, 67, 0xff);      /* @todo colors */
                                pub const BLUE: (u8, u8, u8, u8) = (0x33, 0x88, 0xde, 0xff); /* @todo colors */
                                match tx.status {
                                    TxStatus::OnBc => {
                                        if tx_h.0 as u64 <= viz.bc_finalized_tip_height { // finalized
                                            (WHITE, BLUE,  DOUBLE_ICON_OK_CIRCLED_1, "This transaction is in a finalized block.")
                                        } else if confirmations_n >= SPENDABLE_CONFIRMATIONS { // confirmed
                                            (WHITE, WHITE, DOUBLE_ICON_OK_CIRCLED2_1, &format!("Confirmations: {}/{}", confirmations_n, SPENDABLE_CONFIRMATIONS).to_string() as &str)
                                        } else if tx_is_in_block {
                                            (WHITE, WHITE, ICON_OK_CIRCLED2_1, &format!("Confirmations: {}/{}", confirmations_n, SPENDABLE_CONFIRMATIONS).to_string() as &str)
                                        } else if tx_h == BlockHeight::MEMPOOL {
                                            (WHITE, WHITE, ICON_EYE_1, "This transaction is in the mempool waiting to be mined.")
                                        } else if tx_h == BlockHeight::SENT {
                                            (WHITE, WHITE, ICON_PAPER_PLANE, "This transaction is being sent to the network.")
                                        } else if tx_h == BlockHeight::BUILT {
                                            (WHITE, WHITE, ICON_WRENCH, "This transaction is being built by your wallet.")
                                        } else if tx_h == BlockHeight::PROPOSED {
                                            (grey, grey, ICON_WRENCH, "This transaction is in the queue and will be built soon.")
                                        } else { // INVALID
                                            println!("UI saw tx at {tx_h:?} ({:?}, {:?})", tx.h, tx.status);
                                            (grey, grey, ICON_CANCEL, "This transaction has encountered an error.")
                                        }
                                    }

                                    TxStatus::SoftFail(h) | TxStatus::HardFail(h, _) => {
                                        let (icon, tooltip) = if h == BlockHeight::PROPOSED {
                                            (ICON_WRENCH,      "This transaction failed to build.") // Failed to build
                                        } else if h == BlockHeight::BUILT {
                                            (ICON_PAPER_PLANE, "This transaction failed to send.") // Failed to send
                                        } else if h == BlockHeight::SENT {
                                            (ICON_EYE_OFF,     "This transaction was unable to enter the mempool.")
                                        } else if h == BlockHeight::MEMPOOL {
                                            (ICON_EYE_OFF,     "This transaction failed while in the mempool.")
                                        } else if tx_is_in_block {
                                            (ICON_FORK,        "This transaction is on a side chain.")
                                        } else {
                                            (ICON_CANCEL,      "This transaction encountered an error.")
                                        };

                                        match tx.status {
                                            TxStatus::OnBc => unreachable!("already filtered"),
                                            TxStatus::SoftFail(_) => (grey, grey, icon, tooltip),
                                            TxStatus::HardFail(_, msg) => {
                                                error_text_buf = format!("{}", msg.to_string());
                                                (RED, RED, icon, &error_text_buf as &str)
                                            }
                                        }
                                    }
                                }
                            };

                            icon_colour = icon_colour.mul(deemph_mul);

                            // @todo colors
                            let amount_colour = match tx.kind() {
                                WalletTxKind::Send    => (0xec, 0x27, 0x3f, 0xff),
                                WalletTxKind::Stake | WalletTxKind::ConvertReward => (0xff, 0xaf, 0x0e, 0xff),
                                WalletTxKind::Receive | WalletTxKind::ClaimUnstake | WalletTxKind::Mine => (0x5a, 0xb5, 0x52, 0xff),
                                WalletTxKind::Shield  => (0x33, 0x88, 0xde, 0xff),
                                WalletTxKind::BeginUnstake => WHITE,
                                _ => WHITE,
                            };
                            let amount_str = {
                                let all = tx.totals(true);
                                let all_no_bond = tx.totals(false);
                                let (show_val, prefix, zats) = match tx.kind() {
                                    WalletTxKind::BeginUnstake | WalletTxKind::Retarget => (false, "", 0), // fee-only

                                    WalletTxKind::Send  => (true, "-", all.sent_zats.into_u64().saturating_sub(all.recv_zats.into_u64())),
                                    // the bond value: for Convert it came from the bank, not from our notes
                                    WalletTxKind::Stake | WalletTxKind::ConvertReward => (true, "",  WalletTxPart::from_staking_action(tx.staking_action).recv_zats.into_u64()), // aka bond.recv_zats

                                    WalletTxKind::SelfSend     => (true, "",  all.recv_zats.into_u64()),
                                    WalletTxKind::Shield       => (true, "",  all.recv_zats.into_u64()),
                                    WalletTxKind::Receive      => (true, "+", all.recv_zats.into_u64()),
                                    WalletTxKind::ClaimUnstake => (true, "+", all.recv_zats.into_u64()),
                                    WalletTxKind::Mine         => (true, "+", all.recv_zats.into_u64()),
                                    WalletTxKind::Memo | WalletTxKind::MemoSent => (false, "", 0),
                                };
                                if show_val { format!("{}{}", prefix, str_from_ctaz(zats)) } else { String::new() }
                            };
                            // We care about fees if we spent any money ourselves.
                            // If we just received from somewhere else, we don't care about fees.
                            let fee_str = if tx.kind() != WalletTxKind::Receive && tx.kind() != WalletTxKind::Mine && tx.kind() != WalletTxKind::Memo {
                                match tx.fee() {
                                    Some(fee) => format!("fee {}", str_from_ctaz(fee.into_u64())),
                                    None      => format!("fee unknown"),
                                }
                            } else {
                                String::new()
                            };
                            let right_w = ui.draw().measure_text_line(Mono, kind_text_h, &amount_str)
                                .max(ui.draw().measure_text_line(Mono, transaction_text_h, &fee_str));
                            let centre_w = (row_w - 2.0 * row_pad - icon_w - right_w - status_w - 3.0 * row_gap).max(0.0);

                            // left icon
                            if /*false &&*/ let _ = elem().decl(Decl {
                                id: id_index("Left Icon", index as u32),
                                height: fit!(),
                                width: fixed!(icon_w),
                                direction: TopToBottom,
                                align: Center,
                                ..Decl
                            }) {
                                let mut pending = tx.part_flags != TxParts::FULL_TX;
                                let icon = if pending {
                                    animated_loading_icon(ui)
                                } else {
                                    match tx.kind() {
                                        WalletTxKind::Send         => ICON_UP_SMALL,
                                        WalletTxKind::SelfSend     => ICON_DOWN_SMALL,
                                        WalletTxKind::Receive      => ICON_DOWN_SMALL,
                                        // @Todo: transaction icon wishlist — use a mining/pickaxe icon for coinbase;
                                        // consider a lock for confirmations/finality, a Crosslink icon, and a per-tx
                                        // health indicator. Recover and verify any remaining items from the external Trello list.
                                        WalletTxKind::Mine         => ICON_MONEY_1,
                                        WalletTxKind::Shield       => ICON_SHIELD,
                                        WalletTxKind::Stake        => ICON_LINK_1,
                                        WalletTxKind::BeginUnstake => ICON_LINK_EXT_ALT,
                                        WalletTxKind::Retarget     => ICON_MOVE,
                                        WalletTxKind::ClaimUnstake => ICON_UNLINK,
                                        WalletTxKind::ConvertReward => ICON_LINK_1,
                                        WalletTxKind::Memo         => ICON_MAIL_1,
                                        WalletTxKind::MemoSent     => ICON_UP_SMALL,
                                    }
                                };

                                // TODO: account for mempool & confirmation level
                                // let colour = if tx_is_on_best_chain || pending {
                                //     WHITE
                                // } else {
                                //     (0xc0, 0x30, 0x20, 0xff) /* @todo colors */
                                // };

                                ui.text(icon, TextDecl { font: Icons, colour: icon_colour, h: ui.scale(TEXT_HEADING), align: AlignX::Center, ..TextDecl });
                            }

                            // info
                            if let _elem = elem().decl(Decl {
                                id: id_index("Centre Info", index as u32),
                                height: fit!(),
                                width: grow!(),
                                child_gap: ui.scale(2.0),
                                direction: TopToBottom,
                                align: Left,
                                ..Decl
                            }) {
                                let tx_kind = tx.kind();
                                let label = match tx_kind {
                                    WalletTxKind::Send          => if tx_is_in_block { "Sent"      } else { "Sending..."   },
                                    WalletTxKind::Receive       => if tx_is_in_block { "Received"  } else { "Receiving..." },
                                    WalletTxKind::Mine          => if tx_is_in_block { "Mined"     } else { "Mining..."    },
                                    WalletTxKind::SelfSend      => if tx_is_in_block { "Returned"  } else { "Returning..." },
                                    WalletTxKind::Shield        => if tx_is_in_block { "Shielded"  } else { "Shielding..." },
                                    WalletTxKind::Stake         => if tx_is_in_block { "Staked"    } else { "Staking..."   },
                                    WalletTxKind::BeginUnstake  => if tx_is_in_block { "Unstaked"  } else { "Unstaking..." },
                                    WalletTxKind::Retarget      => if tx_is_in_block { "Moved Delegation"  } else { "Moving Delegation..." },
                                    WalletTxKind::ClaimUnstake  => if tx_is_in_block { "Withdrawn"  } else { "Withdrawing..." },
                                    WalletTxKind::ConvertReward => if tx_is_in_block { "Converted To Bond" } else { "Converting To Bond..." },
                                    WalletTxKind::Memo          => if tx_is_in_block { "Memo"      } else { "Receiving memo..." },
                                    WalletTxKind::MemoSent      => if tx_is_in_block { "Memo sent" } else { "Sending memo..." },
                                };

                                let label_str = 'get_label: {
                                    if tx_is_in_block {
                                        // NOTE: this assumes that objects maintain bond keys after retargeting
                                        if let Some(staking_action) = tx.staking_action {
                                            let sent_stake = (tx_kind == WalletTxKind::Stake || tx_kind == WalletTxKind::Retarget || tx_kind == WalletTxKind::ConvertReward);
                                            let target_name = shown_finalizer(&finalizer_addresses, &staking_action.target_finalizer_pk(), staking_action.target_finalizer_address());

                                            if sent_stake {
                                                for bond in &staked_roster_bonded {
                                                    if bond.0 == staking_action.bond_key() {
                                                        break 'get_label if bond.1 != staking_action.target_finalizer_pk() {
                                                            frame_strf!(data, "{} @ {} to {} (moved to {}), now {} cTAZ", label, tx_h.0, target_name, shown_finalizer(&finalizer_addresses, &bond.1, None), str_from_ctaz(bond.2))
                                                        } else {
                                                            frame_strf!(data, "{} @ {} to {}, now {} cTAZ", label, tx_h.0, target_name, str_from_ctaz(bond.2))
                                                        };
                                                    }
                                                }

                                                for bond in &staked_roster_unbonded {
                                                    if bond.0 == staking_action.bond_key() {
                                                        break 'get_label frame_strf!(data, "{} @ {} to {} (unstaked), now {} cTAZ", label, tx_h.0, target_name, str_from_ctaz(bond.2))
                                                    }
                                                }
                                            }

                                            // TODO: compress
                                            if tx_kind == WalletTxKind::ClaimUnstake {
                                                // NOTE: ignoring fee
                                                let b = WalletTxPart::from_staking_action(tx.staking_action);
                                                break 'get_label frame_strf!(data, "{} @ {}", label, tx_h.0);
                                            }

                                            if tx_kind == WalletTxKind::BeginUnstake {
                                                for bond in &staked_roster_unbonded {
                                                    // u64::MAX is the placeholder for a value the wallet has not learned yet
                                                    if bond.0 == staking_action.bond_key() && bond.2 != u64::MAX {
                                                        break 'get_label frame_strf!(data, "{} @ {}, now {} cTAZ", label, tx_h.0, str_from_ctaz(bond.2))
                                                    }
                                                }
                                            }

                                            if let Some(withdrawal) = claim_for_bond(&txs, staking_action.bond_key()) {
                                                let (b, h) = withdrawal;
                                                break 'get_label if sent_stake {
                                                    frame_strf!(data, "{} @ {} to {}, claimed @ {} for {} cTAZ", label, tx_h.0, target_name, h, str_from_ctaz(b.spent_zats.into_u64()))
                                                } else {
                                                    frame_strf!(data, "{} @ {}, claimed @ {} for {} cTAZ", label, tx_h.0, h, str_from_ctaz(b.spent_zats.into_u64()))
                                                };
                                            }

                                            // fallback if not found anywhere, not ideal
                                            if sent_stake {
                                                frame_strf!(data, "{} @ {} to {}", label, tx_h.0, target_name)
                                            } else {
                                                frame_strf!(data, "{} @ {}", label, tx_h.0)
                                            }
                                        } else {
                                            frame_strf!(data, "{} @ {}", label, tx_h.0)
                                        }
                                    } else {
                                        frame_strf!(data, "{}", label)
                                    }
                                };
                                // let label_str = frame_strf!(data, "{}", index);

                                let title = fit_text(ui, label_str, Normal, kind_text_h, centre_w);
                                if hovered && title.as_str() != label_str.as_str() {
                                    set_tooltip_text!(data, "{}", label_str);
                                }
                                ui.text(frame_strf!(data, "{}", title), TextDecl { h: kind_text_h, wrap: Wrap::None, align: AlignX::Left, colour: text_colour, ..TextDecl });

                                let details_col = text_colour.mul(deemph_mul);

                                let txid = tx.txid.to_string();
                                let txid = fit_text(ui, &format!("{}..{}", &txid[0..8], &txid[txid.len() - 8..]), Mono, transaction_text_h, centre_w);
                                ui.text(frame_strf!(data, "{}", txid), TextDecl { font: Mono, h: transaction_text_h, wrap: Wrap::None, colour: details_col, align: AlignX::Left, ..TextDecl });

                                if let Ok(memo_str) = String::from_utf8(tx.memo.as_slice().to_vec()) {
                                    let mut memo_str = memo_str.chars().filter(|c| c.is_ascii()).collect::<String>().trim_end_matches(|c| c == '\0').to_string();
                                    if memo_str.len() != 0 {
                                        if memo_str.starts_with("@") {
                                            if let Some(end) = memo_str.find(":") {
                                                memo_str = memo_str[end + 1..].to_string();
                                            }
                                        }
                                        // The memo is a chip that opens it whole, with how it sits in its
                                        // transaction; its icon says what kind of memo it is.
                                        let magic = magic_memos.iter().find(|m| m.txid == tx.txid && m.wallet.map_or(true, |w| w == tab_wallet));
                                        let icon = match magic {
                                            Some(m) if m.layout.kind == wallet::MemoKind::MagicEncrypted => ICON_LOCK_1,
                                            Some(_) => ICON_GLOBE_1,
                                            None => ICON_MAIL_1,
                                        };
                                        let chip_id = id_index("Memo Chip", (index + culled_pre_n) as u32);
                                        let (chip_clicked, chip_col, _) = ui.button_ex(true, BUTTON_GREY.mul(0.8), chip_id, true, CursorIcon::Pointer);
                                        let chip_pad = ui.scale(6.0);
                                        let icon_w = ui.draw().measure_text_line(Icons, transaction_text_h, icon);
                                        let shown = fit_text(ui, &memo_str, Normal, transaction_text_h, centre_w - icon_w - 2.0 * chip_pad - ui.scale(4.0));
                                        if let _ = elem().decl(Decl {
                                            id: chip_id, colour: chip_col,
                                            direction: LeftToRight, child_gap: ui.scale(4.0), align: Left,
                                            radius: ui.scale(4.0).dup4(),
                                            padding: (chip_pad, chip_pad, 0.0, 0.0),
                                            width: fit!(), height: fixed!(ui.scale(MEMO_CHIP_H)),
                                            ..Decl
                                        }) {
                                            ui.text(icon, TextDecl { font: Icons, h: transaction_text_h, colour: details_col, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                                            ui.text(frame_strf!(data, "{}", shown), TextDecl { h: transaction_text_h, wrap: Wrap::None, align: AlignX::Left, colour: details_col, ..TextDecl });
                                        }
                                        if ui.hovered(chip_id) {
                                            set_tooltip_text!(data, "Open this memo, and see how it sits in its transaction.");
                                        }
                                        if chip_clicked {
                                            memo_pressed = true;
                                            data.memo_layout_view = Some(match magic {
                                                Some(m) => MemoLayoutView {
                                                    text: m.text.clone(),
                                                    how: { let mut how = m.how.clone(); if let Some(c) = how.get_mut(..1) { c.make_ascii_uppercase(); } how },
                                                    layout: m.layout.clone(),
                                                },
                                                None => MemoLayoutView { text: memo_str.clone(), how: String::new(), layout: wallet::TxLayout::of_normal_memo(&memo_str) },
                                            });
                                            ui.modal = Modal::MemoLayout;
                                        }
                                    }
                                }
                            }

                            // Amount over fee, in a column of equal-width digits; the unit is the
                            // balance's, so the column leaves it out.
                            if let _ = elem().decl(Decl {
                                id: id_index("Right Info", index as u32),
                                height: fit!(),
                                width: fixed!(right_w),
                                child_gap: ui.scale(4.0),
                                direction: TopToBottom,
                                align: Right,
                                ..Decl
                            }) {
                                if !amount_str.is_empty() {
                                    ui.text(frame_strf!(data, "{}", amount_str), TextDecl { font: Mono, h: kind_text_h, wrap: Wrap::None, align: AlignX::Right, colour: amount_colour, ..TextDecl });
                                }
                                if !fee_str.is_empty() {
                                    ui.text(frame_strf!(data, "{}", fee_str), TextDecl { font: Mono, h: transaction_text_h, wrap: Wrap::None, align: AlignX::Right, colour: grey, ..TextDecl });
                                }
                            }

                            if let _elem = elem().decl(Decl {
                                id:     id_index("Confirmation Status", index as u32),
                                height: grow!(),
                                width:  fixed!(status_w),
                                align:  Center,
                                ..Decl
                            }) {
                                if ui.hovered(_elem.decl.id) {
                                    set_tooltip_text!(data, "{}", tooltip);
                                }

                                let confirmation_icons_h = if status_icon == ICON_FORK { ui.scale(TEXT_BODY) } else { ui.scale(TEXT_SMALL) };
                                ui.text(status_icon, TextDecl { font: Icons, colour: icon_colour, h: confirmation_icons_h, wrap: Wrap::None, align: AlignX::Center,  ..TextDecl });
                            }
                        }
                        if clicked && !memo_pressed {
                            let (cx, cy, ok) = viz.pos_at_height(tx_chain_h);
                            if ok {
                                viz.camera_x = cx;
                                viz.camera_y = cy;
                                viz.zoom = 2.0;
                                viz.follow_tip = false;
                            }
                        }
                    }

                    // culling postamble spacer
                    let _ = elem().decl(Decl { height: Sizing::Fixed(culled_post_n as f32 * transaction_element_height), ..Decl });
                }
            }
        }
        ui.scroll_container_end(data, padding, id, clip, scroll, content_h, viewport_h, max);
    }

    ui.nav_skip = false;
}

pub fn ui_colour_chip(ui: &mut Context, h: f32, colour: (u8, u8, u8, u8), is_hovered: bool, icon: &'static str, icon_colour: (u8, u8, u8, u8)) {
    let chip_decl = Decl { width: fixed!(h), height: fixed!(h), radius: ui.scale(4.0).dup4(), align: Center, colour, ..Decl };
    if is_hovered {
        // @Todo: @Refactor @Duplicate.
        if let _ = elem().decl(Decl { colour: WHITE, padding: ui.scale(2.0).dup4(), ..chip_decl }) {
            if let _ = elem().decl(Decl { width: grow!(), height: grow!(), radius: ui.scale(3.0).dup4(), ..chip_decl }) {
                if icon != "" {
                    ui.text(icon, TextDecl { font: Icons, h: (h * 0.5).floor(), colour: icon_colour, align: AlignX::Left, ..TextDecl });
                }
            }
        };
    } else {
        // @Todo: @Refactor @Duplicate.
        if let _ = elem().decl(chip_decl) {
            if icon != "" {
                ui.text(icon, TextDecl { font: Icons, h: (h * 0.5).floor(), colour: icon_colour, align: AlignX::Left, ..TextDecl });
            }
        }
    }

}

pub fn ui_right_pane(ui: &mut Context,
                 wallet_state: Arc<Mutex<WalletState>>,
                 viz: &mut VizState,
                 data: &mut UiData,
                 child_gap: f32,
                 padding: (f32, f32, f32, f32),
                 radius:  (f32, f32, f32, f32),
                 dummy_1: &mut Id,
                 dummy_2: &mut Id) {

    let bft_status = &viz.bft_recency_status;
    // Finalizers signed two blocks at one height. BFT keeps running on the block this node
    // decided, so nothing else would show it.
    for conflict in &bft_status.conflicts {
        ui.text(
            frame_strf!(data, "CONFLICTING BFT QUORUM at height {}: finalizers signed two blocks there; see the node log", conflict.height),
            TextDecl { font: Mono, h: ui.scale(16.0), colour: crate::style::RED, wrap: Wrap::None, align: AlignX::Left, ..TextDecl },
        );
    }
    let terminated_finalizers = &viz.terminated_finalizer_ids;
    // ui.text(frame_strf!(data, "BFT recency: {bft_recency:#?}"), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Center, ..TextDecl });

    // @TODO: MAKE THESE NOT USE TABS, JUST USE HEADERS
    let mut tab_id_faucet = Id::default();
    let mut tab_id_roster = Id::default();

    let (mut filters, wallet_is_init, mut bft_roster) = {
        let state = wallet_state.lock().unwrap();

        (state.filters, state.wallet_is_init, state.roster.clone())
    };

    let mut filters_modified = true;

    // Terminated (blacklisted) finalizers sink to the bottom; within each group,
    // sort by voting power descending as before.
    let by_power = |member: &WalletRosterMember| {
        (
            terminated_finalizers.contains(&member.pub_key),
            std::cmp::Reverse(member.voting_power),
        )
    };
    bft_roster.sort_by_key(&by_power);
    let mut bc_roster = viz.bc_tip_roster.clone();
    bc_roster.sort_by_key(&by_power);

    // id() folds in the parent element, so the tab id has to be taken inside the bar
    // and compared against that same value. Hashing "BC Tip" out here would not match.
    let mut bc_tip_tab = Id::default();
    if let _ = elem().decl(Decl {
        id: id("Finalizers Tab Bar"),
        child_gap,
        width: percent!(1.0),
        height: fit!(),
        align: Center,
        ..Decl
    }) {
        let tab_radius = (0.0, radius.1, radius.2, radius.3);
        tab_id_roster = ui.tab_ex(tab_radius, padding, dummy_1, id("Finalizers"), frame_strf!(data, "Finalizers ({})", bft_roster.len()));
        bc_tip_tab = id("BC Tip");
        let _ = ui.tab_ex(tab_radius, padding, dummy_1, bc_tip_tab, frame_strf!(data, "BC Tip ({})", bc_roster.len()));
    }
    // Finalizers is the BFT roster (the set the BFT machine is using). BC Tip is the
    // stake at the current PoW tip, and the fat-pointer signatures that tip block carries.
    let showing_bc_tip = bc_tip_tab != Id::default() && *dummy_1 == bc_tip_tab;
    let roster = if showing_bc_tip { bc_roster } else { bft_roster };
    let tip_signers: &[PubKeyID] = if showing_bc_tip { &viz.bc_tip_signers } else { &viz.pos_tip_signers };
    let signer_noun = if showing_bc_tip { "PoW tip" } else { "PoS tip" };
    if let _ = elem().decl(Decl {
        id: id("Finalizers Contents"),
        padding: (padding.0, padding.1, 0.0, padding.3), child_gap,
        radius: (0.0, 0.0, 0.0, radius.3),
        colour: PANE_COL,
        direction: TopToBottom,
        width: percent!(1.0),
        height: grow!(),
        ..Decl
    }) {


        let button_ex = |ui: &mut Context, label, act_on_press, enabled: bool| {
            let id = id(label);
            let (clicked, colour, text_colour) = ui.button_ex(act_on_press, BUTTON_GREY, id, enabled, CursorIcon::Default);
            if let _ = elem().decl(Decl {
                id,
                child_gap,
                align: Center,
                direction: TopToBottom,
                width: fit!(),
                height: fit!(),
                ..Decl
            }) {
                let radius = ui.scale(24.0);

                // Button
                if let _ = elem().decl(Decl {
                    colour,
                    padding,
                    child_gap,
                    radius: radius.dup4(),
                    align: Center,
                    width:  fit!(ui.scale(192.0)),
                    height: fit!(radius * 2.0),
                    ..Decl
                }) {
                    let h = ui.scale(TEXT_BODY);
                    ui.text(label, TextDecl { h, colour: text_colour, align: AlignX::Center, ..TextDecl });
                }
            }

            clicked
        };

        let clickable_icon = |ui: &mut Context, id, icon, enabled| {

            let (clicked, colour, _) = ui.button_ex(false, (0xcc, 0xcc, 0xcc, 0xff) /* @todo colors */, id, enabled, CursorIcon::Pointer);
            if let _ = elem().decl(Decl {
                id,
                child_gap,
                align: Center,
                direction: TopToBottom,
                width: fit!(),
                height: fit!(),
                ..Decl
            }) {
                ui.text(icon, TextDecl { font: Icons, colour, h: ui.scale(TEXT_HEADING), align: AlignX::Center, ..TextDecl });
            }

            clicked
        };


        // The person's own finalizer first: its identity on one line with the button that
        // copies it, then the two things to do about it, side by side. The list below gets
        // every pixel these do not need.
        let inner_w = ui.right_pane_px - ui.scale(8.0) - 2.0 * padding.0;
        if let _ = elem().decl(Decl {
            id: id("Finalizers Buttons"),
            child_gap: ui.scale(8.0),
            direction: TopToBottom,
            width: percent!(1.0),
            height: fit!(),
            ..Decl
        }) {
            let recv_address = wallet::TENDERLINK_ADDRESS.lock().unwrap().filter(|address| address.verify()).map(|address| address.encode());

            let identity_row_id = id("Your Finalizer Identity");
            if let _ = elem().decl(Decl {
                id: identity_row_id,
                child_gap: ui.scale(8.0),
                direction: LeftToRight,
                align: Left,
                width: grow!(),
                height: fit!(),
                ..Decl
            }) {
                let copy_w = ui.scale(64.0);
                if let _ = elem().decl(Decl { direction: TopToBottom, child_gap: ui.scale(2.0), width: grow!(), height: fit!(), ..Decl }) {
                    ui.text("Your finalizer identity", TextDecl { h: ui.scale(TEXT_SMALL), wrap: Wrap::None, colour: WHITE.mul(0.6), align: AlignX::Left, ..TextDecl });
                    let identity = recv_address.as_ref().map(|address| format!("{}..{}", &address[..14], &address[address.len()-10..]))
                        .unwrap_or_else(|| { let pk = wallet::TENDERLINK_PUBLIC_KEY.lock().unwrap().to_string(); format!("Unknown (pk {}..{})", &pk[..8], &pk[pk.len()-8..]) });
                    let identity = fit_text(ui, &identity, Mono, ui.scale(TEXT_BODY), inner_w - copy_w - ui.scale(8.0));
                    ui.text(frame_strf!(data, "{}", identity), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), wrap: Wrap::None, colour: WHITE, align: AlignX::Left, ..TextDecl });
                }
                let copy_id = id("Copy Identity");
                let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, copy_id, true, CursorIcon::Pointer);
                if let _ = elem().decl(Decl {
                    id: copy_id,
                    colour,
                    radius: ui.scale(BUTTON_H / 2.0).dup4(),
                    align: Center,
                    width: fixed!(copy_w),
                    height: fixed!(ui.scale(BUTTON_H)),
                    ..Decl
                }) {
                    ui.text("Copy", TextDecl { h: ui.scale(TEXT_BODY), colour: text_colour, align: AlignX::Center, ..TextDecl });
                }
                if clicked {
                    if let Some(address) = recv_address.as_ref() {
                        ui.input().send_to_clipboard(address);
                    } else {
                        ui.input().send_to_clipboard(&wallet::TENDERLINK_PUBLIC_KEY.lock().unwrap().to_string());
                    }
                }
                if ui.hovered(copy_id) {
                    set_tooltip_text!(data, "Copy your finalizer identity, for others to stake to.");
                }
            }

            //@TODO(Giovanni): Maybe lock behind a key-input (hold to open the popup)...
            if ui.hovered(identity_row_id) && !ui.hovered(id("Copy Identity")) {
                set_tooltip_text!(data, "BFT Details\n  Height: {}\n  Round: {}\n  Step: {}\n  \"Valid\" round: {}\n  \"Locked\" round: {}\n  Last checked: {}",
                    bft_status.my_height,
                    bft_status.my_round,
                    ["Proposal", "Prevote", "Precommit"][bft_status.my_step as usize],
                    bft_status.my_valid_round,
                    bft_status.my_locked_round,
                    chrono::DateTime::<chrono::Utc>::from_timestamp(bft_status.now_utc, 0).expect("recent Unix timestamp should be encodable as a UTC DateTime"),
                );
                data.tooltip_wrap = Wrap::None;
            }

            // Our own commission bank -> a bond on ourselves. Allowed at any height,
            // not just on Staking Day, so it is never gated on `is_staking_day`.
            let my_bank = bank_balance(&data.finalizer_banks, &wallet::TENDERLINK_PUBLIC_KEY.lock().unwrap());
            let pill = |ui: &mut Context, id: Id, label: &str, open: Option<bool>| -> bool {
                let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, id, true, CursorIcon::Pointer);
                if let _ = elem().decl(Decl {
                    id,
                    colour,
                    radius: ui.scale(BUTTON_H / 2.0).dup4(),
                    child_gap: ui.scale(6.0),
                    align: Center,
                    width: grow!(),
                    height: fixed!(ui.scale(BUTTON_H)),
                    ..Decl
                }) {
                    ui.text(label, TextDecl { h: ui.scale(TEXT_BODY), wrap: Wrap::None, colour: text_colour, align: AlignX::Center, ..TextDecl });
                    if let Some(open) = open {
                        ui.text(if open { ICON_UP_OPEN } else { ICON_DOWN_OPEN }, TextDecl { font: Icons, h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.6), align: AlignX::Center, ..TextDecl });
                    }
                }
                clicked
            };
            let finalizer_popup_id = id("Finalizer Popup Button");
            if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), width: grow!(), height: fit!(), ..Decl }) {
                if pill(ui, id("Convert Rewards"), "Convert Rewards", None) {
                    ui.modal = Modal::ConvertRewards;
                }
                if pill(ui, finalizer_popup_id, "Finalizer Filters", Some(filters.show_popup)) {
                    filters.show_popup = !filters.show_popup;
                }
            }
            if ui.hovered(id("Convert Rewards")) {
                set_tooltip_text!(data, "Commission bank: {} cTAZ. Convert it into a bond on your own finalizer.", str_from_ctaz(my_bank));
            }

            if filters.show_popup {
                let width = inner_w - 2.0 * ui.scale(10.0);
                let radius = ui.scale(BUTTON_H / 2.0);
                if let _ = elem().decl(Decl {
                    id: id("Finalizer Popup Container"),
                    colour: BUTTON_GREY,
                    child_gap: ui.scale(8.0),
                    padding: ui.scale(10.0).dup4(),
                    radius: ui.scale(12.0).dup4(),
                    align: Left,
                    direction: TopToBottom,
                    width: grow!(),
                    height: fit!(),
                    ..Decl
                }) {

                    ui.checkbox(id("Matches Height"), &mut filters.filter_height, "Voted at latest height", width);

                    if let _ = elem() {
                        let id = ui::id("Finalizer Status Container");
                        decl(Decl {
                            id,
                            width: grow!(),
                            height: fit!(radius * 2.0),
                            child_gap: ui.scale(8.0),
                            align: Left,
                            direction: LeftToRight,
                            radius: ui.scale(4.0).dup4(),
                            ..Decl
                        });

                        ui.text("Connected under", TextDecl { h: ui.scale(TEXT_BODY), wrap: Wrap::None, colour: WHITE, align: AlignX::Left, ..TextDecl });

                        let textbox_id = ui::id("Seconds since connected Textbox");
                        seed_seconds_textbox(&mut data.textboxes, textbox_id.id, filters.filter_seconds_since_connected);
                        let secs_string = ui.textbox(
                            data,
                            textbox_id,
                            "∞",
                            TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                        );
                        let textbox_state = data.textboxes.entry(textbox_id.id).or_default();
                        textbox_state.text_buf.retain(|c| (*c >= '0' && *c <= '9') || *c == '∞');
                        let len = textbox_state.text_buf.len();
                        textbox_state.selection.0 = textbox_state.selection.0.min(len); // @Todo: this is very likely not the best thing to do here
                        textbox_state.selection.1 = textbox_state.selection.1.min(len); // @Todo: this is very likely not the best thing to do here
                        let secs_str = secs_string.trim();
                        if let Ok(value) = secs_str.parse::<u32>(){
                            filters.filter_seconds_since_connected = value;
                        } else if secs_str.len() == 0 || secs_str == "∞" {
                            filters.filter_seconds_since_connected = 0;
                        }

                        ui.text("seconds ago", TextDecl { h: ui.scale(TEXT_BODY), wrap: Wrap::None, colour: WHITE, align: AlignX::Left, ..TextDecl });

                        if ui.hovered(id) {
                            set_tooltip_text!(data, "Set to 0/empty to ignore connection time");
                        }
                    }

                    if pill(ui, id("Copy finalizer data as JSON"), "Copy finalizer data as JSON", None) {
                        if let Some(recency) = wallet::get_tfl_recency_status_str() {
                            ui.input().send_to_clipboard(&recency);
                        }
                    }
                }
            }
        }

        // Terminated finalizers are excluded from the two summary bars above the list
        // (they still appear in the list itself, at the bottom with a cancel icon).
        let bar_roster: Vec<WalletRosterMember> = roster
            .iter()
            .filter(|member| !terminated_finalizers.contains(&member.pub_key))
            .cloned()
            .collect();

        let mut online_stake = 0u64;

        let mut total_stake = 0u64;
        for member in &bar_roster {
            total_stake += member.voting_power;

            if finalizer_is_online(member.pub_key, &bft_status, &filters){
                online_stake += member.voting_power;
            }
        }
        let offline_stake = total_stake - online_stake;

        /*@TODO(Giovanni) FILL THESEEEEEE WTH ACTUAL DATA*/
        let height = 3000;
        let seconds_since_connected = 300;
        /*-------------------------------------*/

        let online_offline_roster_members = [
        WalletRosterMember{
            pub_key:PubKeyID([0xAA;32]),
            voting_power:online_stake,
            txids:Vec::new(),
            finalizer_address: None,
        },
        WalletRosterMember{
            pub_key:PubKeyID([0xBB;32]),
            voting_power:offline_stake,
            txids:Vec::new(),
            finalizer_address: None,
        }];

        finalizer_ratio_bar(ui, data, bft_status, &online_offline_roster_members, total_stake, height, seconds_since_connected, &FinalizerFilters::default(), ui::id("Right Pane Ratio Bar 1"), false);

        finalizer_ratio_bar(ui, data, bft_status, &bar_roster, total_stake, height, seconds_since_connected, &filters, ui::id("Right Pane Ratio Bar 2"), true);

        // Who signed the fat pointer for the tab's tip. Chips share colours with the
        // roster below and light up when the matching roster member is hovered.
        if tip_signers.len() > 0 {
            let sig_row_id = id("Tip Signatures");
            if let _ = elem().decl(Decl {
                id: sig_row_id,
                child_gap: ui.scale(4.0),
                align: Left,
                width: percent!(1.0),
                height: fit!(),
                ..Decl
            }) {
                let n = tip_signers.len();
                ui.text(frame_strf!(data, "{} sig{} for {}", n, if n == 1 { "" } else { "s" }, signer_noun), TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.7), wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                for signer in tip_signers.iter().take(32) {
                    let pk = signer.0;
                    ui_colour_chip(ui, ui.scale(16.0), colour_from_hash(&pk, true), data.hovered_finalizer_pk.0 == pk, "", WHITE);
                }
            }
            if ui.hovered(sig_row_id) {
                if showing_bc_tip {
                    set_tooltip_text!(data, "Finalizers whose signatures are on the fat pointer the current PoW tip block carries.");
                } else {
                    set_tooltip_text!(data, "Finalizers whose signatures are on the fat pointer to the current BFT tip.");
                }
            }
        }

        let (id, mut clip, mut scroll, content_h, viewport_h, max) = ui.scroll_container(data, id("Finalizer Scroll Container"), 48.0);
        if roster.len() == 0 {
            clip = ClipMode::None;
            *scroll = 0.0;
        }
        let scroll = *scroll;
        ui.scroll_container_bgn(data, padding, child_gap * 0.5, id, clip, scroll, content_h, viewport_h, max);
        {

            if roster.is_empty() || (!showing_bc_tip && !wallet_is_init) {
                let h = ui.scale(TEXT_BODY);
                if let _ = elem().decl(Decl {
                    direction: TopToBottom,
                    width:  percent!(1.0),
                    height: percent!(1.0),
                    child_gap,
                    align:  Center,
                    ..Decl
                }) {
                    ui.text(ICON_EYE_OFF, TextDecl { font: Icons, colour: WHITE.mul(0.6), h: ui.scale(ICON_EMPTY), align: AlignX::Center, ..TextDecl });
                    let (text, font) = if !showing_bc_tip && !wallet_is_init {
                        (animated_loading_icon(ui), FontKind::Icons)
                    } else {
                        ("There are no finalizers yet.", FontKind::Normal)
                    };
                    ui.text(text, TextDecl { colour: WHITE.mul(0.6), h, align: AlignX::Center, font, ..TextDecl });
                }
            }
            else {
                // A row's width, from the pane's: its divider, the pane's padding, the list's
                // left padding and its scroll bar.
                let row_w = ui.right_pane_px - ui.scale(8.0) - 2.0 * padding.0 - padding.0 - ui.scale(SCROLLBAR_W);
                let copy_w = ui.scale(TEXT_HEADING);
                let state = wallet_state.lock().unwrap();

                for (index, member) in roster.iter().enumerate() {
                    if index > 0 { // separator
                        let colour = {
                            let mut col = TRANSACTION_HISTORY_CONTAINER_COL;
                            col = col.hsva();
                            col.2 = col.2.mul(1.5).min(255);
                            col.rgba()
                        };

                        let _ = elem().decl(Decl { colour, height: fixed!(ui.scale(2.0)), width: percent!(1.0), ..Decl });
                    }

                    let (address_prefix, address_label, address_to_copy, address_tooltip) = roster_member_identity(member);
                    let finalizer_status = get_finalizer_status(bft_status, member.pub_key);
                    let roster_member_id =  id_index("Roster Member", index as u32);
                    if let _ = elem().decl(Decl {
                        id: roster_member_id,
                        padding: (ui.scale(4.0), ui.scale(4.0), 0.0, 0.0),
                        child_gap: ui.scale(8.0),
                        height: fixed!(ui.scale(ROSTER_ROW_H)),
                        width: percent!(1.0),
                        direction: LeftToRight,
                        align: Left,
                        ..Decl
                    }) {
                        let is_terminated = terminated_finalizers.contains(&member.pub_key);
                        let is_online = if is_terminated {
                            false
                        } else if let Some(f) = finalizer_status {
                            finalizer_is_online_ex(&f, &bft_status, &filters)
                        } else {
                            false
                        };

                        let (text_colour, icon) = if is_terminated {
                            // Terminated by a slashfork: show a cancel (X) icon instead of wifi.
                            (WHITE.mul(0.5), ICON_CANCEL)
                        } else if is_online {
                            (WHITE, ICON_WIFI)
                        } else {
                            (WHITE.mul(0.5), ICON_ATTENTION_1)
                        };

                        {
                            if clickable_icon(ui, id_index("Copy Button", index as u32), ICON_DOCS_1, true) {
                                ui.input().send_to_clipboard(&address_to_copy);
                            }
                        }

                        // finalizer colour token
                        let info_h = ui.scale(TEXT_BODY);
                        let chip_h = ui.scale(24.0);
                        ui_colour_chip(ui, chip_h, colour_from_hash(&member.pub_key.0, is_online), data.hovered_finalizer_pk == member.pub_key, icon, text_colour);

                        // info
                        // The row's width less its copy icon, colour chip, gaps and padding.
                        let prefix_w = if address_prefix.is_empty() { 0.0 } else { let h = ui.scale(TEXT_SMALL); ui.draw().measure_text_line(Mono, h, address_prefix) };
                        let label_w = row_w - ui.scale(8.0) - copy_w - chip_h - 2.0 * ui.scale(8.0) - prefix_w;
                        let address_label = fit_text(ui, &address_label, Mono, info_h, label_w);
                        if let _ = elem().decl(Decl {
                            id: id_index("Roster Member Info", index as u32),
                            height: fit!(),
                            width: grow!(),
                            direction: LeftToRight,
                            align: Left,
                            ..Decl
                        }) {
                            if !address_prefix.is_empty() {
                                ui.text(frame_strf!(data, "{}", address_prefix), TextDecl { font: Mono, colour: text_colour.mul(0.7), h: ui.scale(TEXT_SMALL), wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                            }
                            ui.text(frame_strf!(data, "{}", address_label), TextDecl { font: Mono, colour: text_colour, h: info_h, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                        }
                    }

                    if ui.hovered(roster_member_id) {
                        data.hovered_finalizer_pk = member.pub_key;
                        let pct = (member.voting_power as f32 / total_stake as f32) * 100.0;

                        if let Some(finalizer_status) = finalizer_status {
                            let  no_votes_across_all_round_in_this_height = finalizer_status.no_yes_votes_in_my_height[0][0] + finalizer_status.no_yes_votes_in_my_height[1][0];
                            let yes_votes_across_all_round_in_this_height = finalizer_status.no_yes_votes_in_my_height[0][1] + finalizer_status.no_yes_votes_in_my_height[1][1];
                            let highest_round_this_finalizer_voted        = finalizer_status.highest_round_vote;
                            // finalizer_status.last_seen_new_info_utc;     // "\n  Time Last Info Seen: {}"

                            let last_connected = if let Some(last_direct_connection_utc) = finalizer_status.last_direct_connection_utc {
                                let seconds_ago = bft_status.now_utc - last_direct_connection_utc;
                                format!("Last Connected: {} second{} ago ({})",
                                        seconds_ago,
                                        if seconds_ago == 1 { "" } else { "s" },
                                        chrono::DateTime::<chrono::Utc>::from_timestamp(last_direct_connection_utc, 0).expect("recent Unix timestamp should be encodable as a UTC DateTime"),
                                )
                            } else {
                                format!("Never connected to this finalizer during this session")
                            };

                            let bank = bank_balance(&data.finalizer_banks, &member.pub_key);
                            set_tooltip_text!(data,
                                              std::concat!("{}:\n",
                                                           "  {:.2}% of stake\n",
                                                           "  Commission bank: {} cTAZ\n",
                                                           "  No  Votes Across All Rounds In This Height: {}\n",
                                                           "  Yes Votes Across All Rounds In This Height: {}\n",
                                                           "  Highest Round This Finalizer Voted (Untrusted): {}\n",
                                                           "  {}"),
                                              address_tooltip,
                                              pct,
                                              str_from_ctaz(bank),
                                              no_votes_across_all_round_in_this_height,
                                              yes_votes_across_all_round_in_this_height,
                                              highest_round_this_finalizer_voted,
                                              last_connected,
                            );
                            data.tooltip_wrap = Wrap::None;
                            data.tooltip_font = Mono;
                        } else {
                            let bank = bank_balance(&data.finalizer_banks, &member.pub_key);
                            set_tooltip_text!(data, "{}:\n  {:.2}% of stake\n  Commission bank: {} cTAZ", address_tooltip, pct, str_from_ctaz(bank));
                        }
                    }
                }
            }
        }
        ui.scroll_container_end(data, padding, id, clip, scroll, content_h, viewport_h, max);

    }
    // spacer
    if let _ = elem().decl(Decl { width: grow!(), height: fixed!(child_gap), ..Default::default() }) {}

    // The faucet in one row: what it is and how far it has mined on the left, its one
    // action on the right. It held a whole tab bar and a centred button before, and the
    // roster above needs that height more.
    if let _ = elem().decl(Decl {
        id: id("Faucet Contents"),
        padding, child_gap,
        radius,
        colour: PANE_COL,
        direction: LeftToRight,
        align: Left,
        width: percent!(1.0),
        height: fit!(),
        ..Decl
    }) {
        if let _ = elem().decl(Decl { direction: TopToBottom, child_gap: ui.scale(2.0), width: grow!(), height: fit!(), ..Decl }) {
            ui.text("Faucet", TextDecl { h: ui.scale(TEXT_BODY), wrap: Wrap::None, colour: WHITE, align: AlignX::Left, ..TextDecl });
            ui.text(frame_strf!(data, "Seen to height {}", &wallet_state.lock().unwrap().miner_seen_h), TextDecl { h: ui.scale(TEXT_SMALL), wrap: Wrap::None, colour: WHITE.mul(0.6), align: AlignX::Left, ..TextDecl });
        }

        let miner_shielded_spendable_funds = wallet_state.lock().unwrap().miner_shielded_spendable_funds;
        let can = miner_shielded_spendable_funds > (ONE_cTAZ * 501 / 100);
        let waiting = wallet_state.lock().unwrap().waiting_for_faucet;
        let enabled = can && !waiting;

        // "Receiving..." is the history's word for a receive not yet in a block, where this one
        // shows too. The button keeps the wider label's width, so it does not move under the
        // pointer that pressed it.
        let (idle_label, busy_label) = ("Receive cTAZ", "Receiving...");
        let label = if waiting { busy_label } else { idle_label };
        let text_h = ui.scale(TEXT_BODY);
        let label_w = ui.draw().measure_text_line(FontKind::Normal, text_h, idle_label)
            .max(ui.draw().measure_text_line(FontKind::Normal, text_h, busy_label));
        let id = id(idle_label);
        let (clicked, colour, text_colour) = ui.button_ex(false, BUTTON_GREY, id, enabled, CursorIcon::Pointer);
        if let _ = elem().decl(Decl {
            id,
            colour,
            radius: ui.scale(BUTTON_H / 2.0).dup4(),
            align: Center,
            width: fixed!(label_w.ceil() + 2.0 * ui.scale(16.0)),
            height: fixed!(ui.scale(BUTTON_H)),
            ..Decl
        }) {
            ui.text(label, TextDecl { h: text_h, wrap: Wrap::None, colour: text_colour, align: AlignX::Center, ..TextDecl });
        }
        if clicked {
            wallet_state.lock().unwrap().request_from_faucet();
        }
        if waiting && ui.hovered(id) {
            set_tooltip_text!(data, "The faucet is sending you cTAZ. Your history lists it as Receiving... until a block holds it.");
        } else if !can && ui.hovered(id) {
            set_tooltip_text!(data, "The faucet is mining more funds.");
        }
    }
    if filters_modified{
        wallet_state.lock().unwrap().filters = filters;
    }
}

fn animated_loading_icon(ui: &Context) -> &str {
    let timer = (ui.tx_loading_animation_timer * 3.0) as usize;
    [ICON_DOT, ICON_DOT_2, ICON_DOT_3][timer % 3]
}

/// How much one press of Ctrl+equal zooms the interface in.
pub const ZOOM_STEP: f32 = 1.0 + 1.0 / 8.0;

/// Ctrl+equal and Ctrl+minus step the interface's zoom, and Ctrl+0 puts it back. The frame
/// loop calls this before it works out `scale`, so that everything the frame of the press
/// lays out and draws, the panes' widths included, is at the new zoom.
pub fn take_zoom_keys(ui: &mut Context) {
    const MIN_ZOOM: f32 = 0.5;
    const MAX_ZOOM: f32 = 1.75; // @Todo: @PreventOverflowOnZoom

    if ui.input().key_held(KEY_LEFTCTRL) || ui.input().key_held(KEY_RIGHTCTRL) {
        if ui.input().key_pressed(KEY_EQUAL) {
            let new_zoom = ui.zoom * ZOOM_STEP;
            if new_zoom <= MAX_ZOOM {
                ui.zoom = new_zoom;
            }
        }
        if ui.input().key_pressed(KEY_MINUS) {
            let new_zoom = ui.zoom / ZOOM_STEP;
            if new_zoom >= MIN_ZOOM {
                ui.zoom = new_zoom;
            }
        }
        if ui.input().key_pressed(KEY_0) {
            ui.zoom = 1.0f32;
        }
    }
    // Reset instead of clamp, so the zoom never leaves the grid of its steps.
    if !(MIN_ZOOM..=MAX_ZOOM).contains(&ui.zoom) {
        ui.zoom = 1.0f32;
    }
}

/// Moves a held divider's pane and sets `left_pane_px` and `right_pane_px` for this frame.
/// The block map is drawn before the layout and reads these too, so this runs before both;
/// running it twice in a frame gives the same widths.
pub fn resolve_pane_widths(ui: &mut Context) {
    let window_w = ui.draw().window_width as f32;
    let mouse_pos = (ui.input().mouse_pos().0 as f32, ui.input().mouse_pos().1 as f32);
    let mouse_held = ui.input().mouse_held(BTN_LEFT);
    let child_gap = ui.scale(12.0);
    let room = window_w - ui.scale(CENTRE_MIN_W) - 2.0 * child_gap;
    if ui.pane_drag != 0 && !mouse_held {
        ui.pane_drag = 0;
    }
    let mx = mouse_pos.0;
    if ui.pane_drag == 1 {
        let max = ui.scale(PANE_MAX).min(room - ui.right_pane_px).max(ui.scale(LEFT_PANE_MIN));
        ui.left_pane_width = (mx + ui.pane_drag_dx).clamp(ui.scale(LEFT_PANE_MIN), max) / ui.scale;
    }
    if ui.pane_drag == 2 {
        let max = ui.scale(PANE_MAX).min(room - ui.left_pane_px).max(ui.scale(RIGHT_PANE_MIN));
        ui.right_pane_width = (window_w - mx + ui.pane_drag_dx).clamp(ui.scale(RIGHT_PANE_MIN), max) / ui.scale;
    }

    // Where the window has too little room for both panes as they were left and the
    // block map's least width, each pane gives up the room it has above its own least
    // width, in proportion, so neither is crushed while the other stays wide.
    let (l_min, r_min) = (ui.scale(LEFT_PANE_MIN), ui.scale(RIGHT_PANE_MIN));
    let mut l = ui.scale(ui.left_pane_width).max(l_min);
    let mut r = ui.scale(ui.right_pane_width).max(r_min);
    let over = l + r - room;
    let slack = (l - l_min) + (r - r_min);
    if over > 0.0 && slack > 0.0 {
        let k = (over / slack).min(1.0);
        l -= (l - l_min) * k;
        r -= (r - r_min) * k;
    }
    ui.left_pane_px = l.floor();
    ui.right_pane_px = r.floor();
}

fn measure_layout_text(draw: &DrawCtx, string: &str, config: &clay::text::TextConfig) -> clay::math::Dimensions {
    let cache_key = (config.font_id as u32, config.font_size as u32, string.to_string());
    TEXT_MEASURE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 4096 { cache.clear(); }
        let w = cache.entry(cache_key).or_insert_with(|| {
            let font_kind = match config.font_id { 0 => FontKind::Normal, 1 => FontKind::Mono, 2 => FontKind::Icons, _ => todo!() };
            let h = config.font_size as f32;
            if h <= 0.0 || !h.is_normal() { return 0.0; }
            let h_norm = h.min(8192.0);
            if h_norm < 3.0 {
                let factor = match font_kind { FontKind::Normal => 1.0, FontKind::Mono => 4.0, FontKind::Icons => 2.0 };
                return (factor * h_norm * string.len() as f32) / 3.0;
            }
            let text_height_px = h_norm.floor() as usize;
            if let Some(&width) = draw.measure_cache.borrow().get(&MeasureKey { font_kind, text_height: text_height_px, text_content: string.to_string() }) {
                return width;
            }
            let (tracker, _) = draw._find_or_create_font_tracker(text_height_px, font_kind);
            let mut buf = UnicodeBuffer::new();
            buf.set_direction(rustybuzz::Direction::LeftToRight);
            buf.push_str(string);
            let shaped = shape(&tracker.cached_rusty_buzz, &[], buf);
            shaped.glyph_positions().iter().map(|g_pos| {
                let px_advance = ((g_pos.x_advance as f32 / tracker.units_per_em) * tracker.ppem).ceil() as usize;
                px_advance.min(1usize << tracker.glyph_row_shift)
            }).sum::<usize>() as f32
        });
        clay::math::Dimensions::new(*w, config.font_size as f32)
    })
}

fn layout_ui<'clay: 'render, 'render>(c: &mut clay::ClayLayoutScope<'clay, 'render, (), ()>, ui: &mut Context, wallet_state: Arc<Mutex<WalletState>>, data: &mut UiData, viz: &mut VizState, is_rendering: bool) -> bool {

    data.per_frame_strs.clear();

    let mut result = false;

    ui.cursor = CursorIcon::Default;
    if let Some(log) = ui.targets.as_mut() { log.clear(); }
    if let Some(log) = ui.boxes.as_mut() { log.clear(); }

    let shift_held = (ui.input().key_held(KEY_LEFTSHIFT)   || ui.input().key_held(KEY_RIGHTSHIFT));
    let ctrl_held  = (ui.input().key_held(KEY_LEFTCTRL) || ui.input().key_held(KEY_RIGHTCTRL));
    if ctrl_held && ui.input().key_pressed(KEY_J) {
        ui.modal = Modal::Jump;
        ui.focus_request = Some(JUMP_INPUT);
    }

    ui.capture = false;
    // let prev_nav_idx_to_id = ui.nav_idx_to_id.clone();
    ui.nav_id_to_idx.clear();
    ui.nav_idx_to_id.clear();

    let (window_w, window_h) = (ui.draw().window_width as f32, ui.draw().window_height as f32);
    let mouse_pos = (ui.input().mouse_pos().0 as f32, ui.input().mouse_pos().1 as f32);

    let child_gap = ui.scale(12.0);
    let padding = child_gap.dup4();

    let radius = ui.scale(12.0).dup4();

    data.tooltip_text.clear();

    resolve_pane_widths(ui);

    let setup = wallet_state.lock().unwrap().seed_setup.clone();
    if is_rendering { data.rendered_seed_setup = Some(std::mem::discriminant(&setup)); }
    if !matches!(setup, wallet::SeedSetup::Inactive) {
        ui.modal = Modal::None;
        ui.nav_skip = false;
        ui.capture = true;
        if let _ = elem().decl(Decl { width: grow!(), height: grow!(), colour: PANE_COL, align: Center, padding, ..Decl }) {
            if let _ = elem().decl(Decl { width: grow!(0.0, ui.scale(560.0)), height: fit!(), colour: MODAL_COL, radius, padding: ui.scale(24.0).dup4(), child_gap, direction: TopToBottom, ..Decl }) {
                ui.text("Set up your wallet", TextDecl { h: ui.scale(TEXT_HEADING), ..TextDecl });
                let input = id("Private seed phrase");
                let waiting = matches!(setup, wallet::SeedSetup::Waiting { .. });
                let empty = data.textboxes.get(&input.id).is_none_or(|field| field.text_buf.iter().all(|c| c.is_whitespace()));
                let generate = modal_action_button(ui, padding, child_gap, "Generate new wallet", false, waiting && empty);
                let _ = elem().decl(Decl { width: grow!(), height: fixed!(ui.scale(1.0)), colour: BUTTON_GREY, ..Decl });

                ui.text("Or, restore a wallet with its 24-word English seed phrase.", TextDecl { h: ui.scale(TEXT_BODY), ..TextDecl });
                data.seed_field = Some(input.id);
                if !data.textboxes.contains_key(&input.id) { ui.nav_id = input.id; ui.nav_enable = true; }
                let phrase = ui.textbox_inner(data, input, "Type or paste your seed phrase", TextDecl { h: ui.scale(TEXT_BODY), ..TextDecl }, SEED_PHRASE_LINES);
                let entropy = wallet::entropy_from_phrase(&phrase);
                let words = phrase.split_whitespace().count();
                let status = match entropy {
                    Err(error) if words >= 24 => error,
                    _ => frame_strf!(data, "{words} of 24 words"),
                };
                let restore = {
                    let mut actions = elem();
                    actions.decl(Decl { width: grow!(), height: fit!(), direction: TopToBottom, align: Right, child_gap, ..Decl });
                    ui.text(status, TextDecl { h: ui.scale(TEXT_BODY), align: AlignX::Right, ..TextDecl });
                    modal_action_button(ui, padding, child_gap, "Restore wallet", false, waiting && entropy.is_ok())
                        || (ui.nav_id == input.id && ui.input().key_pressed(KEY_ENTER))
                };
                let chosen = if generate && words == 0 { Some(wallet::generate_wallet_entropy()) } else if restore { entropy.ok() } else { None };
                if let wallet::SeedSetup::Waiting { reply, error } = setup {
                    if !error.is_empty() { ui.text(data.frame_str(&error), TextDecl { h: ui.scale(TEXT_BODY), ..TextDecl }); }
                    if let Some(bytes) = chosen {
                        let mut state = wallet_state.lock().unwrap();
                        if reply.try_send(bytes).is_ok() { state.seed_setup = wallet::SeedSetup::Saving; }
                    }
                } else {
                    ui.text("Saving wallet…", TextDecl { h: ui.scale(TEXT_BODY), ..TextDecl });
                }
            }
        }
    } else if let _ = elem().decl(Decl {
        id: id("Main"),
        padding: (0.0, 0.0, padding.2, padding.3), child_gap,
        width: grow!(),
        height: grow!(),
        ..Decl
    }) {

        if let Some(field) = data.seed_field.take() { data.textboxes.remove(&field); }
        let pane_pct_left  = fixed!(ui.left_pane_px);
        let pane_pct_right = fixed!(ui.right_pane_px);

        if let _ = elem().decl(Decl {
            width: pane_pct_left,
            height: grow!(),
            direction: LeftToRight,
            clip: ClipX,
            ..Decl
        }) {
            if let _elem = elem().decl(Decl {
                id: id("Left Pane"),
                direction: TopToBottom,
                width: grow!(),
                height: grow!(),
                ..Decl
            }) {
                let id = _elem.decl.id;
                if ui.hovered(id) { ui.capture = true; }
                let mut pane_tab_l = ui.pane_tab_l;
                ui_left_pane(ui, wallet_state.clone(), data, viz, child_gap, padding, radius, &mut pane_tab_l);
                ui.pane_tab_l = pane_tab_l;
            }
            let left_div_id = id("Left Pane Divider");
            let div_w = ui.scale(8.0);
            let div_hover = ui.hovered_raw(left_div_id);
            ui.log_target(left_div_id, true, true, "Left Pane Divider");
            if div_hover || ui.mouse_pressed_id == left_div_id {
                ui.cursor = CursorIcon::EwResize;
            }
            if div_hover && ui.input().mouse_pressed(BTN_LEFT) {
                ui.mouse_pressed_id = left_div_id;
                ui.pane_drag = 1;
                ui.pane_drag_dx = ui.left_pane_px - mouse_pos.0;
            }
            let div_col = if div_hover || ui.mouse_pressed_id == left_div_id {
                (0x60, 0x60, 0x60, 0xff)
            } else {
                (0x00, 0x00, 0x00, 0x00)
            };
            let _ = elem().decl(Decl {
                id: left_div_id,
                width: fixed!(div_w),
                height: grow!(),
                colour: div_col,
                radius: (div_w / 2.0).dup4(),
                ..Decl
            });
        }

        // The PoW and PoS height strips are the columns at the block map's sides, and what the
        // block map holds goes in the column between them. The render walk below draws each strip
        // into the box its element gets.
        let height_strip = |ui: &Context, strip_id: Id| {
            if let _ = elem().decl(Decl {
                width: fixed!(ui.scale(HEIGHT_STRIP_W)),
                height: grow!(),
                padding: (0.0, 0.0, ui.scale(4.0), ui.scale(32.0)),
                ..Decl
            }) {
                // Capped at the window, as the block map is, for when what the panes hold
                // stretches the layout past the window's bottom.
                let max_h = (window_h - ui.scale(84.0)).max(0.0);
                let _ = elem().decl(Decl { id: strip_id, width: grow!(), height: grow!(0.0, max_h), ..Decl });
            }
        };
        if let _elem = elem().decl(Decl {
            id: id("Central Gap"),
            padding: (0.0, 0.0, padding.2, padding.3), child_gap,
            direction: LeftToRight,
            width: grow!(),
            height: grow!(),
            ..Decl
        }) {
            height_strip(ui, Id::CHAIN_MINIMAP_POW);
            if let _ = elem().decl(Decl {
                id: id("Block Map Column"),
                child_gap,
                direction: TopToBottom,
                width: grow!(),
                height: grow!(),
                ..Decl
            }) {
                if let _elem = elem().decl(Decl {
                    id: id("Readability Box"),
                    direction: LeftToRight,
                    align: Top,
                    width: grow!(),
                    height: fit!(),
                    ..Decl
                }) {
                    let _ = elem().decl(Decl { width: grow!(), ..Decl });

                    if let _ = elem().decl(Decl {
                        width: fit!(),
                        align: TopRight,
                        direction: TopToBottom,
                        child_gap: child_gap * 0.5,
                        ..Decl
                    }) {
                        let (wallets_sync_h, wallets_tip_h) = {
                            let state = wallet_state.lock().unwrap();
                            (state.wallets_sync_h, state.wallets_tip_h)
                        };
                        let pos_peer_count = viz.peer_strings.len();
                        let pow_peer_count = viz.pow_peer_count;
                        let behind = wallets_tip_h.saturating_sub(wallets_sync_h);
                        let sync_pct = if wallets_tip_h > 0 {
                            100.0 * (wallets_sync_h as f64 / wallets_tip_h as f64)
                        } else {
                            0.0
                        };
                        // let (health_label, health_colour, summary) = if peer_count == 0 {
                        //     ("Disconnected", (0xbf, 0x36, 0x39, 0xff), "No peers connected.")
                        // } else if wallets_tip_h > 0 && behind > 3 {
                        //     ("Syncing", (0xa8, 0x72, 0x13, 0xff), "Connected and catching up.")
                        // } else {
                        //     ("Healthy", (0x2d, 0x8a, 0x57, 0xff), "Connected and near chain tip.")
                        // };



                        let combo_id = id("Network Health Combo");
                        // Closed, the card is as wide as its controls need. Open, it widens to the details
                        // it drops down, and both keep that width while the window resizes until the room
                        // between the height strips is narrower. Each row fills the width from one left edge.
                        let base = BUTTON_GREY.mul(0.85);
                        let (net_activated, colour, _) = ui.button_ex(true, base, combo_id, true, CursorIcon::Pointer);
                        let net_open = ui.openable(data, combo_id, net_activated, false);
                        let between_strips = window_w - ui.left_pane_px - ui.right_pane_px - 4.0 * child_gap - 2.0 * ui.scale(HEIGHT_STRIP_W);
                        let card_w = ui.scale(296.0).min(between_strips).max(ui.scale(260.0));
                        // Opaque: `mul` also scales alpha, and the block map's text showed through.
                        let card_col = { let c = BUTTON_GREY.mul(0.90); (c.0, c.1, c.2, 0xff) };

                        if let _ = elem().decl(Decl {
                            colour: card_col,
                            radius: ui.scale(16.0).dup4(),
                            padding: ui.scale(10.0).dup4(),
                            direction: TopToBottom,
                            align: TopLeft,
                            child_gap: ui.scale(2.0),
                            width: fixed!(if net_open { card_w } else { ui.scale(240.0) }),
                            height: fit!(),
                            ..Decl
                        }) {
                            let mining_id = id("MINING");
                            let mut actively_mining = *wallet::GUI_ENABLE_MINE.lock().unwrap();
                            ui.checkbox_pill(mining_id, &mut actively_mining, "MINING", grow!());
                            *wallet::GUI_ENABLE_MINE.lock().unwrap() = actively_mining;

                            if let _ = elem().decl(Decl {
                                child_gap: ui.scale(8.0),
                                direction: LeftToRight,
                                align: Left,
                                width: grow!(),
                                height: fixed!(ui.scale(36.0)),
                                ..Decl
                            }) {
                                ui.nav_skip = true; // @Hack.
                                let mute_id = id("Mute Toggle");
                                let (clicked, colour, _) = ui.button_ex(true, BUTTON_GREY.mul(0.9), mute_id, true, CursorIcon::Pointer);
                                let icon = if ui.global_audio_volume > 0.01 { ICON_VOLUME_HIGH } else { ICON_VOLUME_OFF_1 };
                                if let _ = elem().decl(Decl {
                                    id: mute_id,
                                    colour,
                                    radius: ui.scale(16.0).dup4(),
                                    padding: (ui.scale(8.0), ui.scale(10.0), ui.scale(8.0), ui.scale(10.0)),
                                    child_gap,
                                    align: Left,
                                    direction: TopToBottom,
                                    width: fit!(),
                                    height: fit!(),
                                    ..Decl
                                }) {
                                    ui.text(icon, TextDecl { font: Icons, colour: WHITE.mul(0.95), h: ui.scale(TEXT_BODY), align: AlignX::Left, ..TextDecl });
                                }
                                if clicked {
                                    if ui.global_audio_volume > 0.01 {
                                        ui.unmuted_audio_volume = ui.global_audio_volume;
                                        ui.global_audio_volume = 0.0;
                                    } else {
                                        ui.global_audio_volume = if ui.unmuted_audio_volume > 0.01 { ui.unmuted_audio_volume } else { DEFAULT_AUDIO_VOLUME };
                                    }
                                }
                                ui.nav_skip = false; // @Hack.
                                ui.global_audio_volume = ui.slider(id("Volume Slider"), ui.global_audio_volume, true, grow!());
                                let volume_pct = (ui.global_audio_volume * 100.0).round() as u32;
                                if let _ = elem().decl(Decl {
                                    width: fixed!(ui.scale(42.0)),
                                    height: fit!(),
                                    padding: (0.0, ui.scale(10.0), 0.0, 0.0),
                                    ..Decl
                                }) {
                                    ui.text(frame_strf!(data, "{}%", volume_pct), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), align: AlignX::Right, colour: WHITE.mul(0.8), ..TextDecl });
                                }
                            }

                            if let _ = elem().decl(Decl {
                                id: combo_id,
                                colour,
                                radius: ui.scale(18.0).dup4(),
                                child_gap: ui.scale(8.0),
                                padding: ui.scale(10.0).dup4(),
                                direction: LeftToRight,
                                align: Left,
                                width: grow!(),
                                height: fixed!(ui.scale(36.0)),
                                ..Decl
                            }) {
                                ui.text("Network Info", TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.75), align: AlignX::Left, ..TextDecl });
                                let _ = elem().decl(Decl { width: grow!(), ..Decl });
                                ui.text(if net_open { ICON_UP_OPEN_1 } else { ICON_DOWN_OPEN }, TextDecl { font: Icons, h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.6), align: AlignX::Center, ..TextDecl });
                            }
                            if ui.hovered(combo_id) {
                                if net_open { set_tooltip_text!(data, "Click to collapse"); } else { set_tooltip_text!(data, "Click to expand"); }
                            }

                            if net_open {
                                if let _ = elem().decl(Decl {
                                    colour: card_col,
                                    radius: ui.scale(16.0).dup4(),
                                    padding: (ui.scale(12.0), ui.scale(16.0), ui.scale(12.0), ui.scale(16.0)),
                                    child_gap: ui.scale(10.0),
                                    direction: TopToBottom,
                                    width: fixed!(card_w),
                                    height: fit!(),
                                    align: TopRight,
                                    floating: Floating::Below(ui.scale(6.0)),
                                    ..Decl
                                }) {
                                    let row = |ui: &mut Context, data: &mut UiData, label: &str, value: &str| {
                                        if let _ = elem().decl(Decl {
                                            direction: LeftToRight,
                                            width: grow!(),
                                            height: fit!(),
                                            ..Decl
                                        }) {
                                            ui.text(label, TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.78), align: AlignX::Left, ..TextDecl });
                                            let _ = elem().decl(Decl { width: grow!(), ..Decl });
                                            ui.text(frame_strf!(data, "{}", value), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), align: AlignX::Right, ..TextDecl });
                                        }
                                    };

                                    let group_decl = Decl {
                                        colour: BUTTON_GREY.mul(0.72),
                                        radius: ui.scale(12.0).dup4(),
                                        padding: (ui.scale(10.0), ui.scale(12.0), ui.scale(10.0), ui.scale(12.0)),
                                        child_gap: ui.scale(6.0),
                                        direction: TopToBottom,
                                        width: grow!(),
                                        height: fit!(),
                                        ..Decl
                                    };
                                    let hdr_text_decl = TextDecl { h: ui.scale(TEXT_BODY), colour: WHITE.mul(0.70), align: AlignX::Left, ..TextDecl };

                                    if let _ = elem().decl(group_decl) {
                                        ui.text("Network", hdr_text_decl);
                                        row(ui, data, "PoS Height", &format!("{}", viz.bft_tip_height));
                                        row(ui, data, "PoW Height", &format!("{}", viz.bc_tip_height));
                                        row(ui, data, "PoW Finalized", &format!("{}", viz.bc_finalized_tip_height));
                                        row(ui, data, "BFT Peers", &format!("{}", pos_peer_count));
                                        row(ui, data, "PoW Peers", &format!("{}", pow_peer_count));
                                    }

                                    if let _ = elem().decl(group_decl) {
                                        ui.text("Wallet", hdr_text_decl);
                                        row(ui, data, "Wallet Sync", &format!("{}/{} ({:.1}%)", wallets_sync_h, wallets_tip_h, sync_pct));
                                        row(ui, data, "Blocks Behind Known PoW", &format!("{}", behind));
                                    }

                                    if let _ = elem().decl(group_decl) {
                                        ui.text("Pool Balances", hdr_text_decl);
                                        row(ui, data, "Ironwood", &format!("{}", viz.ironwood_pool_balance));
                                        row(ui, data, "Staking Bonded", &format!("{}", viz.staking_bonded_pool_balance));
                                        row(ui, data, "Staking Unbonded", &format!("{}", viz.staking_unbonded_pool_balance));
                                    }

                                    if let _ = elem().decl(group_decl) {
                                        ui.text(frame_strf!(data, "Mempool ({})", viz.mempool_tx_strings.len()), hdr_text_decl);
                                        let mono_text_decl = TextDecl { font: Mono, h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.85), wrap: Wrap::None, align: AlignX::Left, ..TextDecl };
                                        for tx_str in viz.mempool_tx_strings.iter().take(16) {
                                            ui.text(frame_strf!(data, "{}", tx_str), mono_text_decl);
                                        }
                                        if viz.mempool_tx_strings.len() > 16 {
                                            ui.text(frame_strf!(data, "... and {} more", viz.mempool_tx_strings.len() - 16), hdr_text_decl);
                                        }
                                    }

                                    if ui.debug {
                                        let pause_id = id("Pause Incoming Blocks");
                                        ui.checkbox_pill(pause_id, &mut viz.pause_incoming, "Pause Incoming Blocks", grow!());
                                        if ui.hovered(pause_id) {
                                            set_tooltip_text!(data, "Freeze the chain display so it can be inspected while the node keeps syncing.");
                                        }
                                    }

                                    if ui.debug {
                                        let bft_pause_id = id("Pause BFT Proposals");
                                        ui.checkbox_pill(bft_pause_id, &mut viz.bft_paused, "Pause BFT Proposals", grow!());
                                        if ui.hovered(bft_pause_id) {
                                            set_tooltip_text!(data, "Stop this node from proposing new BFT blocks.");
                                        }
                                    }

                                    if ui.debug && let _ = elem().decl(group_decl) {
                                        ui.text("Test Format", hdr_text_decl);

                                        let path_tb_id = ui::id("Test Format Path Textbox");
                                        let path_str = ui.textbox(
                                            data,
                                            path_tb_id,
                                            "blocks.zeccltf",
                                            TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, align: AlignX::Left, ..TextDecl },
                                        );
                                        let path = if path_str.trim().is_empty() { "blocks.zeccltf".to_string() } else { path_str.trim().to_string() };

                                        let tf_button = |ui: &mut Context, label: &str| -> bool {
                                            let button_id = id(label);
                                            let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, button_id, true, CursorIcon::Default);
                                            let radius = ui.scale(16.0);
                                            if ui.hovered(button_id) { ui.capture = true; }
                                            if let _ = elem().decl(Decl {
                                                id: button_id,
                                                colour,
                                                radius: radius.dup4(),
                                                align: Center,
                                                width:  fit!(ui.scale(150.0)),
                                                height: fit!(radius * 2.0),
                                                ..Decl
                                            }) {
                                                ui.text(label, TextDecl { h: ui.scale(TEXT_BODY), colour: text_colour, align: AlignX::Center, ..TextDecl });
                                            }
                                            clicked
                                        };

                                        if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), width: grow!(), height: fit!(), ..Decl }) {
                                            if tf_button(ui, "Load into zebra") {
                                                viz.load_instrs_path_pending = path.clone();
                                            }
                                            if tf_button(ui, "Serialize chains") {
                                                viz.serialize_instrs_path_pending = path.clone();
                                            }
                                        }

                                        // Viewing draws the file's blocks directly, without the node
                                        // accepting them, so states this node rejects by policy -- a best
                                        // chain forking below the finalized block, most of all -- can still
                                        // be looked at.
                                        if let _ = elem().decl(Decl { direction: LeftToRight, child_gap: ui.scale(8.0), width: grow!(), height: fit!(), ..Decl }) {
                                            if tf_button(ui, "View (no consensus)") {
                                                viz.view_instrs_path_pending = path.clone();
                                            }
                                            if viz.view_mode && tf_button(ui, "Back to live chain") {
                                                viz.view_exit_pending = true;
                                            }
                                        }

                                        if viz.view_mode {
                                            ui.text("Viewing a file: these blocks are drawn from it, not accepted by this node.",
                                                    TextDecl { h: ui.scale(TEXT_SMALL), colour: (244u8, 196u8, 94u8, 255u8), align: AlignX::Left, ..TextDecl });
                                        }

                                        if viz.instr_strings.len() > 0 {
                                            ui.text(frame_strf!(data, "{}/{} done, {} failed",
                                                viz.instr_done_n.min(viz.instr_strings.len()), viz.instr_strings.len(), viz.instr_failed.len()), hdr_text_decl);
                                            let done_colour   = (100u8, 220u8, 120u8, 255u8);
                                            let failed_colour = (235u8,  90u8,  90u8, 255u8);
                                            let todo_colour   = WHITE.mul(0.5);
                                            let first = viz.instr_done_n.saturating_sub(12).min(viz.instr_strings.len().saturating_sub(16));
                                            for (i, instr_str) in viz.instr_strings.iter().enumerate().skip(first).take(16) {
                                                let colour = if viz.instr_failed.iter().any(|(failed_i, _)| *failed_i == i) { failed_colour }
                                                             else if i < viz.instr_done_n { done_colour }
                                                             else { todo_colour };
                                                ui.text(frame_strf!(data, "{}", instr_str), TextDecl { font: Mono, h: ui.scale(TEXT_SMALL), colour, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                                            }
                                            for (_, failed_msg) in viz.instr_failed.iter().take(4) {
                                                ui.text(frame_strf!(data, "{}", failed_msg), TextDecl { font: Mono, h: ui.scale(TEXT_SMALL), colour: failed_colour, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });
                                            }
                                        }
                                    }

                                    let decl = TextDecl { h: ui.scale(TEXT_BODY), align: AlignX::Center, ..TextDecl };
                                    if ui.viz_op != InteractiveVizOp::None {
                                        ui.text(frame_strf!(data, "Visualizing op: {:?}", ui.viz_op), decl);
                                    }
                                    if ui.debug {
                                        for peer in &viz.peer_strings {
                                            ui.text(peer, decl);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // spacer
                if let _ = elem().decl(Decl { height: grow!(), ..Decl }) {}

                // "Jump To Height..." button, and the reset/follow-tip pill
                if let _ = elem().decl(Decl { direction: TopToBottom, align: Bottom, width: grow!(), child_gap, ..Decl }) {
                    {
                        let label = "Jump To Height...";
                        let id = id(label);
                        let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, id, true, CursorIcon::Default);
                        let radius = ui.scale(BUTTON_H / 2.0);

                        if ui.hovered(id) {
                            ui.capture = true;
                        }

                        if let _ = elem().decl(Decl {
                            id,
                            colour,
                            padding: (padding.0, padding.1, 0.0, 0.0),
                            radius: radius.dup4(),
                            align: Center,
                            width:  fit!(ui.scale(128.0)),
                            height: fixed!(radius * 2.0),
                            ..Decl
                        }) {
                            let button_text_h = ui.scale(TEXT_BODY);
                            ui.text(label, TextDecl { h: button_text_h, colour: text_colour, align: AlignX::Center, ..TextDecl });
                        }

                        if clicked {
                            ui.modal = Modal::Jump;
                            ui.focus_request = Some(JUMP_INPUT);
                        }
                    }

                    {
                        let reset_label = "Reset View";
                        let reset_id  = id(reset_label);
                        let follow_id = id("Follow Tip");

                        let reset_enabled = !viz.follow_tip && (viz.camera_x != 0.0 || viz.camera_y != viz.bc_tip_y || viz.zoom != 0.0);

                        let (reset_clicked, reset_colour, reset_text_colour) = ui.button_ex(
                            true, BUTTON_GREY, reset_id, reset_enabled, CursorIcon::Default);
                        let (follow_clicked, follow_colour, follow_text_colour) = ui.button_ex(
                            true, BUTTON_GREY.mul(if viz.follow_tip { 1.0 } else { 0.8 }), follow_id, true, CursorIcon::Default);

                        if ui.hovered(reset_id) || ui.hovered(follow_id) {
                            ui.capture = true;
                        }

                        let radius   = ui.scale(BUTTON_H / 2.0);
                        let seam     = ui.scale(2.0);
                        let follow_w = radius * 2.0;

                        // One pill split off-centre: the wide left half resets the camera, the square
                        // right half locks it to the tip. The container's own colour is visible only as
                        // the seam between the two halves. The rounded-rectangle rasterizer mirrors corners
                        // left-to-right, so each half names the corners opposite the ones it rounds.
                        if let _ = elem().decl(Decl {
                            colour: BUTTON_GREY.mul(0.45),
                            child_gap: seam,
                            radius: radius.dup4(),
                            direction: LeftToRight,
                            align: Center,
                            width:  fit!(ui.scale(128.0)),
                            height: fixed!(radius * 2.0),
                            ..Decl
                        }) {
                            if let _ = elem().decl(Decl {
                                id: reset_id,
                                colour: reset_colour,
                                padding: (padding.0, padding.1, 0.0, 0.0),
                                radius: (0.0, radius, 0.0, radius),
                                align: Center,
                                width:  grow!(),
                                height: grow!(),
                                ..Decl
                            }) {
                                let button_text_h = ui.scale(TEXT_BODY);
                                ui.text(reset_label, TextDecl { h: button_text_h, colour: reset_text_colour, align: AlignX::Center, ..TextDecl });
                            }

                            if let _ = elem().decl(Decl {
                                id: follow_id,
                                colour: follow_colour,
                                radius: (radius, 0.0, radius, 0.0),
                                align: Center,
                                width:  fixed!(follow_w),
                                height: grow!(),
                                ..Decl
                            }) {
                                if ui.hovered(follow_id) {
                                    set_tooltip_text!(data, "{}", if viz.follow_tip { "Following the chain tip" } else { "Not following the chain tip" });
                                }

                                let icon = if viz.follow_tip { ICON_LOCK_1 } else { ICON_LOCK_OPEN_1 };
                                ui.text(icon, TextDecl { font: Icons, h: ui.scale(TEXT_BODY), colour: follow_text_colour, align: AlignX::Center, ..TextDecl });
                            }
                        }

                        if reset_clicked {
                            viz.camera_x = 0.0;
                            viz.camera_y = viz.bc_tip_y;
                            viz.zoom = 0.0;
                        }

                        if follow_clicked {
                            viz.follow_tip = !viz.follow_tip;
                        }
                    }
                }
            }
            height_strip(ui, Id::CHAIN_MINIMAP_POS);
        }

        if let _ = elem().decl(Decl {
            width: pane_pct_right,
            height: grow!(),
            direction: LeftToRight,
            clip: ClipX,
            ..Decl
        }) {
            let right_div_id = id("Right Pane Divider");
            let right_div_w = ui.scale(8.0);
            let right_div_hover = ui.hovered_raw(right_div_id);
            ui.log_target(right_div_id, true, true, "Right Pane Divider");
            if right_div_hover || ui.mouse_pressed_id == right_div_id {
                ui.cursor = CursorIcon::EwResize;
            }
            if right_div_hover && ui.input().mouse_pressed(BTN_LEFT) {
                ui.mouse_pressed_id = right_div_id;
                ui.pane_drag = 2;
                ui.pane_drag_dx = ui.right_pane_px - (window_w - mouse_pos.0);
            }
            let right_div_col = if right_div_hover || ui.mouse_pressed_id == right_div_id {
                (0x60, 0x60, 0x60, 0xff)
            } else {
                (0x00, 0x00, 0x00, 0x00)
            };
            let _ = elem().decl(Decl {
                id: right_div_id,
                width: fixed!(right_div_w),
                height: grow!(),
                colour: right_div_col,
                radius: (right_div_w / 2.0).dup4(),
                ..Decl
            });

            if let _elem = elem().decl(Decl {
                id: id("Right Pane"),
                direction: TopToBottom,
                width: grow!(),
                height: grow!(),
                ..Decl
            }) {
                let id = _elem.decl.id;
                if ui.hovered(id) { ui.capture = true; }
                let mut dummy_1 = ui.dummy_1;
                let mut dummy_2 = ui.dummy_2;
                ui_right_pane(ui, wallet_state.clone(), viz, data, child_gap, padding, radius, &mut dummy_1, &mut dummy_2);
                ui.dummy_1 = dummy_1;
                ui.dummy_2 = dummy_2;
            }
        }
    }

    if viz.inspecting_block_hash != BlockId::None {
        let inspect_outer_id = id("Block Inspector Outer");
        let scroll_id = id("Block Inspector Scroll");
        let resize_id = id("Block Inspector Resize");
        let (scroll_id, clip, scroll, content_h, viewport_h, max) = ui.scroll_container(data, scroll_id, 0.0);
        let scroll = *scroll;

        if ui.hovered(inspect_outer_id) {
            ui.capture = true;
        }

        let window_w = ui.draw().window_width as f32;
        let window_h = ui.draw().window_height as f32;
        let edge = ui.scale(INSPECTOR_EDGE);
        let (mut inspector_w, mut inspector_h) = if ui.block_inspector_size.0 > 0.0 {
            (ui.scale(ui.block_inspector_size.0).min(window_w - 2.0 * edge), ui.scale(ui.block_inspector_size.1).min(window_h - 2.0 * edge))
        } else {
            (ui.scale(INSPECTOR_W).min(window_w * 0.45), ui.scale(INSPECTOR_H).min(window_h * 0.6))
        };
        // The clamp to the window pushes the inspector up and left of its block, and would let
        // it slide back as it is made smaller. So from the press of its grip on, it keeps the
        // place it had from that block.
        let (block_x, block_y) = (viz.inspecting_block_screen_x, viz.inspecting_block_screen_y);
        let (offset_x, offset_y) = match ui.block_inspector_offset {
            Some((hash, x, y)) if hash == viz.inspecting_block_hash => (ui.scale(x), ui.scale(y)),
            _ => ui.scale(INSPECTOR_OFFSET).dup2(),
        };
        let inspector_x = (block_x + offset_x).min(window_w - inspector_w - edge).max(edge).round();
        let inspector_y = (block_y + offset_y).min(window_h - inspector_h - edge).max(edge).round();

        // The size stays within what fits right of and below where the inspector is now, so
        // that the clamp to the window never moves it while it is being resized.
        if ui.mouse_pressed_id == resize_id && ui.input().mouse_held(BTN_LEFT) {
            let (mx, my) = ui.input().mouse_pos();
            let (min_w, min_h) = (ui.scale(INSPECTOR_MIN_W), ui.scale(INSPECTOR_MIN_H));
            inspector_w = (mx as f32 + ui.block_inspector_grab.0 - inspector_x).clamp(min_w, (window_w - edge - inspector_x).max(min_w));
            inspector_h = (my as f32 + ui.block_inspector_grab.1 - inspector_y).clamp(min_h, (window_h - edge - inspector_y).max(min_h));
            ui.block_inspector_size = (inspector_w / ui.scale, inspector_h / ui.scale);
        }

        let resize_hover = ui.hovered_raw(resize_id);
        ui.log_target(resize_id, true, true, "Block Inspector Resize");
        if resize_hover || ui.mouse_pressed_id == resize_id {
            ui.cursor = CursorIcon::NwseResize;
            ui.capture = true;
        }
        if resize_hover && ui.input().mouse_pressed(BTN_LEFT) {
            ui.mouse_pressed_id = resize_id;
            let (mx, my) = ui.input().mouse_pos();
            ui.block_inspector_grab = (inspector_x + inspector_w - mx as f32, inspector_y + inspector_h - my as f32);
            ui.block_inspector_offset = Some((viz.inspecting_block_hash, (inspector_x - block_x) / ui.scale, (inspector_y - block_y) / ui.scale));
        }

        let border_colour = { let mut col = PANE_COL.hsva(); col.2 = 0x22; col.rgba() };
        if let _ = elem().decl(Decl {
            id: inspect_outer_id,
            colour: border_colour,
            radius: (ui.scale(8.0)).dup4(),
            width:  fixed!(inspector_w),
            height: fixed!(inspector_h),
            floating: Floating::Root(inspector_x, inspector_y),
            direction: TopToBottom,
            ..Decl
        }) {
            let scroll_pad = ui.scale(14.0);
            let scrollbar_pad = ui.scale(6.0);
            let scrollbar_edge_pad = ui.scale(6.0);
            let scrollbar_radius = ui.scale(3.0);
            let scrollbar_thin = scrollbar_pad + scrollbar_radius * 2.0 + scrollbar_edge_pad;

            if let _ = elem().decl(Decl {
                width: percent!(1.0),
                height: grow!(),
                direction: TopToBottom,
                align: TopLeft,
                padding: (scrollbar_edge_pad, 0.0, scrollbar_edge_pad, 0.0),
                ..Decl
            }) {
                let (content_w, viewport_w, scroll_x_val) = {
                    let s = data.scroll_containers.entry(scroll_id.id).or_insert(Default::default());
                    (s.content_width, s.viewport_width, s.scroll_x)
                };
                let max_x = (content_w - viewport_w) / ui.scale;

                let fallback_pane_h = inspector_h - scrollbar_edge_pad - scrollbar_thin;
                let fallback_pane_w = inspector_w - scrollbar_edge_pad - scrollbar_thin;
                let effective_viewport_h = (fallback_pane_h - scroll_pad * 2.0).max(0.0);
                let effective_viewport_w = if viewport_w > 0.0 { viewport_w } else { (fallback_pane_w - scroll_pad * 2.0).max(0.0) };
                let scrollbar_region_h = (effective_viewport_h + 2.0 * scroll_pad - 2.0 * scrollbar_pad).max(scrollbar_radius * 3.0);
                let scrollbar_region_w = (effective_viewport_w + 2.0 * scroll_pad - 2.0 * scrollbar_pad).max(scrollbar_radius * 3.0);
                let handle_height = {
                    let handle_pct = if content_h == 0.0 { 1.0 } else { effective_viewport_h / content_h };
                    (handle_pct * scrollbar_region_h).max(scrollbar_radius * 3.0).min(scrollbar_region_h)
                };
                let scroll_pct = (if max == 0.0 { 0.0 } else { scroll / max }).clamp(0.0, 1.0);
                let handle_offset_y = scroll_pct * (scrollbar_region_h - handle_height);
                let v_scroll_active = max > 0.0 && handle_height < scrollbar_region_h;

                if let _ = elem().decl(Decl {
                    width: percent!(1.0),
                    height: grow!(),
                    direction: LeftToRight,
                    align: TopLeft,
                    ..Decl
                }) {
                    if let _ = elem().decl(Decl {
                        width: grow!(),
                        height: percent!(1.0),
                        colour: PANE_COL,
                        radius: (ui.scale(8.0)).dup4(),
                        direction: TopToBottom,
                        align: TopLeft,
                        ..Decl
                    }) {
                        if let _ = elem().decl(Decl {
                            id: scroll_id,
                            clip,
                            padding: (scroll_pad, scroll_pad, scroll_pad, scroll_pad),
                            child_gap: ui.scale(8.0),
                            width: percent!(1.0),
                            height: grow!(),
                            direction: TopToBottom,
                            ..Decl
                        }) {
                            let section_hdr = TextDecl { h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.45), align: AlignX::Left, ..TextDecl };
                            let body_text = TextDecl { font: Mono, h: ui.scale(TEXT_SMALL), colour: WHITE.mul(0.85), wrap: Wrap::None, align: AlignX::Left, ..TextDecl };

                            ui.text("HASH", section_hdr);
                            ui.text(frame_strf!(data, "{}", viz.inspecting_block_hash), TextDecl { font: Mono, h: ui.scale(TEXT_BODY), colour: WHITE, wrap: Wrap::None, align: AlignX::Left, ..TextDecl });

                            let text = if let Some(inspection) = viz.block_inspection.as_ref() {
                                inspection.to_display_string()
                            } else {
                                String::from("Loading info for block ...")
                            };

                            if let _ = elem().decl(Decl {
                                direction: LeftToRight,
                                child_gap: ui.scale(8.0),
                                width: fit!(),
                                height: fit!(),
                                align: TopLeft,
                                ..Decl
                            }) {
                                {
                                    let copy_id = id("Block Inspector Copy Hash");
                                    let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, copy_id, true, CursorIcon::Default);
                                    let radius = ui.scale(14.0);
                                    if let _ = elem().decl(Decl {
                                        id: copy_id,
                                        colour,
                                        padding,
                                        radius: radius.dup4(),
                                        align: Center,
                                        width:  fit!(),
                                        height: fit!(radius * 2.0),
                                        ..Decl
                                    }) {
                                        ui.text("Copy hash", TextDecl { h: ui.scale(TEXT_SMALL), colour: text_colour, align: AlignX::Center, ..TextDecl });
                                    }
                                    if clicked {
                                        let hash_str = format!("{}", viz.inspecting_block_hash);
                                        ui.input().send_to_clipboard(&hash_str);
                                    }
                                }
                                {
                                    let copy_id = id("Block Inspector Copy Data");
                                    let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, copy_id, true, CursorIcon::Default);
                                    let radius = ui.scale(14.0);
                                    if let _ = elem().decl(Decl {
                                        id: copy_id,
                                        colour,
                                        padding,
                                        radius: radius.dup4(),
                                        align: Center,
                                        width:  fit!(),
                                        height: fit!(radius * 2.0),
                                        ..Decl
                                    }) {
                                        ui.text("Copy data", TextDecl { h: ui.scale(TEXT_SMALL), colour: text_colour, align: AlignX::Center, ..TextDecl });
                                    }
                                    if clicked {
                                        let data_str = format!("{}", text);
                                        ui.input().send_to_clipboard(&data_str);
                                    }
                                }
                                if let Some(BlockInspection::Pow(pow)) = viz.block_inspection.as_ref() && pow.serialized_hex.len() > 0 {
                                    let copy_id = id("Block Inspector Copy Hex");
                                    let (clicked, colour, text_colour) = ui.button_ex(true, BUTTON_GREY, copy_id, true, CursorIcon::Default);
                                    let radius = ui.scale(14.0);
                                    if let _ = elem().decl(Decl {
                                        id: copy_id,
                                        colour,
                                        padding,
                                        radius: radius.dup4(),
                                        align: Center,
                                        width:  fit!(),
                                        height: fit!(radius * 2.0),
                                        ..Decl
                                    }) {
                                        ui.text("Copy block hex", TextDecl { h: ui.scale(TEXT_SMALL), colour: text_colour, align: AlignX::Center, ..TextDecl });
                                    }
                                    if clicked {
                                        ui.input().send_to_clipboard(&pow.serialized_hex);
                                    }
                                }
                            }

                            let _ = elem().decl(Decl {
                                width: percent!(1.0),
                                height: fixed!(1.0),
                                colour: WHITE.mul(0.08),
                                ..Decl
                            });

                            ui.text("BLOCK", section_hdr);
                            ui.text(frame_strf!(data, "{}", text), body_text);
                        }
                    }

                    ui.nav_skip = true;
                    if let _ = elem().decl(Decl {
                        width: fixed!(scrollbar_thin),
                        height: percent!(1.0),
                        padding: (scrollbar_pad, scrollbar_edge_pad, scrollbar_pad, scrollbar_pad),
                        direction: TopToBottom,
                        align: Top,
                        ..Decl
                    }) {
                        if v_scroll_active {
                            let v_scroll_handle_id = ui::id("Block Inspector V Scrollbar Handle");
                            let (_, mut v_colour, _) = ui.button_ex(true, (0x60, 0x60, 0x60, 0), v_scroll_handle_id, true, CursorIcon::Default);
                            v_colour.3 = v_colour.2;

                            if ui.mouse_pressed_id == v_scroll_handle_id {
                                let delta_viewport_px = ui.input().mouse_delta().1 as f32;
                                let delta_viewport_pct = delta_viewport_px / (scrollbar_region_h - handle_height);
                                data.scroll_containers.entry(scroll_id.id).or_insert(Default::default()).scroll += delta_viewport_pct * max;
                            }

                            let _ = elem().decl(Decl { height: fixed!(handle_offset_y), ..Decl });
                            let _ = elem().decl(Decl {
                                id: v_scroll_handle_id,
                                colour: v_colour,
                                radius: scrollbar_radius.dup4(),
                                width: fixed!(scrollbar_radius * 2.0),
                                height: fixed!(handle_height),
                                ..Decl
                            });
                        } else {
                            let _ = elem().decl(Decl {
                                colour: (0x60, 0x60, 0x60, 0x30),
                                radius: scrollbar_radius.dup4(),
                                width: fixed!(scrollbar_radius * 2.0),
                                height: grow!(),
                                ..Decl
                            });
                        }
                    }
                    ui.nav_skip = false;
                }

                if max_x > 0.0 {
                    let scroll_pct_x = (scroll_x_val / max_x).clamp(0.0, 1.0);
                    let handle_pct_x = if content_w == 0.0 { 1.0 } else { effective_viewport_w / content_w };
                    let handle_w = (handle_pct_x * scrollbar_region_w).max(scrollbar_radius * 3.0).min(scrollbar_region_w);
                    let handle_offset_x = scroll_pct_x * (scrollbar_region_w - handle_w);

                    let h_scroll_handle_id = ui::id("Block Inspector H Scrollbar Handle");
                    let (_, mut h_colour, _) = ui.button_ex(true, (0x60, 0x60, 0x60, 0), h_scroll_handle_id, true, CursorIcon::Default);
                    h_colour.3 = h_colour.2;

                    if ui.mouse_pressed_id == h_scroll_handle_id {
                        let delta_x = ui.input().mouse_delta().0 as f32;
                        let delta_pct = delta_x / (scrollbar_region_w - handle_w);
                        let scroll_container_state = data.scroll_containers.entry(scroll_id.id).or_insert(Default::default());
                        scroll_container_state.scroll_x += delta_pct * max_x;
                        scroll_container_state.scroll_x = scroll_container_state.scroll_x.clamp(0.0, max_x);
                    }

                    if let _ = elem().decl(Decl {
                        width: percent!(1.0),
                        direction: LeftToRight,
                        align: TopLeft,
                        padding: (0.0, 0.0, 0.0, scrollbar_edge_pad),
                        ..Decl
                    }) {
                        if let _ = elem().decl(Decl {
                            width: grow!(),
                            height: fit!(),
                            direction: LeftToRight,
                            align: Left,
                            padding: (scrollbar_pad, scrollbar_pad, scrollbar_pad, 0.0),
                            ..Decl
                        }) {
                            if handle_w < scrollbar_region_w {
                                let _ = elem().decl(Decl { width: fixed!(handle_offset_x), height: fixed!(scrollbar_radius * 2.0), ..Decl });
                                let _ = elem().decl(Decl {
                                    id: h_scroll_handle_id,
                                    colour: h_colour,
                                    radius: scrollbar_radius.dup4(),
                                    width: fixed!(handle_w),
                                    height: fixed!(scrollbar_radius * 2.0),
                                    ..Decl
                                });
                            }
                        }
                        let _ = elem().decl(Decl { width: fixed!(scrollbar_thin), height: grow!(), ..Decl });
                    }
                } else {
                    // As tall as the horizontal scroll bar, so the grip has its corner either way.
                    let _ = elem().decl(Decl { height: fixed!(scrollbar_thin), ..Decl });
                }
            }

            // The grip is the corner where the two scroll bars end, marked as a window's size
            // grip is, by a triangle of dots in line with the scroll bars' handles.
            let dot_col = if resize_hover || ui.mouse_pressed_id == resize_id { GRIP_LIT } else { GRIP };
            let dot = ui.scale(GRIP_DOT);
            if let _ = elem().decl(Decl {
                id: resize_id,
                width: fixed!(scrollbar_thin),
                height: fixed!(scrollbar_thin),
                padding: (0.0, scrollbar_edge_pad, 0.0, scrollbar_edge_pad),
                child_gap: dot,
                direction: TopToBottom,
                align: BottomRight,
                floating: Floating::Corner,
                ..Decl
            }) {
                for n in 1..=3 {
                    if let _ = elem().decl(Decl { child_gap: dot, direction: LeftToRight, ..Decl }) {
                        for _ in 0..n {
                            let _ = elem().decl(Decl { colour: dot_col, width: fixed!(dot), height: fixed!(dot), ..Decl });
                        }
                    }
                }
            }
        }
    }


    let tooltip_id = id("Tooltip Floating Pane");

    if data.tooltip_text.len() > 0 {
        let mouse_pos = ui.input().mouse_pos();
        let max_w = window_w - 2.0 * child_gap;
        let max_w = if data.tooltip_wrap == Wrap::Words { max_w.min(ui.scale(TOOLTIP_PROSE_W)) } else { max_w };
        let tooltip_w = {
            let (h, font) = (ui.scale(TEXT_BODY), data.tooltip_font);
            let draw = ui.draw();
            let text_w = data.tooltip_text.lines().map(|l| draw.measure_text_line(font, h, l)).fold(0.0, f32::max);
            (text_w + padding.0 + padding.1).min(max_w)
        };
        let tooltip_pos =
            ((mouse_pos.0 as f32 + 8.0 * ui.dpi_scale).min(window_w - child_gap - tooltip_w).max(child_gap),
             (mouse_pos.1 as f32 + 6.0 * ui.dpi_scale).min(window_h - ui.tooltip_h));

        if let _ = elem().decl(Decl {
            id: tooltip_id,
            colour: PANE_COL,
            child_gap, padding, radius,
            width:  fit!(0.0, max_w),
            height: fit!(),
            floating: Floating::Tooltip(tooltip_pos.0, tooltip_pos.1),
            ..Decl
        }) {
            let h    = ui.scale(TEXT_BODY);
            let wrap = data.tooltip_wrap;
            let font = data.tooltip_font;
            ui.text(&data.tooltip_text, TextDecl { h, wrap, font, align: AlignX::Left, ..TextDecl });
        }
    }

    if !ui.input().mouse_held(BTN_LEFT) {
        ui.mouse_pressed_id = Id::default();
    }
    if ui.mouse_pressed_id == Id::default() {
        if ui.input().mouse_pressed(BTN_LEFT) {
            // ui.nav_enable = false;
        }
    } else {
        // ui.most_recent_mouse_pressed_id = ui.mouse_pressed_id;
        if ui.nav_id != ui.mouse_pressed_id.id {
            ui.nav_enable = false;
        }
        ui.nav_id = ui.mouse_pressed_id.id;
        if ui.mouse_pressed_id != Id::VIZ_GUI
            && ui.mouse_pressed_id != Id::CHAIN_MINIMAP_POW
            && ui.mouse_pressed_id != Id::CHAIN_MINIMAP_POS
        {
            ui.capture = true;
        }
    }

    if !ui.nav_id_to_idx.contains_key(&ui.nav_id) {
        ui.nav_id = 0;
        ui.nav_enable = false;
    }
    // if ui.input().key_pressed(KEY_ESC) {
    //     ui.nav_enable = false;
    // }

    if ui.input().key_pressed(KEY_TAB) && !ctrl_held && ui.nav_idx_to_id.len() > 0 {
        let idx = if ui.nav_id != 0 {
            let old_idx = ui.nav_id_to_idx[&ui.nav_id] as isize;
            if shift_held {
                (old_idx - 1).rem_euclid(ui.nav_idx_to_id.len() as isize) as usize
            } else {
                (old_idx + 1).rem_euclid(ui.nav_idx_to_id.len() as isize) as usize
            }
        } else {
            0
        };
        ui.nav_id = ui.nav_idx_to_id[idx];
        ui.nav_enable = true;

        if let Some(textbox_state) = data.textboxes.get_mut(&ui.nav_id) {
            textbox_state.selection.1 = 0;
            textbox_state.selection.0 = textbox_state.text_buf.len();
        }
    }

    // Return the list of render commands of your layout
    let render_commands = c.end();

    {

        let mut nav_bbox: Option<(isize, isize, isize, isize)> = None;

        // Clay nests clips, and the draw context holds only one. So each clip is cut to the
        // one it is inside, and its end puts that one back, where clearing would leave the
        // rest of the outer element drawn unclipped.
        let mut clips = [(0isize, 0isize, 0isize, 0isize); 32];
        let mut clip_n = 0;

        for mut command in render_commands {
            if let Some(scroll_container_state) = data.scroll_containers.get_mut(&command.id) {
                // @HackBecauseClayRefusesToBoundTheHeightOfTheScrollContainerAgainstOurExplicitRequestForNoKnownReasonButOnlyInProductionAndNotInTheTestingGuiBuild
                if command.bounding_box.height > window_h - command.bounding_box.y {
                    command.bounding_box.height = window_h - command.bounding_box.y;
                }

                scroll_container_state.viewport_height = command.bounding_box.height.min(window_h);
                scroll_container_state.viewport_width = command.bounding_box.width.min(window_w);
            }

            let x1 = (command.bounding_box.x)                               as isize;
            let y1 = (command.bounding_box.y)                               as isize;
            let x2 = (command.bounding_box.x + command.bounding_box.width)  as isize;
            let y2 = (command.bounding_box.y + command.bounding_box.height) as isize;

            if is_rendering && let Some(log) = ui.boxes.as_mut() && matches!(command.config, Rectangle(_) | ScissorStart()) {
                let b = command.bounding_box;
                log.push(crate::script::LoggedBox { id: command.id, b: [b.x, b.y, b.x + b.width, b.y + b.height], tooltip: command.id == tooltip_id.id,
                    grows: [command.user_data & GROWS_WIDE != 0, command.user_data & GROWS_TALL != 0] });
            }

            if command.id == tooltip_id.id {
                ui.tooltip_w = command.bounding_box.width  as f32;
                ui.tooltip_h = command.bounding_box.height as f32;
            }

            if command.id == Id::CHAIN_MINIMAP_POW.id || command.id == Id::CHAIN_MINIMAP_POS.id {
                let lane = if command.id == Id::CHAIN_MINIMAP_POW.id { crate::viz_gui::MINIMAP_POW } else { crate::viz_gui::MINIMAP_POS };
                let b = command.bounding_box;
                let frame = (b.x, b.y, b.x + b.width, b.y + b.height);
                viz.height_strip_frames[lane] = Some(frame);
                if is_rendering {
                    let s = ui.scale;
                    crate::viz_gui::draw_minimap(viz, s, ui.draw(), lane, frame);
                }
                continue;
            }

            if !is_rendering {
                continue;
            }

            let bbox = (x1, y1, x2, y2);

            if ui.nav_id == command.id {
                nav_bbox = Some(bbox);
            }

            if unsafe { clay::Clay_PointerOver(Id { id: command.id, ..Id }.clay().id) } {
                ui.hovered_id = Id { id: command.id, ..Id };
            }

            fn clay_color_to_u32(color: clay::Color) -> u32 {
                let r = color.r as u32;
                let g = color.g as u32;
                let b = color.b as u32;
                let a = color.a as u32;
                let color = (a << 24) | (r << 16) | (g << 8) | b;
                color
            }

            let colour = match command.config {
                Rectangle(ref config)                 => { clay_color_to_u32(config.color) }
                RenderCommandConfig::Text(ref config) => { clay_color_to_u32(config.color) }
                _ => { 0 }
            };

            let draw_debug_rect = |ui: &mut Context| {
                if ui.debug {
                    let thickness = 2.0;
                    let color = 0x80ff00ff;
                    let t  = (thickness / 2.0) as isize;

                    ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x1+t) as f32, (y2+t) as f32, color);
                    ui.draw().rectangle((x2-t) as f32, (y1-t) as f32, (x2+t) as f32, (y2+t) as f32, color);
                    ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x2-t) as f32, (y1+t) as f32, color);
                    ui.draw().rectangle((x1-t) as f32, (y2-t) as f32, (x2-t) as f32, (y2+t) as f32, color);
                }
            };

            // @Hack for generating nav highlight rectangle via draw commands.
            if colour == 0x01000000 {
                draw_debug_rect(ui);
                continue;
            }

            match command.config {
                Rectangle(config) => {
                    let radius_tl = config.corner_radii.top_left     as isize;
                    let radius_tr = config.corner_radii.top_right    as isize;
                    let radius_bl = config.corner_radii.bottom_left  as isize;
                    let radius_br = config.corner_radii.bottom_right as isize;
                    ui.draw().rounded_rectangle(x1, y1, x2, y2,
                                                radius_tl,
                                                radius_tr,
                                                radius_bl,
                                                radius_br,
                                                colour);
                }
                RenderCommandConfig::Text(config) => {
                    let font_kind = match config.font_id { 0 => FontKind::Normal, 1 => FontKind::Mono, 2 => FontKind::Icons, _ => todo!() };

                    // let text = frame_strf!(data, "{} ", command.id);
                    // ui.draw().text_line(font_kind, x1 as f32, y1 as f32, config.font_size as f32, text, colour);

                    ui.draw().text_line(font_kind, x1 as f32, y1 as f32, config.font_size as f32, config.text, colour);

                    if let Some(field) = data.textboxes.get(&ui.nav_id).filter(|field| field.lines > 1) {
                        let offset = (config.text.as_ptr() as usize).checked_sub(field.text_start);
                        if let Some(offset) = offset.filter(|offset| *offset <= field.text_buf.iter().map(|c| c.len_utf8()).sum()) {
                            let start = field.text_buf.iter().scan(0, |bytes, c| { *bytes += c.len_utf8(); Some(*bytes) }).take_while(|bytes| *bytes <= offset).count();
                            let end = start + config.text.chars().count();
                            let (head, tail) = field.selection;
                            let left = head.min(tail).max(start);
                            let right = head.max(tail).min(end);
                            let caret = head == tail && head >= start && head <= end;
                            if caret || left < right {
                                let x_at = |ui: &mut Context, index: usize| {
                                    let prefix: String = config.text.chars().take(index - start).collect();
                                    x1 as f32 + ui.draw().measure_text_line(field.font, field.h, &prefix)
                                };
                                if caret {
                                    let x = x_at(ui, head);
                                    let t = ui.scale.ceil();
                                    ui.draw().rectangle(x - t, y1 as f32, x + t, y2 as f32, 0xc0ffffff);
                                } else {
                                    let left_x = x_at(ui, left);
                                    let right_x = x_at(ui, right);
                                    ui.draw().rectangle(left_x, y1 as f32, right_x, y2 as f32, TEXT_SELECTION);
                                }
                            }
                        }
                    }
                }
                ScissorStart() => {
                    let (x1, y1, x2, y2) = if clip_n > 0 {
                        let (ox1, oy1, ox2, oy2) = clips[clip_n - 1];
                        let (x1, y1) = (x1.max(ox1), y1.max(oy1));
                        (x1, y1, x2.min(ox2).max(x1), y2.min(oy2).max(y1))
                    } else {
                        (x1, y1, x2, y2)
                    };
                    assert!(clip_n < clips.len(), "Clips nested deeper than {}.", clips.len());
                    clips[clip_n] = (x1, y1, x2, y2);
                    clip_n += 1;
                    ui.draw().set_scissor(x1, y1, x2, y2);
                }
                ScissorEnd() => {
                    clip_n = clip_n.saturating_sub(1);
                    if clip_n > 0 {
                        let (x1, y1, x2, y2) = clips[clip_n - 1];
                        ui.draw().set_scissor(x1, y1, x2, y2);
                    } else {
                        ui.draw().clear_scissor();
                    }
                }
                misc => { todo!("Unsupported clay render command: {:?}", misc) }
            }

            if let Some(textbox_state) = data.textboxes.get_mut(&command.id) && ui.nav_id == command.id {
                textbox_state.bbox = bbox;
                if textbox_state.lines > 1 { continue; }

                let h = textbox_state.h;

                let padding = ui.scale(12.0); // @Duplicate :TextBox

                let prefix = |n: usize| {
                    let n = n.min(textbox_state.text_buf.len());
                    textbox_state.text_buf[..n].iter().collect::<String>()
                };
                let head_str = prefix(textbox_state.selection.0);
                let tail_str = prefix(textbox_state.selection.1);

                let head_xoff = ui.draw().measure_text_line(textbox_state.font, h, &head_str);
                let tail_xoff = ui.draw().measure_text_line(textbox_state.font, h, &tail_str);
                let head_x = x1 + padding as isize + head_xoff as isize;
                let tail_x = x1 + padding as isize + tail_xoff as isize;

                let y_centre = (y1 + y2) / 2;
                let y1 = y_centre - (h * 0.5).ceil() as isize;
                let y2 = y_centre + (h * 0.5).ceil() as isize;

                if textbox_state.selection.1 == textbox_state.selection.0 {
                    let x1    = head_x;
                    let (r, g, b, a) = CARET;
                    let color = (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
                    let t     = (ui.scale * 1.0).ceil() as isize;

                    ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x1+t) as f32, (y2+t) as f32, color);
                } else {
                    let (min, max) = (head_x.min(tail_x),
                                      head_x.max(tail_x));

                    let x1    = min;
                    let x2    = max;
                    let color = 0xc00000ff;

                    ui.draw().rectangle(x1 as f32, y1 as f32, x2 as f32, y2 as f32, color);
                }
            }

            draw_debug_rect(ui);
        }

        if ui.nav_enable && let Some((x1, y1, x2, y2)) = nav_bbox && !data.textboxes.contains_key(&ui.nav_id) {
            let gap = ui.scale(1.0) as isize;

            let x1 = x1 - gap;
            let y1 = y1 - gap;
            let x2 = x2 + gap;
            let y2 = y2 + gap;

            let black_t = ui.scale(2.0) as isize;
            let white_t = black_t * 2;

            {
                let color = 0xffffffff;
                let t = white_t;
                ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x1+0) as f32, (y2+t) as f32, color);
                ui.draw().rectangle((x2-0) as f32, (y1-t) as f32, (x2+t) as f32, (y2+t) as f32, color);
                ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x2-0) as f32, (y1+0) as f32, color);
                ui.draw().rectangle((x1-t) as f32, (y2-0) as f32, (x2-0) as f32, (y2+t) as f32, color);
            }
            {
                let color = 0xff000000;
                let t = black_t;
                ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x1+0) as f32, (y2+t) as f32, color);
                ui.draw().rectangle((x2-0) as f32, (y1-t) as f32, (x2+t) as f32, (y2+t) as f32, color);
                ui.draw().rectangle((x1-t) as f32, (y1-t) as f32, (x2-0) as f32, (y1+0) as f32, color);
                ui.draw().rectangle((x1-t) as f32, (y2-0) as f32, (x2-0) as f32, (y2+t) as f32, color);
            }
        }
    }

    if viz.should_reset_clay_text_cache {
        viz.should_reset_clay_text_cache = false;
        unsafe { clay::Clay_ResetMeasureTextCache() };
    }
    result |= dbg_ui(ui, is_rendering);

    result
}

pub fn ui_update(clay: &mut Clay, draw: &DrawCtx, ui: &mut Context, data: &mut UiData, viz: &mut VizState, wallet_state: Arc<Mutex<WalletState>>) -> bool {
    viz.ui_hovered_height = None; // @todo(judah): not sure where to reset this

    ui.tx_loading_animation_timer += ui.delta;
    if ui.tx_loading_animation_timer >= 1.0 {
        ui.tx_loading_animation_timer = 0.0;
    }

    data.hovered_finalizer_pk = PubKeyID([0xff;32]);

    let dummy_input = InputCtx {
        this_mouse_pos: ui.input().this_mouse_pos,
        last_mouse_pos: ui.input().this_mouse_pos,

        mouse_down: ui.input().mouse_down,
        keys_down1: ui.input().keys_down1,
        keys_down2: ui.input().keys_down2,

        ..Default::default()
    };
    let mut run_ui = |ui: &mut Context, is_rendering| {
        clay.set_layout_dimensions((draw.window_width as f32, draw.window_height as f32).into());
        let (x, y) = ui.input().mouse_pos();
        clay.pointer_state((x as f32, y as f32).into(), ui.input().mouse_held(BTN_LEFT));
        // The GUI scrolls by itself (`scroll_container`), but this is also where clay forgets the scroll
        // containers no longer declared. Without it, a closed dialog's container keeps its record, which points at
        // whatever element now holds its place: a dialog opened after it in the same place never learns its
        // content's height (clay matches the first record), so it cannot be scrolled. No delta: it moves nothing.
        clay.update_scroll_containers(false, (0.0, 0.0).into(), 0.0);
        clay.with_layout_measure_text(
            |string, config| measure_layout_text(draw, string, config),
            |layout| layout_ui(layout, ui, wallet_state.clone(), data, viz, is_rendering),
        )
    };
    let real_input = ui.input; let result =           run_ui(ui, false);
    ui.input = &dummy_input;   let result = result || run_ui(ui, true);
    ui.input =   real_input;
    return result;
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Context {
    pub input: *const InputCtx,
    pub draw:  *const DrawCtx,

    pub global_audio_volume: f32,
    /// What the volume was before the last mute, for unmuting back to it.
    pub unmuted_audio_volume: f32,
    /// The label of the text field to take the keyboard's focus the next time it is drawn.
    /// A label, not an id: ids come from Clay, which is not ready outside the layout.
    pub focus_request: Option<&'static str>,
    /// The block inspector's size at zoom 1 once its grip was dragged; zero before then.
    pub block_inspector_size: (f32, f32),
    /// The block inspector's place from its block at zoom 1, kept from the press of its grip
    /// on that block.
    pub block_inspector_offset: Option<(BlockId, f32, f32)>,
    /// How far the block inspector's bottom right corner was from the pointer that pressed its grip.
    pub block_inspector_grab: (f32, f32),

    pub cursor: CursorIcon,
    pub prev_cursor: CursorIcon,
    /// What this frame lets the pointer press. Only a scripted run keeps it, for its checks.
    pub targets: Option<Vec<crate::script::LoggedTarget>>,
    /// The boxes this frame's layout drew. Only a scripted run keeps them, for `scales`.
    pub boxes: Option<Vec<crate::script::LoggedBox>>,

    pub debug: bool,
    pub frame_graph: bool,
    pub pixel_inspector_primed: bool,

    pub draw_commands: Vec<DrawCommand>,

    pub scale:     f32,
    pub zoom:      f32,
    pub dpi_scale: f32,
    pub delta:     f32,

    pub capture: bool,

    pub suppress_scroll_for_clay: bool,

    pub mouse_pressed_id:             Id,
    pub key_pressed_id:               Id,
    // pub most_recent_mouse_pressed_id: Id,

    pub hovered_id: Id,

    pub tooltip_w: f32,
    pub tooltip_h: f32,

    pub nav_id_to_idx: HashMap<u32, usize>,
    pub nav_idx_to_id: Vec<u32>,
    pub nav_id: u32,
    pub nav_enable: bool,
    pub nav_skip: bool,

    pub viz_op: InteractiveVizOp,

    pub pane_tab_l: Id,

    /// Each side pane's width as the person last left it, in unscaled pixels.
    pub left_pane_width: f32,
    pub right_pane_width: f32,
    /// Each side pane's width on screen this frame, in pixels, divider included.
    pub left_pane_px: f32,
    pub right_pane_px: f32,
    /// Which divider is held (1 left, 2 right), and how far the pane's side lay from the
    /// pointer when it was pressed, so the side does not jump to the pointer.
    pub pane_drag: u8,
    pub pane_drag_dx: f32,

    pub dummy_1: Id,
    pub dummy_2: Id,

    pub modal: Modal,
    pub retarget_modal_bond_key: wallet::bft::BondKey,

    pub tx_loading_animation_timer: f32,
}

#[derive(Debug, Default, Copy, Clone)]
pub struct Font(u64);

#[cfg(test)]
mod roster_identity_tests {
    use super::*;

    #[test]
    fn roster_labels_and_copy_values_distinguish_verified_and_unknown_addresses() {
        let (key, pk) = wallet::bft::finalizer_key_from_seed(b"gui-roster-identity");
        let address = wallet::bft::FinalizerAddress::create(&key);
        let mut member = WalletRosterMember { pub_key: pk, voting_power: 1, txids: Vec::new(), finalizer_address: Some(address) };
        let (prefix, label, copy, tooltip) = roster_member_identity(&member);
        assert_eq!(prefix, "zfinv1");
        assert!(!label.contains('[') && !label.contains(']'));
        assert_eq!(copy, address.encode());
        assert!(tooltip.contains(&copy));

        member.finalizer_address = None;
        let (prefix, unknown, raw_pk, tooltip) = roster_member_identity(&member);
        assert!(prefix.is_empty());
        assert!(unknown.contains("Unknown (raw pk:"));
        assert!(unknown.contains(&raw_pk));
        assert!(!unknown.contains("zfinv1"));
        assert_eq!(raw_pk, pk.to_string());
        assert!(tooltip.contains(&raw_pk));

        member.finalizer_address = Some(wallet::bft::FinalizerAddress { pub_key: pk, sig: wallet::bft::TMSig([0; 64]) });
        assert_eq!(roster_member_identity(&member).2, raw_pk);
    }
}

#[cfg(test)]
mod stake_amount_tests {
    use super::*;

    #[test]
    fn edit_stake_rows_match_the_padded_total() {
        // Fractions below 0.1 cTAZ used to drop their leading zeros, so 0.01,
        // 0.001 and 0.1 all read `0.100 cTAZ` on the bond row.
        let cases = [
            (0u64, "0.000 cTAZ"),
            (1, "0.000 cTAZ"),
            (100_000, "0.001 cTAZ"),
            (1_000_000, "0.010 cTAZ"),
            (10_000_000, "0.100 cTAZ"),
            (105_000_000, "1.050 cTAZ"),
            (150_000_000, "1.500 cTAZ"),
            (500_000_000, "5.000 cTAZ"),
            (100_012_345, "1.00012 cTAZ"),
            (112_345_678, "1.12345 cTAZ"),
        ];
        for (zats, shown) in cases {
            assert_eq!(format_stake_amount(zats), shown, "{zats} zats");
            assert_eq!(format_stake_amount(zats), format!("{} cTAZ", str_from_ctaz(zats)));
        }
    }
}

#[cfg(test)]
mod paste_tests {
    use super::*;

    #[test]
    fn abbreviate_ends_counts_characters_not_bytes() {
        assert_eq!(abbreviate_ends("0123456789abcdefXYZ", 8), "[01234567..bcdefXYZ]");
        assert_eq!(abbreviate_ends("0123456789abcdef", 8), "[01234567..89abcdef]");

        // Three bytes each: byte 8 falls inside the third character, the old crash.
        assert_eq!(abbreviate_ends("你好世界你好", 8), "[你好世界你好]");
        assert_eq!(abbreviate_ends("一二三四五六七八九十甲乙丙丁戊己庚辛", 8), "[一二三四五六七八..甲乙丙丁戊己庚辛]");

        // Two bytes each.
        assert_eq!(abbreviate_ends("абвгдежзийклмнопрст", 8), "[абвгдежз..лмнопрст]");

        // One multi-byte character straddling byte 8 and one straddling len - 8.
        assert_eq!(abbreviate_ends("1234567é90123456é8901234", 8), "[1234567é..é8901234]");
        assert_eq!(abbreviate_ends("ab😀cdefghijklmnopq€rs", 8), "[ab😀cdefg..mnopq€rs]");

        assert_eq!(abbreviate_ends("short", 8), "[short]");
        assert_eq!(abbreviate_ends("fifteen chars!!", 8), "[fifteen chars!!]");
        assert_eq!(abbreviate_ends("", 8), "[]");
    }

    #[test]
    fn pasted_address_is_trimmed_printable_and_capped() {
        assert_eq!(pasted_address("  \t utest1abc \r\n"), "utest1abc");
        assert_eq!(pasted_address("ut\u{0}est\u{7}1\u{1b}[31m\u{7f}abc"), "utest1[31mabc");
        assert_eq!(pasted_address("ut est"), "ut est");
        assert_eq!(pasted_address("\n\n"), "");

        let long: String = "é".repeat(600);
        let capped = pasted_address(&long);
        assert_eq!(capped.chars().count(), PASTED_ADDRESS_MAX_CHARS);
        assert_eq!(capped, "é".repeat(PASTED_ADDRESS_MAX_CHARS));
    }
}

#[cfg(test)]
mod claim_lookup_tests {
    use super::*;
    use wallet::{StakingAction, WalletTx};

    fn tx(action: StakingAction, h: u32) -> WalletTx {
        let mut tx = WalletTx::with_fake_data(WalletTxKind::Stake, 0, 0, false, false, "", h);
        tx.staking_action = Some(action);
        tx
    }

    #[test]
    fn claim_for_bond_matches_the_bond_key() {
        let (key, _) = wallet::bft::finalizer_key_from_seed(b"gui-claim-lookup");
        let f = wallet::bft::FinalizerAddress::create(&key);
        let (a, b) = (wallet::bft::BondKey([0xaa; 32]), wallet::bft::BondKey([0xbb; 32]));
        let stake    = |k, amount_zats, h| tx(StakingAction::CreateNewDelegationBond { amount_zats, unique_pubkey: k, bond_salt: wallet::bft::BondSalt([0; 32]), target_finalizer: f, signature: wallet::bft::BondSignature::NIL }, h);
        let unstake  = |k, h| tx(StakingAction::BeginDelegationUnbonding { unique_pubkey: k, signature: wallet::bft::BondSignature::NIL, spends: None }, h);
        let withdraw = |k, amount_zats, h| tx(StakingAction::WithdrawDelegationBond { amount_zats, unique_pubkey: k, signature: wallet::bft::BondSignature::NIL, spends: None }, h);

        // Newest first, as the history shows it: bond A's whole life, then bond B's.
        let mut txs = vec![
            withdraw(b, 1_030_000_000, 600),
            unstake(b, 520),
            stake(b, 1_000_000_000, 400),
            withdraw(a, 102_000_000, 300),
            unstake(a, 200),
            stake(a, 100_000_000, 100),
        ];

        let (part, h) = claim_for_bond(&txs, b).unwrap();
        assert_eq!((h, part.spent_zats.into_u64()), (BlockHeight(600), 1_030_000_000));
        let (part, h) = claim_for_bond(&txs, a).unwrap();
        assert_eq!((h, part.spent_zats.into_u64()), (BlockHeight(300), 102_000_000));

        // B unstaked but not yet withdrawn must not borrow A's claim.
        txs.remove(0);
        assert!(claim_for_bond(&txs, b).is_none());
        assert_eq!(claim_for_bond(&txs, a).unwrap().0.spent_zats.into_u64(), 102_000_000);

        // A claim that left the chain is not a claim.
        let mut dropped = withdraw(b, 1_030_000_000, 600);
        dropped.status = wallet::TxStatus::SoftFail(BlockHeight(600));
        txs.insert(0, dropped);
        assert!(claim_for_bond(&txs, b).is_none());
    }
}

#[cfg(test)]
mod finalizer_filter_tests {
    use super::*;

    #[test]
    fn seconds_textbox_seed_survives_the_textbox() {
        // id() needs a live Clay context; any key exercises the map the same way.
        let id = 0x5ec0_0d5;
        let mut textboxes: HashMap<u32, TextboxState> = HashMap::new();

        seed_seconds_textbox(&mut textboxes, id, FinalizerFilters::default().filter_seconds_since_connected);
        // What ui.textbox does with the entry on its first call.
        let state = textboxes.entry(id).or_default();
        assert_eq!(state.text_buf, vec!['1', '5']);

        // Later passes must not overwrite what the user typed.
        state.text_buf = vec!['3'];
        seed_seconds_textbox(&mut textboxes, id, 15);
        assert_eq!(textboxes[&id].text_buf, vec!['3']);

        // A stored "no time filter" opens as the empty box, which parses back to 0.
        let mut textboxes: HashMap<u32, TextboxState> = HashMap::new();
        seed_seconds_textbox(&mut textboxes, id, 0);
        assert!(textboxes[&id].text_buf.is_empty());
    }
}

#[cfg(test)]
mod withdraw_wait_tests {
    use super::*;
    use crate::script::{fresh_seed, rng_next};
    use wallet::bft::{StakingParameters, WithdrawalFinality};

    // The chain's three rules for a withdrawal mined at `h`, written out plainly to check
    // `withdraw_wait` against.
    fn calendar_allows(s: &StakingParameters, unbonded_h: u64, h: u64) -> bool {
        h % (s.period as u64) < (s.day_window as u64) && h >= unbonded_h + s.action_delay as u64
    }
    fn finality_allows(s: &StakingParameters, rule: Option<WithdrawalFinality>, unbonded_h: u64, finalized_h: u64) -> bool {
        rule.map_or(true, |rule| finalized_h >= s.withdrawal_required_finalized(rule, unbonded_h as u32) as u64)
    }

    #[test]
    fn fuzz_withdraw_wait() {
        let seed = std::env::var("FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(fresh_seed);
        println!("fuzz_withdraw_wait FUZZ_SEED={}", seed);
        let mut r = seed;
        let mut below = |n: u64| rng_next(&mut r) % n.max(1);
        let mut seen = [0usize; 3];
        for round in 0..200_000 {
            let s = if below(8) == 0 {
                wallet::bft::PROTOTYPE_STAKING
            } else {
                let period = 1 + below(600) as u32;
                let day_window = 1 + below(period as u64) as u32;
                let action_delay = day_window + 1 + below(2 * period as u64) as u32;
                StakingParameters { period, day_window, action_delay }
            };
            let rule = match below(5) {
                0 => None,
                1 => Some(WithdrawalFinality::PastUnbonding),
                2 => Some(WithdrawalFinality::PeriodsPastUnbonding(below(4) as u32)),
                _ => Some(WithdrawalFinality::NextStakingPeriod),
            };
            let magnitude = [100, 100_000, 10_000_000, u32::MAX as u64 / 2][below(4) as usize];
            let unbonded_h = below(magnitude);
            let reach = [10, s.period as u64, 4 * s.period as u64 + s.action_delay as u64][below(3) as usize];
            let next_h = unbonded_h + 1 + below(reach);
            let finalized_h = match below(4) {
                0 => 0,
                1 => next_h - 1,
                _ => below(next_h),
            };
            let ctx = format!("seed {} round {}: {:?} {:?} unbonded {} next {} final {}", seed, round, s, rule, unbonded_h, next_h, finalized_h);

            let wait = withdraw_wait(&s, rule, unbonded_h, next_h, finalized_h);
            let ready = calendar_allows(&s, unbonded_h, next_h) && finality_allows(&s, rule, unbonded_h, finalized_h);
            assert_eq!(wait == WithdrawWait::Ready, ready, "{}: {:?}", ctx, wait);
            match wait {
                WithdrawWait::Ready => seen[0] += 1,
                WithdrawWait::Calendar { from_h } => {
                    seen[1] += 1;
                    assert!(from_h > next_h && calendar_allows(&s, unbonded_h, from_h), "{}: {:?}", ctx, wait);
                    for h in next_h..from_h {
                        assert!(!calendar_allows(&s, unbonded_h, h), "{}: {:?} but {} allows it", ctx, wait, h);
                    }
                }
                WithdrawWait::Finality { needs_h } => {
                    seen[2] += 1;
                    assert!(calendar_allows(&s, unbonded_h, next_h), "{}: {:?}", ctx, wait);
                    assert!(!finality_allows(&s, rule, unbonded_h, needs_h - 1), "{}: {:?}", ctx, wait);
                    assert!(finality_allows(&s, rule, unbonded_h, needs_h), "{}: {:?}", ctx, wait);
                    assert_eq!(withdraw_wait(&s, rule, unbonded_h, next_h, needs_h), WithdrawWait::Ready, "{}", ctx);
                }
            }
        }
        println!("fuzz_withdraw_wait ready {} calendar {} finality {}", seen[0], seen[1], seen[2]);
        assert!(seen.iter().all(|&n| n > 1000), "a state went untested: {:?}", seen);
    }

    #[test]
    fn fuzz_str_from_blocks() {
        let seed = std::env::var("FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(fresh_seed);
        println!("fuzz_str_from_blocks FUZZ_SEED={}", seed);
        let mut r = seed;
        for _ in 0..100_000 {
            let blocks = rng_next(&mut r) % [10, 1_000, 100_000, 10_000_000][(rng_next(&mut r) % 4) as usize];
            let s = str_from_blocks(blocks);
            let minutes = (blocks * BLOCK_SECONDS + 59) / 60;
            // Read the words back and see they come within the dropped unit of the true time.
            let mut read = 0;
            let mut words = s.strip_prefix("about ").expect(&s).split(' ');
            while let (Some(n), Some(unit)) = (words.next(), words.next()) {
                let n: u64 = n.parse().expect(&s);
                assert_eq!(n == 1, !unit.ends_with('s'), "{:?}", s);
                read += n * match unit.trim_end_matches('s') { "day" => 24 * 60, "hour" => 60, "minute" => 1, _ => panic!("{}", s) };
            }
            // Rounded to the nearest of its unit, so off by at most half of one, and never off by
            // more than a sixth of the whole: "about 2 days" is never 36 hours.
            let unit = if minutes >= 36 * 60 { 24 * 60 } else if minutes >= 90 { 60 } else { 1 };
            assert!(read.abs_diff(minutes.max(1)) * 2 <= unit, "blocks {} minutes {} read {:?}", blocks, minutes, s);
            assert!(read.abs_diff(minutes) * 3 <= minutes.max(3), "blocks {} minutes {} read {:?}", blocks, minutes, s);        }
    }
}
