use std::io::Cursor;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use agent_types::LogicalRect;
use pipewire as pw;
use pw::{properties::properties, spa};
use spa::param::format::{MediaSubtype, MediaType};
use spa::param::format_utils;
use spa::param::video::VideoFormat;
use spa::pod::Pod;
use tracing::{debug, warn};

use crate::error::VisionError;
use crate::tile_diff::{DirtyRegion, FrameDiff, TileDiffer};

#[derive(Clone, Debug)]
pub struct LatestFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub diff: FrameDiff,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CroppedFrame {
    pub region: DirtyRegion,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct LatestFrameBuffer {
    inner: Arc<Mutex<Option<LatestFrame>>>,
}

impl LatestFrameBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn overwrite(&self, frame: LatestFrame) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(frame);
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> Option<LatestFrame> {
        self.inner.lock().ok().and_then(|g| g.clone())
    }
}

pub fn mask_overlay_regions(rgba: &mut [u8], width: u32, height: u32, masks: &[LogicalRect]) {
    if width == 0 || height == 0 || masks.is_empty() {
        return;
    }
    let stride = (width as usize).saturating_mul(4);
    if rgba.len() < stride.saturating_mul(height as usize) {
        return;
    }

    for rect in masks {
        let x0 = u32::try_from(rect.x.max(0)).unwrap_or(0).min(width);
        let y0 = u32::try_from(rect.y.max(0)).unwrap_or(0).min(height);
        let x1 = x0.saturating_add(rect.width).min(width);
        let y1 = y0.saturating_add(rect.height).min(height);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let row_bytes = ((x1 - x0) as usize).saturating_mul(4);
        let x_byte = (x0 as usize).saturating_mul(4);
        for y in y0..y1 {
            let start = (y as usize).saturating_mul(stride) + x_byte;
            rgba[start..start + row_bytes].fill(0);
        }
    }
}

#[must_use]
pub fn crop_dirty_region(frame: &LatestFrame) -> Option<CroppedFrame> {
    if frame.diff.dirty_tiles.is_empty() || frame.width == 0 || frame.height == 0 {
        return None;
    }
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0_u32;
    let mut max_y = 0_u32;

    for tile in &frame.diff.dirty_tiles {
        min_x = min_x.min(tile.x);
        min_y = min_y.min(tile.y);
        max_x = max_x
            .max(tile.x.saturating_add(tile.width))
            .min(frame.width);
        max_y = max_y
            .max(tile.y.saturating_add(tile.height))
            .min(frame.height);
    }

    if min_x >= max_x || min_y >= max_y {
        return None;
    }

    let crop_w = max_x - min_x;
    let crop_h = max_y - min_y;
    let src_stride = (frame.width as usize).saturating_mul(4);
    let dst_row_bytes = (crop_w as usize).saturating_mul(4);
    let mut cropped = Vec::with_capacity(dst_row_bytes.saturating_mul(crop_h as usize));
    let x_byte = (min_x as usize).saturating_mul(4);

    for y in min_y..max_y {
        let start = (y as usize).saturating_mul(src_stride) + x_byte;
        if start + dst_row_bytes <= frame.rgba.len() {
            cropped.extend_from_slice(&frame.rgba[start..start + dst_row_bytes]);
        }
    }

    Some(CroppedFrame {
        region: DirtyRegion {
            x: min_x,
            y: min_y,
            width: crop_w,
            height: crop_h,
        },
        rgba: cropped,
    })
}

