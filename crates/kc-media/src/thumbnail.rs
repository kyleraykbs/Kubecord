//! Stills of a Go Live stream, for the preview Discord shows people who
//! hover it: one keyframe decoded and made a small JPEG.

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::error::{Error, Result};

/// The size of the preview the web client uploads (16:9).
pub const PREVIEW_WIDTH: u32 = 512;
pub const PREVIEW_HEIGHT: u32 = 288;

/// The longest a single frame may take to decode and encode.
const TIMEOUT: gst::ClockTime = gst::ClockTime::from_seconds(5);

/// Decodes one H.264 keyframe (an Annex-B access unit carrying its SPS and
/// PPS) into a [`PREVIEW_WIDTH`]×[`PREVIEW_HEIGHT`] JPEG, letterboxed when
/// the picture is not 16:9. Blocks; run it off the async runtime.
pub fn keyframe_jpeg(keyframe: &[u8]) -> Result<Vec<u8>> {
    gst::init().map_err(|error| Error::Message(format!("gstreamer init: {error}")))?;
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time caps=video/x-h264,stream-format=byte-stream,alignment=au \
         ! h264parse ! avdec_h264 ! videoconvert ! videoscale add-borders=true \
         ! video/x-raw,width={PREVIEW_WIDTH},height={PREVIEW_HEIGHT},pixel-aspect-ratio=1/1 \
         ! jpegenc quality=80 ! appsink name=sink sync=false"
    ))
    .map_err(|error| Error::Message(format!("preview pipeline: {error}")))?
    .downcast::<gst::Pipeline>()
    .map_err(|_| Error::Message("preview pipeline is not a pipeline".into()))?;
    let result = run(&pipeline, keyframe);
    let _ = pipeline.set_state(gst::State::Null);
    result
}

fn run(pipeline: &gst::Pipeline, keyframe: &[u8]) -> Result<Vec<u8>> {
    let source = pipeline
        .by_name("src")
        .and_then(|element| element.downcast::<gst_app::AppSrc>().ok())
        .ok_or_else(|| Error::Message("preview appsrc missing".into()))?;
    let sink = pipeline
        .by_name("sink")
        .and_then(|element| element.downcast::<gst_app::AppSink>().ok())
        .ok_or_else(|| Error::Message("preview appsink missing".into()))?;
    pipeline
        .set_state(gst::State::Playing)
        .map_err(|error| Error::Message(format!("preview start: {error}")))?;
    let mut buffer = gst::Buffer::from_slice(keyframe.to_vec());
    if let Some(buffer) = buffer.get_mut() {
        buffer.set_pts(gst::ClockTime::ZERO);
    }
    source
        .push_buffer(buffer)
        .map_err(|error| Error::Message(format!("preview push: {error:?}")))?;
    // The end lets the decoder give up the one frame it holds.
    let _ = source.end_of_stream();
    let sample = sink
        .try_pull_sample(TIMEOUT)
        .ok_or_else(|| Error::Message("the keyframe did not decode".into()))?;
    let buffer = sample
        .buffer()
        .ok_or_else(|| Error::Message("preview sample has no buffer".into()))?;
    let map = buffer
        .map_readable()
        .map_err(|error| Error::Message(format!("preview map: {error}")))?;
    Ok(map.as_slice().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
        let mut index = 2;
        while index + 9 < jpeg.len() {
            if jpeg[index] != 0xFF {
                return None;
            }
            let marker = jpeg[index + 1];
            let length = u16::from_be_bytes([jpeg[index + 2], jpeg[index + 3]]) as usize;
            if matches!(marker, 0xC0 | 0xC2) {
                let height = u16::from_be_bytes([jpeg[index + 5], jpeg[index + 6]]);
                let width = u16::from_be_bytes([jpeg[index + 7], jpeg[index + 8]]);
                return Some((u32::from(width), u32::from(height)));
            }
            index += 2 + length;
        }
        None
    }

    #[test]
    fn a_keyframe_becomes_a_preview_sized_jpeg() {
        let frames = crate::decode::test_pattern(3, 30).unwrap();
        let keyframe = frames
            .iter()
            .find(|frame| crate::video::is_keyframe(frame))
            .unwrap();
        let jpeg = keyframe_jpeg(keyframe).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(jpeg_size(&jpeg), Some((PREVIEW_WIDTH, PREVIEW_HEIGHT)));
    }
}
