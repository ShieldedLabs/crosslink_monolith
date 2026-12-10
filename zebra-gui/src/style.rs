pub const WHITE: (u8, u8, u8, u8) = (0xff, 0xff, 0xff, 0xff);
pub const BLACK: (u8, u8, u8, u8) = (0x00, 0x00, 0x00, 0xff);
/// What an open dialog dims the page behind it with. Lint holds that nothing but the dialog
/// draws over it.
pub const SHADE: (u8, u8, u8, u8) = (0x00, 0x00, 0x00, 0xc0);
/// The text cursor in the focused field.
pub const CARET: (u8, u8, u8, u8) = (0xff, 0xff, 0xff, 0xc0);

pub const RED:      (u8, u8, u8, u8) = (0xdc, 0x4c, 0x4f, 0xff);
pub const RED_DARK: (u8, u8, u8, u8) = (0x9a, 0x2d, 0x37, 0xff);

pub const GREEN:      (u8, u8, u8, u8) = (0x4c, 0xdc, 0x72, 0xff);
pub const GREEN_DARK: (u8, u8, u8, u8) = (0x2d, 0x9a, 0x5e, 0xff);

pub const BLUE:      (u8, u8, u8, u8) = (0x4c, 0x69, 0xdc, 0xff);
pub const BLUE_DARK: (u8, u8, u8, u8) = (0x2d, 0x4e, 0x9a, 0xff);

pub const GOLD:      (u8, u8, u8, u8) = (0xff, 0xaf, 0x0e, 0xff);
pub const GOLD_DARK: (u8, u8, u8, u8) = (0x8a, 0x62, 0x12, 0xff);

// The memo diagram: what a run of a transaction's bytes holds. The memo's own bytes are the bright
// ones; the parts of an action a memo cannot use are the darker greys, darkest for the most bytes.
/// Memo text.
pub const MEMO_TEXT: (u8, u8, u8, u8) = (0x4c, 0xd6, 0xb0, 0xff);
/// What frames a magic memo: its length, the MEMO marker, the salt, each action's epk tweak byte.
pub const MEMO_FRAME: (u8, u8, u8, u8) = (0xe0, 0xa2, 0x5c, 0xff);
/// Room for memo text that the memo leaves empty.
pub const MEMO_UNUSED: (u8, u8, u8, u8) = (0x2f, 0x5c, 0x52, 0xff);
/// Random bytes that pad a transaction's action count.
pub const MEMO_FILLER: (u8, u8, u8, u8) = (0x6c, 0x7c, 0x48, 0xff);
/// An epk that is a genuine key agreement.
pub const KEY_AGREEMENT: (u8, u8, u8, u8) = (0x5f, 0x7f, 0xb0, 0xff);
/// A note: its value and the rest of its plaintext, and its tag.
pub const NOTE_BYTES: (u8, u8, u8, u8) = (0x8a, 0x6e, 0xb4, 0xff);
/// Ciphertext that carries nothing readable: a memo action's zero-value note, an out ciphertext.
pub const SPARE_BYTES: (u8, u8, u8, u8) = (0x4e, 0x4a, 0x58, 0xff);
/// An action's nullifier and commitments, which its proof binds.
pub const ACTION_IDS: (u8, u8, u8, u8) = (0x56, 0x56, 0x5e, 0xff);
/// An action's share of the proof, and its spend signature.
pub const PROOF_BYTES: (u8, u8, u8, u8) = (0x36, 0x36, 0x3c, 0xff);
/// The line over the columns of one role (payment, change, memo, filler) under a memo diagram.
pub const MEMO_GROUP_LINE: (u8, u8, u8, u8) = (0x60, 0x60, 0x60, 0xff);
/// Encrypted bytes, as everyone but the memo's recipient sees them: indistinguishable from random.
pub const NOISE_BYTES: (u8, u8, u8, u8) = (0xa2, 0x9a, 0xaa, 0xff);

/// Translucent selection over editable wrapped text, keeping the selected words readable.
pub const TEXT_SELECTION: u32 = 0x404c69dc;

// Text sizes, in unscaled pixels, chosen at scale 1 on a 1080p display. Five, each a clear
// step from the next; a text that matters less is smaller or dimmer, never both a pixel off.
/// Captions, units, hashes, fees, memos, axis labels: what is read second.
pub const TEXT_SMALL: f32 = 12.0;
/// Body text, buttons, tabs, list titles, amounts in lists.
pub const TEXT_BODY: f32 = 14.0;
/// A dialog's title, a pane's heading, the amount a dialog is about.
pub const TEXT_HEADING: f32 = 18.0;
/// The wallet's balance, the one first thing on the main screen.
pub const TEXT_HERO: f32 = 36.0;

