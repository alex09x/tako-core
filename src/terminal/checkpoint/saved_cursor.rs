/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::reader::Reader;
use super::types::CheckpointError;
use super::writer::Writer;
use crate::grid::CellAttrs;
use crate::terminal::{Charset, ProtectedMode, SavedCursor, ScreenBuffer, Terminal};

/// The cursors saved on the active screen and on the other one (v8). Before,
/// there was one for both: the one leaving the alternate screen restores.
pub(crate) fn write_saved_cursors(w: &mut Writer, term: &Terminal, version: u32) {
    let (saved, behind) = (term.cursor.saved, term.saved_behind);
    if version >= 8 {
        write_saved_cursor(w, saved, version);
        write_saved_cursor(w, behind, version);
    } else if term.active == ScreenBuffer::Alternate {
        write_saved_cursor(w, behind.or(saved), version);
    } else {
        write_saved_cursor(w, saved, version);
    }
}

pub(crate) fn read_saved_cursors(
    r: &mut Reader<'_>,
    active: ScreenBuffer,
    version: u32,
) -> Result<(Option<SavedCursor>, Option<SavedCursor>), CheckpointError> {
    let saved = read_saved_cursor(r, version)?;
    let behind = if version >= 8 {
        read_saved_cursor(r, version)?
    } else {
        saved.filter(|_| active == ScreenBuffer::Alternate)
    };
    Ok((saved, behind))
}

fn write_saved_cursor(w: &mut Writer, saved: Option<SavedCursor>, version: u32) {
    w.write_bool(saved.is_some());
    let Some(saved) = saved else {
        return;
    };
    w.write_u32(saved.row as u32);
    w.write_u32(saved.col as u32);
    w.write_color(saved.fg);
    w.write_color(saved.bg);
    w.write_u16(saved.attrs.bits());
    if version >= 8 {
        w.write_u8(saved.underline_style);
        w.write_color(saved.underline_color);
    }
    for charset in [saved.g0, saved.g1] {
        w.write_u8(match charset {
            Charset::Ascii => 0,
            Charset::DecSpecialGraphics => 1,
            Charset::British => 2,
        });
    }
    w.write_bool(saved.shift_out);
    w.write_bool(saved.origin_mode);
    w.write_bool(saved.pending_wrap);
    w.write_u8(match saved.protected_mode {
        ProtectedMode::Off => 0,
        ProtectedMode::Iso => 1,
        ProtectedMode::Dec => 2,
    });
    w.write_u8(saved.gr_slot);
}

fn read_saved_cursor(
    r: &mut Reader<'_>,
    version: u32,
) -> Result<Option<SavedCursor>, CheckpointError> {
    if !r.read_bool()? {
        return Ok(None);
    }
    let mut saved = SavedCursor {
        row: r.read_u32()? as usize,
        col: r.read_u32()? as usize,
        fg: r.read_color()?,
        bg: r.read_color()?,
        attrs: CellAttrs::from_bits_truncate(r.read_u16()?),
        ..SavedCursor::default()
    };
    if version >= 8 {
        saved.underline_style = r.read_u8()?;
        saved.underline_color = r.read_color()?;
    }
    for charset in [&mut saved.g0, &mut saved.g1] {
        *charset = match r.read_u8()? {
            1 => Charset::DecSpecialGraphics,
            2 => Charset::British,
            _ => Charset::Ascii,
        };
    }
    saved.shift_out = r.read_bool()?;
    saved.origin_mode = r.read_bool()?;
    saved.pending_wrap = r.read_bool()?;
    saved.protected_mode = match r.read_u8()? {
        1 => ProtectedMode::Iso,
        2 => ProtectedMode::Dec,
        _ => ProtectedMode::Off,
    };
    saved.gr_slot = r.read_u8()?;
    Ok(Some(saved))
}
