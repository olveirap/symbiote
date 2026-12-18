//! Offline & Visual Continuity Codecs (`mod-06b-session-continuity`).
//!
//! Encodes and decodes the fixed 96-byte [`TrajectoryContinuityFrame`] via:
//! 1. Compact Base64URL URI (`symbiote-cal://v1/<128-char-base64url>`)
//! 2. Scannable UTF-8 Half-Block Terminal QR Matrix (`▀`, `▄`, `█`, ` `)
//! 3. Lossless 128x128 RGB PNG Calibration Badge (`64x64` 2x2 geometric grid + CRC32)

use std::io::Cursor;

use qrcode::{Color, QrCode};
use symbiote_core::{ContinuityError, TrajectoryContinuityFrame, CONTINUITY_FRAME_SIZE};

/// URI prefix for compact Workstation Pacing Calibration tokens.
pub const CONTINUITY_URI_PREFIX: &str = "symbiote-cal://v1/";

/// Expected ASCII length of unpadded Base64URL for 96 bytes (`96 * 4 / 3 = 128`).
pub const CONTINUITY_BASE64URL_LEN: usize = 128;

/// PNG side dimension in pixels (`128x128` wrapping a `64x64` geometric cell grid).
pub const CALIBRATION_BADGE_PNG_DIM: u32 = 128;

/// Logical grid dimension of the Calibration Badge (`64x64` cells, each `2x2` px).
pub const CALIBRATION_BADGE_GRID_DIM: usize = 64;

const BADGE_MAGIC: [u8; 4] = *b"SCB1";
const BADGE_DATA_BYTES: usize = 4 + CONTINUITY_FRAME_SIZE + 4; // 104 bytes = 832 bits
const BADGE_DATA_X0: usize = 16;
const BADGE_DATA_Y0: usize = 19;
const BADGE_DATA_W: usize = 32;
const BADGE_DATA_H: usize = 26;
const _: () = assert!(BADGE_DATA_W * BADGE_DATA_H == BADGE_DATA_BYTES * 8);

const BASE64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Multi-modal zero-network transport codecs for [`TrajectoryContinuityFrame`].
pub struct VisualContinuityCodec;

impl VisualContinuityCodec {
    /// Encodes a 96-byte frame into `symbiote-cal://v1/<128-char-base64url>`.
    pub fn to_uri(frame: &TrajectoryContinuityFrame) -> String {
        let bytes = frame.to_bytes();
        let encoded = encode_base64url_96(&bytes);
        format!("{CONTINUITY_URI_PREFIX}{encoded}")
    }

    /// Decodes a `symbiote-cal://v1/<128-char-base64url>` string back into [`TrajectoryContinuityFrame`].
    pub fn from_uri(uri: &str) -> Result<TrajectoryContinuityFrame, ContinuityError> {
        let trimmed = uri.trim();
        let payload = trimmed
            .strip_prefix(CONTINUITY_URI_PREFIX)
            .ok_or(ContinuityError::MalformedUri)?;
        if payload.len() != CONTINUITY_BASE64URL_LEN {
            return Err(ContinuityError::MalformedUri);
        }
        let bytes = decode_base64url_96(payload)?;
        TrajectoryContinuityFrame::from_bytes(&bytes)
    }

    /// Renders a scannable ISO/IEC 18004 QR matrix of the `symbiote-cal://v1/...` URI
    /// using high-contrast UTF-8 half-block characters (`▀`, `▄`, `█`, ` `).
    pub fn render_terminal_qr(frame: &TrajectoryContinuityFrame) -> String {
        let uri = Self::to_uri(frame);
        let code = match QrCode::new(uri.as_bytes()) {
            Ok(c) => c,
            Err(_) => return String::new(),
        };
        let width = code.width();
        let colors = code.to_colors();
        let quiet = 2usize;
        let total = width + quiet * 2;

        let is_dark = |x: usize, y: usize| -> bool {
            if x < quiet || y < quiet || x >= quiet + width || y >= quiet + width {
                return false;
            }
            let qx = x - quiet;
            let qy = y - quiet;
            colors[qy * width + qx] == Color::Dark
        };

        let mut out = String::new();
        let mut y = 0usize;
        while y < total {
            for x in 0..total {
                let top = is_dark(x, y);
                let bottom = if y + 1 < total {
                    is_dark(x, y + 1)
                } else {
                    false
                };
                let ch = match (top, bottom) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                out.push(ch);
            }
            y += 2;
            if y < total {
                out.push('\n');
            }
        }
        out
    }

