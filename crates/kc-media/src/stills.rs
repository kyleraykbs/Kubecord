//! A few frames out of a short video or GIF, as plain pixels, to read the
//! writing in them.

use std::path::Path;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::error::{Error, Result};

/// Frames looked at: a GIF is seldom longer, and a video sent as one may be.
const FRAMES: usize = 400;
/// The longest to wait for the next frame.
const WAIT: gst::ClockTime = gst::ClockTime::from_seconds(5);

/// A picture, three bytes (red, green, blue) for each pixel, without gaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Still {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// Up to `most` frames of the file at `path`, spread over its length, each
/// made `width` wide. Blocks; run it off the main thread.
pub fn stills(path: &Path, width: u32, most: usize) -> Result<Vec<Still>> {
    crate::init()?;
    let pipeline = gst::parse::launch(&format!(
        // A few frames a second are plenty, and only those are made larger:
        // nobody waits for this, and it must not take the computer over.
        "filesrc name=file ! decodebin name=decode ! videorate drop-only=true max-rate=4 \
         ! videoconvert n-threads=1 ! videoscale method=lanczos n-threads=1 \
         ! video/x-raw,format=RGB,width={width},pixel-aspect-ratio=1/1 ! appsink name=sink sync=false max-buffers=2"
    ))
    .map_err(|error| Error::Message(format!("stills pipeline: {error}")))?
    .downcast::<gst::Pipeline>()
    .map_err(|_| Error::Message("stills pipeline is not a pipeline".into()))?;
    crate::decode_safely(pipeline.upcast_ref());
    pipeline.connect_deep_element_added(|_, _, element| {
        if element.find_property("max-threads").is_some_and(|property| property.value_type() == i32::static_type()) {
            element.set_property("max-threads", 1i32);
        }
    });
    let frames = run(&pipeline, path, most.max(1));
    let _ = pipeline.set_state(gst::State::Null);
    frames
}

fn run(pipeline: &gst::Pipeline, path: &Path, most: usize) -> Result<Vec<Still>> {
    if let Some(file) = pipeline.by_name("file") {
        file.set_property("location", path);
    }
    let sink = pipeline
        .by_name("sink")
        .and_then(|element| element.downcast::<gst_app::AppSink>().ok())
        .ok_or_else(|| Error::Message("stills appsink missing".into()))?;
    pipeline
        .set_state(gst::State::Playing)
        .map_err(|error| Error::Message(format!("stills start: {error}")))?;
    // How long it is may not be known: frames are kept evenly spread as they
    // come, every one at first, then every second, every fourth...
    let mut kept: Vec<Still> = Vec::new();
    let mut every = 1;
    for index in 0..FRAMES {
        let Some(sample) = sink.try_pull_sample(WAIT) else { break };
        if index % every != 0 {
            continue;
        }
        if kept.len() == most * 2 {
            let mut place = 0;
            kept.retain(|_| {
                place += 1;
                place % 2 == 1
            });
            every *= 2;
            if index % every != 0 {
                continue;
            }
        }
        kept.push(still(&sample)?);
    }
    if kept.is_empty() {
        return Err(Error::Message("no frame could be decoded".into()));
    }
    let step = kept.len().div_ceil(most);
    Ok(kept.into_iter().step_by(step).collect())
}

fn still(sample: &gst::Sample) -> Result<Still> {
    let bad = |what: &str| Error::Message(format!("stills frame: {what}"));
    let caps = sample.caps().and_then(|caps| caps.structure(0)).ok_or_else(|| bad("no caps"))?;
    let size = |name| caps.get::<i32>(name).ok().and_then(|size| usize::try_from(size).ok()).filter(|size| *size > 0);
    let (width, height) = size("width").zip(size("height")).ok_or_else(|| bad("no size"))?;
    let map = sample.buffer().ok_or_else(|| bad("no buffer"))?.map_readable().map_err(|_| bad("cannot be read"))?;
    // Each row ends on a multiple of four bytes.
    let row = (width * 3).next_multiple_of(4);
    let mut rgb = Vec::with_capacity(width * height * 3);
    for line in map.as_slice().chunks(row).take(height) {
        rgb.extend_from_slice(line.get(..width * 3).ok_or_else(|| bad("too short"))?);
    }
    if rgb.len() != width * height * 3 {
        return Err(bad("too short"));
    }
    Ok(Still { width, height, rgb })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_spread_out_and_at_the_width_asked() {
        if crate::init().is_err() || gst::ElementFactory::find("jpegenc").is_none() {
            return;
        }
        let path = std::env::temp_dir().join(format!("kc-stills-{}.avi", std::process::id()));
        let make = gst::parse::launch(&format!(
            "videotestsrc num-buffers=40 pattern=red ! video/x-raw,width=201,height=100,framerate=10/1 ! jpegenc ! avimux ! filesink location=\"{}\"",
            path.display()
        ))
        .unwrap();
        make.set_state(gst::State::Playing).unwrap();
        make.bus().unwrap().timed_pop_filtered(gst::ClockTime::NONE, &[gst::MessageType::Eos, gst::MessageType::Error]);
        make.set_state(gst::State::Null).unwrap();
        let frames = stills(&path, 402, 3);
        let _ = std::fs::remove_file(&path);
        let frames = frames.unwrap();
        assert!((2..=3).contains(&frames.len()), "{}", frames.len());
        for frame in frames {
            assert_eq!((frame.width, frame.height), (402, 200));
            let middle = &frame.rgb[(100 * 402 + 200) * 3..][..3];
            assert!(middle[0] > 200 && middle[1] < 60 && middle[2] < 60, "{middle:?}");
        }
        assert!(stills(Path::new("/nowhere.gif"), 100, 1).is_err());
    }
}