pub struct PipeWireVideoCapture {
    stop_tx: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl PipeWireVideoCapture {
    pub fn spawn(
        pipewire_fd: OwnedFd,
        node_id: u32,
        buffer: LatestFrameBuffer,
        overlay_masks: Arc<Mutex<Vec<LogicalRect>>>,
        let_model_see_overlay: bool,
    ) -> Result<Self, VisionError> {
        let (stop_tx, stop_rx) = pw::channel::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vaansen-pw-video".to_owned())
            .spawn(move || {
                if let Err(err) = run_video_loop(
                    pipewire_fd,
                    node_id,
                    buffer,
                    overlay_masks,
                    let_model_see_overlay,
                    stop_rx,
                ) {
                    warn!(?err, "pipewire video capture loop exited with error");
                }
            })?;

        Ok(Self {
            stop_tx,
            thread: Some(thread),
        })
    }
}

impl Drop for PipeWireVideoCapture {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct VideoUserData {
    width: u32,
    height: u32,
    is_bgra: bool,
    differ: TileDiffer,
    buffer: LatestFrameBuffer,
    overlay_masks: Arc<Mutex<Vec<LogicalRect>>>,
    let_model_see_overlay: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn run_video_loop(
    pipewire_fd: OwnedFd,
    node_id: u32,
    buffer: LatestFrameBuffer,
    overlay_masks: Arc<Mutex<Vec<LogicalRect>>>,
    let_model_see_overlay: bool,
    stop_rx: pw::channel::Receiver<()>,
) -> Result<(), VisionError> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let mainloop_quit = mainloop.clone();
    let _stop_listener = stop_rx.attach(mainloop.loop_(), move |_| {
        mainloop_quit.quit();
    });

    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_fd_rc(pipewire_fd, None)?;

    let props = properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };

    let stream = pw::stream::StreamBox::new(&core, "vaansen-screen-capture", props)?;
    let user_data = VideoUserData {
        width: 0,
        height: 0,
        is_bgra: true,
        differ: TileDiffer::new(),
        buffer,
        overlay_masks,
        let_model_see_overlay,
    };

    let _listener = stream
        .add_local_listener_with_user_data(user_data)
        .param_changed(|_, user_data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if let Ok((MediaType::Video, MediaSubtype::Raw)) = format_utils::parse_format(param) {
                let mut info = spa::param::video::VideoInfoRaw::new();
                if info.parse(param).is_ok() {
                    user_data.width = info.size().width;
                    user_data.height = info.size().height;
                    user_data.is_bgra =
                        matches!(info.format(), VideoFormat::BGRA | VideoFormat::BGRx);
                    debug!(
                        width = user_data.width,
                        height = user_data.height,
                        format = ?info.format(),
                        "pipewire video format negotiated"
                    );
                }
            }
        })
        .process(|stream, user_data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            if user_data.width == 0 || user_data.height == 0 {
                return;
            }
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else {
                return;
            };
            let chunk_bytes = data.chunk().size() as usize;
            let Some(raw) = data.data() else {
                return;
            };
            let expected = (user_data.width as usize)
                .saturating_mul(user_data.height as usize)
                .saturating_mul(4);
            if chunk_bytes < expected || raw.len() < expected {
                return;
            }

            let mut rgba = raw[..expected].to_vec();
            if user_data.is_bgra {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
            }

            if !user_data.let_model_see_overlay
                && let Ok(masks) = user_data.overlay_masks.lock()
            {
                mask_overlay_regions(&mut rgba, user_data.width, user_data.height, &masks);
            }

            if let Ok(diff) = user_data
                .differ
                .diff_rgba(&rgba, user_data.width, user_data.height)
                && !diff.dirty_tiles.is_empty()
            {
                user_data.buffer.overwrite(LatestFrame {
                    width: user_data.width,
                    height: user_data.height,
                    rgba,
                    diff,
                    timestamp_ms: now_ms(),
                });
            }
        })
        .register()?;

    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: vec![
            spa::pod::Property::new(
                spa::param::format::FormatProperties::MediaType.as_raw(),
                spa::pod::Value::Id(spa::utils::Id(MediaType::Video.as_raw())),
            ),
            spa::pod::Property::new(
                spa::param::format::FormatProperties::MediaSubtype.as_raw(),
                spa::pod::Value::Id(spa::utils::Id(MediaSubtype::Raw.as_raw())),
            ),
            spa::pod::Property::new(
                spa::param::format::FormatProperties::VideoFormat.as_raw(),
                spa::pod::Value::Choice(spa::pod::ChoiceValue::Id(spa::utils::Choice(
                    spa::utils::ChoiceFlags::empty(),
                    spa::utils::ChoiceEnum::Enum {
                        default: spa::utils::Id(VideoFormat::BGRx.as_raw()),
                        alternatives: vec![
                            spa::utils::Id(VideoFormat::BGRx.as_raw()),
                            spa::utils::Id(VideoFormat::BGRA.as_raw()),
                            spa::utils::Id(VideoFormat::RGBA.as_raw()),
                        ],
                    },
                ))),
            ),
        ],
    };
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .map_err(|_| VisionError::SpaPodSerialize)?
    .0
    .into_inner();

    let pod = Pod::from_bytes(&values).ok_or(VisionError::SpaPodInvalid)?;
    let mut params = [pod];

    stream.connect(
        spa::utils::Direction::Input,
        Some(node_id),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;

    mainloop.run();
    Ok(())
}