    /// Spec-alias for [`Self::render_terminal_qr`] returning the UTF-8 half-block QR matrix.
    pub fn render_ansi_qr(frame: &TrajectoryContinuityFrame) -> String {
        Self::render_terminal_qr(frame)
    }

    /// Encodes a [`TrajectoryContinuityFrame`] into a deterministic 128x128 RGB PNG
    /// Calibration Badge (`64x64` geometric status grid with CRC32 integrity checksum).
    pub fn encode_badge_png(frame: &TrajectoryContinuityFrame) -> Vec<u8> {
        let frame_bytes = frame.to_bytes();
        let mut payload = [0u8; BADGE_DATA_BYTES];
        payload[0..4].copy_from_slice(&BADGE_MAGIC);
        payload[4..100].copy_from_slice(&frame_bytes);
        let crc = crc32fast::hash(&payload[0..100]);
        payload[100..104].copy_from_slice(&crc.to_be_bytes());

        let (bg, accent, border) = badge_palette(frame);
        let bit_on: [u8; 3] = [238, 246, 252];
        let bit_off: [u8; 3] = [18, 24, 36];

        let mut grid = [[bg; CALIBRATION_BADGE_GRID_DIM]; CALIBRATION_BADGE_GRID_DIM];

        // Outer border frame
        for i in 0..CALIBRATION_BADGE_GRID_DIM {
            for b in [0usize, 1, 62, 63] {
                grid[b][i] = border;
                grid[i][b] = border;
            }
        }

        // Geometric corner finder anchors
        draw_finder(&mut grid, 4, 4, accent, bg);
        draw_finder(&mut grid, 52, 4, accent, bg);
        draw_finder(&mut grid, 4, 52, accent, bg);
        draw_finder(&mut grid, 52, 52, border, bg);

        // Top & bottom scalar telemetry bars (eta, theta, strain)
        let eta_cells = ((frame.convergence_eta() * 32.0) as usize).min(32);
        let theta_cells = ((frame.crystallization_theta() * 32.0) as usize).min(32);
        let strain_cells = ((frame.strain_level() * 32.0) as usize).min(32);
        for dx in 0..32usize {
            grid[6][16 + dx] = if dx < eta_cells { accent } else { bit_off };
            grid[8][16 + dx] = if dx < theta_cells { border } else { bit_off };
            grid[56][16 + dx] = if dx < strain_cells {
                [245, 130, 95]
            } else {
                bit_off
            };
        }

        // Central 32x26 = 832-bit lossless payload matrix
        for bit_idx in 0..(BADGE_DATA_BYTES * 8) {
            let byte_idx = bit_idx / 8;
            let bit_pos = 7 - (bit_idx % 8);
            let is_one = ((payload[byte_idx] >> bit_pos) & 1) == 1;
            let gx = BADGE_DATA_X0 + (bit_idx % BADGE_DATA_W);
            let gy = BADGE_DATA_Y0 + (bit_idx / BADGE_DATA_W);
            grid[gy][gx] = if is_one { bit_on } else { bit_off };
        }

        // Upscale 64x64 grid 2x2 -> 128x128 RGB pixel buffer
        let dim = CALIBRATION_BADGE_PNG_DIM as usize;
        let mut rgb = vec![0u8; dim * dim * 3];
        for (gy, row) in grid.iter().enumerate() {
            for (gx, &px_rgb) in row.iter().enumerate() {
                for dy in 0..2 {
                    for dx in 0..2 {
                        let px = gx * 2 + dx;
                        let py = gy * 2 + dy;
                        let offset = (py * dim + px) * 3;
                        rgb[offset..offset + 3].copy_from_slice(&px_rgb);
                    }
                }
            }
        }

        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(
                &mut png_bytes,
                CALIBRATION_BADGE_PNG_DIM,
                CALIBRATION_BADGE_PNG_DIM,
            );
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("valid PNG header");
            writer
                .write_image_data(&rgb)
                .expect("write PNG badge pixel buffer");
        }
        png_bytes
    }

    /// Decodes a 128x128 RGB/RGBA PNG Calibration Badge back into [`TrajectoryContinuityFrame`],
    /// verifying its magic tag and CRC32 checksum.
    pub fn decode_badge_png(
        png_bytes: &[u8],
    ) -> Result<TrajectoryContinuityFrame, ContinuityError> {
        let decoder = png::Decoder::new(Cursor::new(png_bytes));
        let mut reader = decoder
            .read_info()
            .map_err(|_| ContinuityError::MalformedBadgePng)?;
        let buf_len = reader
            .output_buffer_size()
            .ok_or(ContinuityError::MalformedBadgePng)?;
        let mut buf = vec![0u8; buf_len];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|_| ContinuityError::MalformedBadgePng)?;

        if info.width != CALIBRATION_BADGE_PNG_DIM || info.height != CALIBRATION_BADGE_PNG_DIM {
            return Err(ContinuityError::MalformedBadgePng);
        }

        let channels = match info.color_type {
            png::ColorType::Rgb => 3usize,
            png::ColorType::Rgba => 4usize,
            png::ColorType::Grayscale => 1usize,
            png::ColorType::GrayscaleAlpha => 2usize,
            png::ColorType::Indexed => return Err(ContinuityError::MalformedBadgePng),
        };
        if info.bit_depth != png::BitDepth::Eight {
            return Err(ContinuityError::MalformedBadgePng);
        }

        let width = info.width as usize;
        let pixels = &buf[..info.buffer_size()];
        let mut payload = [0u8; BADGE_DATA_BYTES];

        for bit_idx in 0..(BADGE_DATA_BYTES * 8) {
            let gx = BADGE_DATA_X0 + (bit_idx % BADGE_DATA_W);
            let gy = BADGE_DATA_Y0 + (bit_idx / BADGE_DATA_W);
            let px = gx * 2;
            let py = gy * 2;
            let idx = (py * width + px) * channels;
            let luma = match channels {
                1 | 2 => pixels[idx] as u32,
                3 | 4 => {
                    (77 * pixels[idx] as u32
                        + 150 * pixels[idx + 1] as u32
                        + 29 * pixels[idx + 2] as u32)
                        >> 8
                }
                _ => return Err(ContinuityError::MalformedBadgePng),
            };
            if luma >= 128 {
                let byte_idx = bit_idx / 8;
                let bit_pos = 7 - (bit_idx % 8);
                payload[byte_idx] |= 1 << bit_pos;
            }
        }

        if payload[0..4] != BADGE_MAGIC {
            return Err(ContinuityError::MalformedBadgePng);
        }
        let expected_crc = crc32fast::hash(&payload[0..100]);
        let found_crc =
            u32::from_be_bytes([payload[100], payload[101], payload[102], payload[103]]);
        if expected_crc != found_crc {
            return Err(ContinuityError::InvalidBadgeChecksum);
        }

        let mut frame_bytes = [0u8; CONTINUITY_FRAME_SIZE];
        frame_bytes.copy_from_slice(&payload[4..100]);
        TrajectoryContinuityFrame::from_bytes(&frame_bytes)
    }
}

