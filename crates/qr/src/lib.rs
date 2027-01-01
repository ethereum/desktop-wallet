#![doc = include_str!("../README.md")]

use std::sync::mpsc;

use nokhwa::{
    Camera, NokhwaError, nokhwa_initialize,
    pixel_format::LumaFormat,
    utils::{CameraIndex, RequestedFormat, RequestedFormatType},
};
use qrcode::{EcLevel, QrCode, render::unicode::Dense1x2};
use rxing::{BarcodeFormat, helpers::detect_in_luma};

/// Black on white, because not every scanner reads a code with its colors swapped.
const COLORS: &str = "\x1b[38;5;16;48;5;231m";
const RESET: &str = "\x1b[0m";
const MAX_BAD_FRAMES: u32 = 30;

#[derive(Debug, thiserror::Error)]
pub enum QrError {
    #[error("the message does not fit in a QR code: {0}")]
    Render(#[from] qrcode::types::QrError),
    #[error("no permission to use the camera")]
    CameraDenied,
    #[error("camera error: {0}")]
    Camera(#[from] NokhwaError),
}

pub fn render(data: &[u8]) -> Result<String, QrError> {
    let code = QrCode::with_error_correction_level(data, EcLevel::L)?
        .render::<Dense1x2>()
        .build();
    let lines: Vec<String> = code
        .lines()
        .map(|line| format!("{COLORS}{line}{RESET}"))
        .collect();
    Ok(lines.join("\n"))
}

pub fn scan() -> Result<String, QrError> {
    let (sender, receiver) = mpsc::channel();
    nokhwa_initialize(move |allowed| {
        let _ = sender.send(allowed);
    });
    if receiver.recv() != Ok(true) {
        return Err(QrError::CameraDenied);
    }

    let format = RequestedFormat::new::<LumaFormat>(RequestedFormatType::AbsoluteHighestResolution);
    let mut camera = Camera::new(CameraIndex::Index(0), format)?;
    camera.open_stream()?;
    let mut bad_frames = 0;
    loop {
        let frame = match camera.frame()?.decode_image::<LumaFormat>() {
            Ok(frame) => frame,
            Err(_) if bad_frames < MAX_BAD_FRAMES => {
                bad_frames += 1;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        bad_frames = 0;
        let (width, height) = frame.dimensions();
        if let Some(text) = read(frame.into_raw(), width, height) {
            return Ok(text);
        }
    }
}

fn read(mut luma: Vec<u8>, width: u32, height: u32) -> Option<String> {
    // A camera's buffer can be longer than the picture, which the decoder rejects.
    luma.truncate((width * height) as usize);
    let code = detect_in_luma(luma, width, height, Some(BarcodeFormat::QR_CODE)).ok()?;
    Some(code.getText().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE: usize = 4;

    #[test]
    fn a_rendered_code_reads_back_from_a_padded_frame() {
        let message = "a pairing reply ".repeat(16);
        let code = render(message.as_bytes()).unwrap();

        let rows: Vec<Vec<u8>> = code
            .replace(COLORS, "")
            .replace(RESET, "")
            .lines()
            .flat_map(|line| [pixels(line, "█▀"), pixels(line, "█▄")])
            .collect();
        let width = rows[0].len();
        let height = rows.len() * SCALE;
        let luma = rows
            .iter()
            .flat_map(|row| std::iter::repeat_n(row, SCALE))
            .flatten()
            .chain(&[0; 8])
            .copied()
            .collect();

        let text = read(luma, width.try_into().unwrap(), height.try_into().unwrap());
        assert_eq!(text, Some(message));
    }

    fn pixels(line: &str, dark: &str) -> Vec<u8> {
        line.chars()
            .flat_map(|half| [if dark.contains(half) { 0 } else { 255 }; SCALE])
            .collect()
    }
}