/// Encodes a downscaled 24-bit BMP of `frame` as base64 for multimodal VLM input (`llama-server`).
#[must_use]
pub fn encode_downscaled_bmp_base64(frame: &LatestFrame, max_width: u32) -> Option<String> {
    encode_downscaled_som_bmp_base64(frame, max_width, &[])
}

/// Encodes a downscaled 24-bit BMP with Set-of-Mark `#N` bounding boxes and badges drawn on the image.
/// `boxes` use physical frame pixel coordinates matching `frame.width` x `frame.height`.
#[must_use]
pub fn encode_downscaled_som_bmp_base64(
    frame: &LatestFrame,
    max_width: u32,
    boxes: &[(usize, LogicalRect)],
) -> Option<String> {
    if frame.width == 0 || frame.height == 0 || max_width == 0 {
        return None;
    }
    let scale = if frame.width > max_width {
        (frame.width as f64) / (max_width as f64)
    } else {
        1.0
    };
    let out_w = ((frame.width as f64) / scale).round().max(1.0) as u32;
    let out_h = ((frame.height as f64) / scale).round().max(1.0) as u32;

    // Build top-down RGB buffer so we can draw Set-of-Mark boxes cleanly before BMP packing.
    let mut rgb = vec![0_u8; (out_w * out_h * 3) as usize];
    for oy in 0..out_h {
        let sy = (((oy as f64) * scale) as u32).min(frame.height - 1);
        for ox in 0..out_w {
            let sx = (((ox as f64) * scale) as u32).min(frame.width - 1);
            let src_idx = ((sy * frame.width + sx) * 4) as usize;
            let dst_idx = ((oy * out_w + ox) * 3) as usize;
            if src_idx + 2 < frame.rgba.len() {
                rgb[dst_idx] = frame.rgba[src_idx];
                rgb[dst_idx + 1] = frame.rgba[src_idx + 1];
                rgb[dst_idx + 2] = frame.rgba[src_idx + 2];
            }
        }
    }

    for (idx, rect) in boxes {
        let x0 = ((rect.x.max(0) as f64) / scale).round() as i32;
        let y0 = ((rect.y.max(0) as f64) / scale).round() as i32;
        let x1 = (((rect.x.max(0) as u32 + rect.width) as f64) / scale).round() as i32;
        let y1 = (((rect.y.max(0) as u32 + rect.height) as f64) / scale).round() as i32;
        draw_som_box(&mut rgb, out_w, out_h, [x0, y0, x1, y1], *idx);
    }

    let row_bytes = out_w.checked_mul(3)?;
    let row_stride = (row_bytes + 3) & !3;
    let pixel_bytes = row_stride.checked_mul(out_h)?;
    let file_size = 54_u32.checked_add(pixel_bytes)?;

    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&54_u32.to_le_bytes());
    bmp.extend_from_slice(&40_u32.to_le_bytes());
    bmp.extend_from_slice(&(out_w as i32).to_le_bytes());
    bmp.extend_from_slice(&(out_h as i32).to_le_bytes());
    bmp.extend_from_slice(&1_u16.to_le_bytes());
    bmp.extend_from_slice(&24_u16.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&pixel_bytes.to_le_bytes());
    bmp.extend_from_slice(&[0_u8; 16]);

    let pad = (row_stride - row_bytes) as usize;
    for oy in (0..out_h).rev() {
        let row_start = (oy * out_w * 3) as usize;
        for ox in 0..out_w {
            let idx = row_start + (ox * 3) as usize;
            bmp.push(rgb[idx + 2]); // B
            bmp.push(rgb[idx + 1]); // G
            bmp.push(rgb[idx]); // R
        }
        bmp.resize(bmp.len() + pad, 0);
    }

    Some(base64_encode(&bmp))
}