fn badge_palette(frame: &TrajectoryContinuityFrame) -> ([u8; 3], [u8; 3], [u8; 3]) {
    match frame.churn_signature_code {
        0 => ([14, 22, 34], [48, 215, 170], [82, 160, 245]),
        1 => ([24, 18, 18], [245, 180, 62], [235, 120, 72]),
        2 => ([28, 14, 20], [240, 82, 98], [245, 165, 90]),
        _ => ([18, 20, 34], [145, 158, 245], [105, 195, 225]),
    }
}

fn draw_finder(
    grid: &mut [[[u8; 3]; CALIBRATION_BADGE_GRID_DIM]; CALIBRATION_BADGE_GRID_DIM],
    x0: usize,
    y0: usize,
    fg: [u8; 3],
    bg: [u8; 3],
) {
    for dy in 0..8usize {
        for dx in 0..8usize {
            let edge = dx == 0 || dy == 0 || dx == 7 || dy == 7;
            let core = (2..=5).contains(&dx) && (2..=5).contains(&dy);
            grid[y0 + dy][x0 + dx] = if edge || core { fg } else { bg };
        }
    }
}

fn encode_base64url_96(bytes: &[u8; CONTINUITY_FRAME_SIZE]) -> String {
    let mut out = String::with_capacity(CONTINUITY_BASE64URL_LEN);
    let (chunks, _) = bytes.as_chunks::<3>();
    for chunk in chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(BASE64URL_ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(BASE64URL_ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        out.push(BASE64URL_ALPHABET[((n >> 6) & 0x3F) as usize] as char);
        out.push(BASE64URL_ALPHABET[(n & 0x3F) as usize] as char);
    }
    out
}

fn decode_base64url_96(encoded: &str) -> Result<[u8; CONTINUITY_FRAME_SIZE], ContinuityError> {
    let raw = encoded.as_bytes();
    if raw.len() != CONTINUITY_BASE64URL_LEN {
        return Err(ContinuityError::MalformedUri);
    }
    let mut out = [0u8; CONTINUITY_FRAME_SIZE];
    let mut out_idx = 0usize;
    let (chunks, _) = raw.as_chunks::<4>();
    for chunk in chunks {
        let a = decode_b64url_char(chunk[0])?;
        let b = decode_b64url_char(chunk[1])?;
        let c = decode_b64url_char(chunk[2])?;
        let d = decode_b64url_char(chunk[3])?;
        let n = ((a as u32) << 18) | ((b as u32) << 12) | ((c as u32) << 6) | (d as u32);
        out[out_idx] = ((n >> 16) & 0xFF) as u8;
        out[out_idx + 1] = ((n >> 8) & 0xFF) as u8;
        out[out_idx + 2] = (n & 0xFF) as u8;
        out_idx += 3;
    }
    Ok(out)
}

#[inline]
fn decode_b64url_char(byte: u8) -> Result<u8, ContinuityError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'-' => Ok(62),
        b'_' => Ok(63),
        _ => Err(ContinuityError::MalformedUri),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use symbiote_core::{
        terminal_id_short, CanonicalActivityCategory, ContinuityFrameInput, ContinuityFrameKind,
        MirrorState, FLAG_INVARIANT_VERIFIED,
    };

    fn sample_signed_frame() -> TrajectoryContinuityFrame {
        let key = SigningKey::from_bytes(&[0x4B; 32]);
        let pubkey = key.verifying_key().to_bytes();
        let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
            frame_kind: ContinuityFrameKind::LeaseCheckin,
            dominant_category: CanonicalActivityCategory::StructuralDesign,
            churn_signature_code: 0,
            mirror_state: MirrorState::Working,
            reserved_flags: FLAG_INVARIANT_VERIFIED,
            terminal_id_short: terminal_id_short(&pubkey),
            active_duration_mins: 72,
            convergence_eta: 0.9123,
            crystallization_theta: 0.8045,
            strain_level: 0.2468,
            boundary_override_count: 1,
            verified_gate_count: 5,
            monotonic_seq: 19,
            issued_at_utc: 1_763_054_320,
        })
        .expect("build sample frame");
        frame.sign_with_key(&key);
        frame
    }

    #[test]
    fn test_continuity_frame_exact_96_byte_zero_string_layout() {
        assert_eq!(core::mem::size_of::<TrajectoryContinuityFrame>(), 96);

        let frame = sample_signed_frame();
        let wire = frame.to_bytes();
        assert_eq!(wire.len(), 96);
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&wire).expect("raw bytes roundtrip"),
            frame
        );

        // URI codec: symbiote-cal://v1/<128-char-base64url>
        let uri = VisualContinuityCodec::to_uri(&frame);
        let b64_part = uri.strip_prefix(CONTINUITY_URI_PREFIX).expect("uri prefix");
        assert_eq!(b64_part.len(), 128);
        let from_uri = VisualContinuityCodec::from_uri(&uri).expect("decode uri");
        assert_eq!(from_uri, frame);
        assert!((from_uri.convergence_eta() - 0.9123).abs() < 0.0001);
        assert!((from_uri.crystallization_theta() - 0.8045).abs() < 0.0001);
        assert!((from_uri.strain_level() - 0.2468).abs() < 0.0001);

        // Terminal half-block QR matrix
        let qr = VisualContinuityCodec::render_terminal_qr(&frame);
        assert!(!qr.is_empty());
        assert!(qr.contains('█') && (qr.contains('▀') || qr.contains('▄')));
        assert_eq!(VisualContinuityCodec::render_ansi_qr(&frame), qr);

        // Lossless 128x128 Calibration Badge PNG
        let png_bytes = VisualContinuityCodec::encode_badge_png(&frame);
        assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let from_png =
            VisualContinuityCodec::decode_badge_png(&png_bytes).expect("decode badge png");
        assert_eq!(from_png, frame);
    }

    #[test]
    fn test_badge_png_detects_corrupted_pixel_via_crc32() {
        let frame = sample_signed_frame();
        let png_bytes = VisualContinuityCodec::encode_badge_png(&frame);

        // Decode raw RGB, flip bit cell (BADGE_DATA_X0, BADGE_DATA_Y0), re-encode PNG
        let decoder = png::Decoder::new(Cursor::new(&png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut rgb = vec![0u8; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rgb).unwrap();

        let idx = (BADGE_DATA_Y0 * 2 * 128 + BADGE_DATA_X0 * 2) * 3;
        rgb[idx] ^= 0xFF;
        rgb[idx + 1] ^= 0xFF;
        rgb[idx + 2] ^= 0xFF;

        let mut corrupted_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut corrupted_png, 128, 128);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&rgb).unwrap();
        }

        // Flipping magic or payload yields MalformedBadgePng or InvalidBadgeChecksum
        let err = VisualContinuityCodec::decode_badge_png(&corrupted_png).unwrap_err();
        assert!(
            matches!(
                err,
                ContinuityError::MalformedBadgePng | ContinuityError::InvalidBadgeChecksum
            ),
            "unexpected error for corrupted badge: {err:?}"
        );

        // Flip a payload bit past the 4-byte magic (bit 40 -> byte 5) -> specifically InvalidBadgeChecksum
        let mut rgb2 = vec![0u8; rgb.len()];
        let decoder2 = png::Decoder::new(Cursor::new(&png_bytes));
        let mut reader2 = decoder2.read_info().unwrap();
        reader2.next_frame(&mut rgb2).unwrap();
        let bit_idx = 40usize;
        let gx = BADGE_DATA_X0 + (bit_idx % BADGE_DATA_W);
        let gy = BADGE_DATA_Y0 + (bit_idx / BADGE_DATA_W);
        let idx2 = (gy * 2 * 128 + gx * 2) * 3;
        rgb2[idx2] ^= 0xFF;
        rgb2[idx2 + 1] ^= 0xFF;
        rgb2[idx2 + 2] ^= 0xFF;

        let mut corrupted_payload_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut corrupted_payload_png, 128, 128);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&rgb2).unwrap();
        }
        assert_eq!(
            VisualContinuityCodec::decode_badge_png(&corrupted_payload_png),
            Err(ContinuityError::InvalidBadgeChecksum)
        );
    }

    #[test]
    fn test_uri_malformed_inputs_rejected() {
        let valid_uri = VisualContinuityCodec::to_uri(&sample_signed_frame());

        assert_eq!(
            VisualContinuityCodec::from_uri("https://example.com/abc"),
            Err(ContinuityError::MalformedUri)
        );
        assert_eq!(
            VisualContinuityCodec::from_uri(&valid_uri[..valid_uri.len() - 1]),
            Err(ContinuityError::MalformedUri)
        );
        assert_eq!(
            VisualContinuityCodec::from_uri(&format!("{valid_uri}A")),
            Err(ContinuityError::MalformedUri)
        );

        let mut bad_char_uri = valid_uri.clone();
        bad_char_uri.replace_range(
            CONTINUITY_URI_PREFIX.len()..CONTINUITY_URI_PREFIX.len() + 1,
            "!",
        );
        assert_eq!(
            VisualContinuityCodec::from_uri(&bad_char_uri),
            Err(ContinuityError::MalformedUri)
        );
    }
}
