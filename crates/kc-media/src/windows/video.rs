//! Capturing a screen, a window or a camera on Windows.

use std::sync::Arc;

use super::*;
use crate::elements::quoted;

impl VideoSource {
    /// Captures the chosen screen or window.
    pub fn screen(
        screen: crate::portal::ScreenCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        crate::init()?;
        let surface = &screen.surface;
        // Windows Graphics Capture for a window: it sees windows that others
        // cover. Desktop duplication for a screen: no yellow border.
        let source = if surface.window {
            format!("d3d11screencapturesrc name=src capture-api=wgc window-handle={}", surface.handle)
        } else {
            format!("d3d11screencapturesrc name=src monitor-handle={}", surface.handle)
        };
        let source = format!("{source} show-cursor=true do-timestamp=true");
        let descriptions = encoder_descriptions(&settings, |hardware| {
            screen_description_from(&source, &settings, hardware)
        });
        let mut started = Self::start_with_fallback(descriptions, 1000 / settings.fps.max(1), on_frame, |_| Ok(()))?;
        started._portal = Some(screen);
        Ok(started)
    }

    /// Captures the chosen camera, in the best format it delivers.
    pub fn camera_portal(
        camera: crate::portal::CameraCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        crate::init()?;
        let device = camera
            .device_path
            .as_deref()
            .map(|path| format!(" device-path={}", quoted(path)))
            .unwrap_or_default();
        let on_frame = Arc::new(std::sync::Mutex::new(on_frame));
        let inputs = camera_inputs(&settings);
        let last = inputs.len() - 1;
        let mut problem = None;
        let mut silent = false;
        for (index, input) in inputs.iter().enumerate() {
            // A camera that took a format and delivered nothing is then
            // taken as it comes, so a dead one costs the wait only once.
            if silent && index < last {
                continue;
            }
            let source = format!("mfvideosrc name=src do-timestamp=true{device} ! {input}");
            let descriptions = encoder_descriptions(&settings, |hardware| {
                camera_description(&source, &settings, hardware)
            });
            let on_frame = on_frame.clone();
            let deliver = move |frame| {
                if let Ok(mut on_frame) = on_frame.lock() {
                    on_frame(frame);
                }
            };
            let started = Self::start_with_fallback(descriptions, 1000 / settings.fps.max(1), deliver, |pipeline| {
                guard_mjpeg(pipeline);
                Ok(())
            })
            .map_err(StartFailure::Refused)
            .and_then(|source| {
                if index < last {
                    source.wait_for_first_frame(CAMERA_FORMAT_WAIT)?;
                }
                Ok(source)
            });
            match started {
                Ok(mut source) => {
                    tracing::info!(input, "camera format selected");
                    source._camera = Some(camera);
                    return Ok(source);
                }
                Err(StartFailure::Refused(error)) => problem = Some(error),
                Err(StartFailure::Silent) => {
                    silent = true;
                    problem = Some(Error::Message("no frame in time".into()));
                }
            }
        }
        Err(problem.unwrap_or_else(|| Error::Message("the camera could not be opened".into())))
    }
}