fn put_rgb(rgb: &mut [u8], w: u32, h: u32, x: i32, y: i32, color: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
        let idx = (((y as u32) * w + (x as u32)) * 3) as usize;
        rgb[idx..idx + 3].copy_from_slice(&color);
    }
}

fn draw_som_box(rgb: &mut [u8], w: u32, h: u32, bounds: [i32; 4], id: usize) {
    let [x0, y0, x1, y1] = bounds;
    let border = [255_u8, 220, 0];
    let bg = [18_u8, 18, 22];
    let x_end = x1.max(x0 + 6);
    let y_end = y1.max(y0 + 6);
    for t in 0..2 {
        for x in x0..=x_end {
            put_rgb(rgb, w, h, x, y0 + t, border);
            put_rgb(rgb, w, h, x, y_end - t, border);
        }
        for y in y0..=y_end {
            put_rgb(rgb, w, h, x0 + t, y, border);
            put_rgb(rgb, w, h, x_end - t, y, border);
        }
    }

    let label = id.to_string();
    let badge_w = (label.len() as i32) * 8 + 4;
    let badge_h = 13_i32;
    for by in y0..(y0 + badge_h) {
        for bx in x0..(x0 + badge_w) {
            put_rgb(rgb, w, h, bx, by, bg);
        }
    }
    for (ci, ch) in label.bytes().enumerate() {
        let glyph = digit_glyph_3x5(ch);
        let gx = x0 + 2 + (ci as i32) * 8;
        let gy = y0 + 2;
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if (bits >> (2 - col)) & 1 == 1 {
                    for sy in 0..2 {
                        for sx in 0..2 {
                            put_rgb(
                                rgb,
                                w,
                                h,
                                gx + col * 2 + sx,
                                gy + (row as i32) * 2 + sy,
                                border,
                            );
                        }
                    }
                }
            }
        }
    }
}

fn digit_glyph_3x5(ch: u8) -> [u8; 5] {
    match ch {
        b'0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        b'1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        b'2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        b'3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        b'4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        b'5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        b'6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        b'7' => [0b111, 0b001, 0b001, 0b010, 0b010],
        b'8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        b'9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        _ => [0b000, 0b000, 0b000, 0b000, 0b000],
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_overlay_region_and_crops_only_dirty_bbox() {
        let width = 128_u32;
        let height = 128_u32;
        let mut frame_a = vec![0x11_u8; (width * height * 4) as usize];
        let mut frame_b = frame_a.clone();

        // Mutate pixel inside overlay mask (10, 10) AND outside mask (80, 80)
        let masked_px = ((10 * width + 10) * 4) as usize;
        frame_b[masked_px] = 0xEE;
        let real_px = ((80 * width + 80) * 4) as usize;
        frame_b[real_px] = 0xAA;

        let masks = [LogicalRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        }];
        mask_overlay_regions(&mut frame_a, width, height, &masks);
        mask_overlay_regions(&mut frame_b, width, height, &masks);

        let mut differ = TileDiffer::new();
        let _ = differ.diff_rgba(&frame_a, width, height).expect("frame_a");
        let diff = differ.diff_rgba(&frame_b, width, height).expect("frame_b");

        // Masked tile (0,0) must NOT appear dirty; only tile (64,64) is dirty
        assert_eq!(diff.dirty_tiles.len(), 1);
        assert_eq!(diff.dirty_tiles[0].x, 64);
        assert_eq!(diff.dirty_tiles[0].y, 64);

        let latest = LatestFrame {
            width,
            height,
            rgba: frame_b,
            diff,
            timestamp_ms: 1,
        };
        let crop = crop_dirty_region(&latest).expect("crop");
        assert_eq!(
            crop.region,
            DirtyRegion {
                x: 64,
                y: 64,
                width: 64,
                height: 64
            }
        );
        assert_eq!(crop.rgba.len(), 64 * 64 * 4);
    }
}
