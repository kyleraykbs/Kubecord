//! Choosing a screen, window or camera on macOS: the system's own picker
//! (see `screen`), and AVFoundation's cameras.

use gstreamer as gst;
use gstreamer::prelude::*;

use crate::error::{Error, Result};
pub use crate::sources::{ShareSources, set_share_sources};

/// The window a picker belongs to; there is only Kubecord's own.
#[derive(Clone, Copy, Debug)]
pub struct PickerParent;

/// The screen or window chosen to share.
pub struct ScreenCast {
    // Stopped before the choice is let go.
    pub(crate) capture: Option<super::screen::Capture>,
    pub(crate) chosen: super::screen::Chosen,
}

/// Asks what to share.
pub async fn request(parent: Option<&PickerParent>) -> Result<ScreenCast> {
    request_sources(parent, ShareSources::current()).await
}

/// Like [`request`], offering only `sources`.
pub async fn request_sources(_parent: Option<&PickerParent>, sources: ShareSources) -> Result<ScreenCast> {
    Ok(ScreenCast { capture: None, chosen: super::screen::choose(sources).await? })
}

#[derive(Clone, Debug)]
pub struct CameraChoice {
    /// Its place in AVFoundation's list, which `avfvideosrc` opens it by.
    pub node_id: u32,
    pub name: String,
    /// The name that stays the same when it is taken out and put back.
    pub device_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CameraAccess {
    pub cameras: Vec<CameraChoice>,
}

impl CameraAccess {
    pub fn select(&self, node_id: u32) -> Option<CameraCast> {
        self.cameras.iter().find(|camera| camera.node_id == node_id).cloned()
    }

    pub fn preferred(&self) -> Option<CameraCast> {
        self.cameras.first().cloned()
    }
}

/// The camera chosen: nothing has to be kept open for it.
pub type CameraCast = CameraChoice;

/// Lists the cameras.
pub async fn request_cameras() -> Result<Option<CameraAccess>> {
    let cameras = tokio::task::spawn_blocking(cameras)
        .await
        .map_err(|error| Error::Message(error.to_string()))??;
    Ok((!cameras.is_empty()).then_some(CameraAccess { cameras }))
}

fn cameras() -> Result<Vec<CameraChoice>> {
    crate::init()?;
    let provider = gst::DeviceProviderFactory::by_name("avfdeviceprovider")
        .ok_or_else(|| Error::Message("the AVFoundation plugin is missing".into()))?;
    Ok(provider
        .devices()
        .into_iter()
        .filter(|device| device.has_classes("Video/Source"))
        .filter_map(|device| {
            Some(CameraChoice {
                node_id: u32::try_from(device.property::<i32>("device-index")).ok()?,
                name: device.display_name().to_string(),
                device_path: device.properties().and_then(|known| known.get::<String>("avf.unique_id").ok()),
            })
        })
        .collect())
}

/// The first camera.
pub async fn request_camera() -> Result<Option<CameraCast>> {
    Ok(request_cameras().await?.and_then(|access| access.preferred()))
}