// Icon sizes: an icon beside text matches the text's size; these are the icons that stand alone.
/// An icon on a round action button.
pub const ICON_ACTION: f32 = 20.0;
/// An icon that fills an empty list's space.
pub const ICON_EMPTY: f32 = 40.0;

// Control sizes, in unscaled pixels.
/// Reserved lines in seed entry: all 24 English BIP39 words stay visible without scrolling.
pub const SEED_PHRASE_LINES: usize = 4;
/// Lines of a memo being written, wrapping at words, before it scrolls.
pub const MEMO_LINES: usize = 3;
/// The height of a button with a text label.
pub const BUTTON_H: f32 = 32.0;
/// The widest a tooltip of running prose grows before it wraps, so a sentence reads as a short paragraph.
pub const TOOLTIP_PROSE_W: f32 = 420.0;
/// The diameter of a round action button under the balance.
pub const ACTION_D: f32 = 40.0;
/// The height of a tab in a pane's tab bar.
pub const TAB_H: f32 = 36.0;
/// One transaction in the history, separator included.
pub const HISTORY_ROW_H: f32 = 64.0;
/// A list's scroll bar, its margins included.
pub const SCROLLBAR_W: f32 = 20.0;
/// The names of a memo diagram's strips ("Recipient", "Everyone else"), left of them.
pub const MEMO_LENS_W: f32 = 84.0;
/// The gap between a memo diagram's columns, one for each action of the transaction.
pub const MEMO_COLUMN_GAP: f32 = 2.0;
/// A memo diagram's strip: in the Send dialog, where it previews what a send would make, and in the Memo dialog.
pub const MEMO_STRIP_SEND_H: f32 = 40.0;
pub const MEMO_STRIP_H: f32 = 120.0;
/// A memo in a history row, which opens it: a little over the least a target may be, to stay over it at every
/// zoom, and no taller, to fit the row.
pub const MEMO_CHIP_H: f32 = 26.0;
/// One finalizer in the roster.
pub const ROSTER_ROW_H: f32 = 36.0;
/// One dot of a size grip, and the gap between its dots.
pub const GRIP_DOT: f32 = 2.0;
/// A size grip's dots at rest, and under the pointer or dragged.
pub const GRIP: (u8, u8, u8, u8) = (0x60, 0x60, 0x60, 0xff);
pub const GRIP_LIT: (u8, u8, u8, u8) = (0x78, 0x78, 0x78, 0xff);

// The block inspector, in unscaled pixels.
/// Its size until its grip is dragged, at most 45% of the window's width and 60% of its height.
pub const INSPECTOR_W: f32 = 480.0;
pub const INSPECTOR_H: f32 = 420.0;
/// The least its grip makes it.
pub const INSPECTOR_MIN_W: f32 = 240.0;
pub const INSPECTOR_MIN_H: f32 = 160.0;
/// How far right of and below its block it opens.
pub const INSPECTOR_OFFSET: f32 = 16.0;
/// The least it keeps from the window's sides.
pub const INSPECTOR_EDGE: f32 = 8.0;

// Pane widths, in unscaled pixels. Each side pane has the width its content needs, not a
// share of the window; the block map between them takes what is left, and gives up room
// first. Below that the panes shrink toward their least widths, together.
/// The wallet pane, divider included. Holds a 36 px balance and five action buttons.
pub const LEFT_PANE_W: f32 = 400.0;
pub const LEFT_PANE_MIN: f32 = 340.0;
/// The finalizer pane, divider included.
pub const RIGHT_PANE_W: f32 = 380.0;
pub const RIGHT_PANE_MIN: f32 = 320.0;
/// The widest a divider can make a side pane.
pub const PANE_MAX: f32 = 720.0;
/// The least the block map keeps between the panes: its two height strips and the network box.
pub const CENTRE_MIN_W: f32 = 420.0;
/// The column each of the block map's PoW and PoS height strips takes, title and legend included.
pub const HEIGHT_STRIP_W: f32 = 54.0;

pub trait VizColor {
    fn as_viz_color(self) -> u32;
}

impl VizColor for (u8, u8, u8, u8) {
    fn as_viz_color(self) -> u32 {
        let (r, g, b, a) = self;
        ((a as u32) << 24) | ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
    }
}
