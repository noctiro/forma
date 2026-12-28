use crate::{Error, PageId, dialog::dialog_list, screen::draw};
use forma_model::Rect;
use forma_render::{CanvasFrame, NativeDialogFrame};
use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_protocol::{
    ClientPacket, IdOr,
    java::client::{dialog::DialogNBT, play::CPlayShowDialog},
};

/// Encode the HUD title and return the packet data length in bytes.
///
/// # Errors
///
/// Returns [`Error::PacketEncoding`] if Java packet serialization fails.
pub fn canvas_packet_bytes<A>(frame: &CanvasFrame<A>) -> Result<usize, Error> {
    let mut bytes = Vec::new();
    draw::title(frame.stream()).write_packet_data(&mut bytes, &CURRENT_MC_VERSION)?;
    Ok(bytes.len())
}

/// Measure the pointer and focus subtitle packet data in bytes.
///
/// # Errors
///
/// Returns [`Error::PacketEncoding`] if Java packet serialization fails.
pub fn subtitle_packet_bytes(
    bounds: Option<Rect>,
    cursor: Option<forma_render::cursor::CursorMark>,
    pressed: bool,
) -> Result<usize, Error> {
    let overlay = draw::CursorFeedback {
        cursor,
        bounds,
        pressed,
    };
    let mut bytes = Vec::new();
    overlay.write_packet_data(&mut bytes, &CURRENT_MC_VERSION)?;
    Ok(bytes.len())
}

/// Measure the Java dialog packet data using a maximum-width screen ID.
///
/// # Errors
///
/// Returns [`Error::PacketEncoding`] if Java packet serialization fails.
pub fn native_dialog_packet_bytes<A>(frame: &NativeDialogFrame<A>) -> Result<usize, Error> {
    let body = dialog_list(frame, PageId(u64::MAX));
    let mut bytes = Vec::new();
    CPlayShowDialog::new(IdOr::Value(DialogNBT::from_nbt(&body)))
        .write_packet_data(&mut bytes, &CURRENT_MC_VERSION)?;
    Ok(bytes.len())
}
