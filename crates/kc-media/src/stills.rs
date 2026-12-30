//! A few frames out of a short video or GIF, as plain pixels, to read the
//! writing in them.

use std::path::Path;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::error::{Error, Result};

/// Frames looked at: a GIF is seldom longer, and a video sent as one may be.
const FRAMES: usize = 400;
/// The least time between two of them.
const APART: gst::ClockTime = gst::ClockTime::from_mseconds(250);
/// The longest to wait for the next frame.
const WAIT: gst::ClockTime = gst::ClockTime::from_seconds(crate::patience(5).as_secs());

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
        // (Not `videorate`: it ends the whole program over a frame that lasts
        // no time, as a still WebP or a GIF of one frame has.)
        "filesrc name=file ! decodebin name=decode ! identity name=pace \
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
    if let Some(pad) = pipeline.by_name("pace").and_then(|pace| pace.static_pad("src")) {
        let kept = std::sync::Mutex::new(None::<gst::ClockTime>);
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            let Some(at) = info.buffer().and_then(|buffer| buffer.pts()) else { return gst::PadProbeReturn::Ok };
            let mut kept = kept.lock().unwrap_or_else(|broken| broken.into_inner());
            // One that goes back in time is kept: it starts anew.
            if kept.is_some_and(|kept| at >= kept && at - kept < APART) {
                return gst::PadProbeReturn::Drop;
            }
            *kept = Some(at);
            gst::PadProbeReturn::Ok
        });
    }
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
        let make = gst::parse::launch(concat!(
            "videotestsrc num-buffers=40 pattern=red ! video/x-raw,width=201,height=100,framerate=10/1 ! jpegenc ! avimux ! filesink name=file"
        ))
        .unwrap();
        // Not in the line above: it would lose the backslashes of Windows.
        make.downcast_ref::<gst::Pipeline>().unwrap().by_name("file").unwrap().set_property("location", &path);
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

    /// A still picture is one frame that lasts no time: `videorate` ended
    /// the whole program over any WebP.
    #[test]
    fn a_still_picture_does_not_end_the_program() {
        // One pixel.
        let webp = b"RIFF\x1a\0\0\0WEBPVP8L\x0d\0\0\0\x2f\0\0\0\x10\x07\x10\x11\x11\x88\x88\xfe\x07\0";
        let path = std::env::temp_dir().join(format!("kc-stills-{}.webp", std::process::id()));
        std::fs::write(&path, webp).unwrap();
        let frames = stills(&path, 32, 3);
        let _ = std::fs::remove_file(&path);
        // None where nothing installed reads WebP.
        for frame in frames.unwrap_or_default() {
            assert_eq!((frame.width, frame.height), (32, 32));
        }
    }

    /// Every file in `KC_STILLS_DIR`: a frame of each, or why not.
    #[test]
    #[ignore = "needs a folder of GIFs"]
    fn a_folder_of_gifs_is_read() {
        let dir = std::env::var_os("KC_STILLS_DIR").expect("KC_STILLS_DIR");
        let files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|file| file.path()).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let read = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    while let Some(file) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let began = std::time::Instant::now();
                        let name = file.file_name().unwrap_or_default().to_string_lossy();
                        match stills(file, 1000, 3) {
                            Ok(_) => { read.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                            Err(error) => eprintln!("none: {name}: {error}"),
                        }
                        if began.elapsed().as_secs() >= 3 {
                            eprintln!("slow: {name}: {:?}", began.elapsed());
                        }
                    }
                });
            }
        });
        eprintln!("{} of {} read", read.into_inner(), files.len());
    }
}
