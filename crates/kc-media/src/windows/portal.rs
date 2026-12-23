//! Choosing a screen, window or camera on Windows. There is no portal: the
//! interface shows its own picker ([`set_picker`]), and cameras come from
//! Media Foundation.

use std::sync::OnceLock;

use gstreamer as gst;
use gstreamer::prelude::*;
use tokio::sync::oneshot;

pub use super::surfaces::{Surface, Thumbnail, screens, thumbnail, windows};
use crate::error::{Error, Result};
pub use crate::sources::{ShareSources, set_share_sources};

/// The window a picker belongs to; there is only Kubecord's own.
#[derive(Clone, Copy, Debug)]
pub struct PickerParent;

/// The screen or window chosen to share.
pub struct ScreenCast {
    pub surface: Surface,
}

/// Shows the surfaces and answers with the one chosen, or `None`.
pub type Picker = Box<dyn Fn(Vec<Surface>, oneshot::Sender<Option<Surface>>) + Send + Sync>;

static PICKER: OnceLock<Picker> = OnceLock::new();

/// Sets how the person is asked. Called once, by the interface.
pub fn set_picker(picker: Picker) {
    let _ = PICKER.set(picker);
}

/// Asks what to share.
pub async fn request(parent: Option<&PickerParent>) -> Result<ScreenCast> {
    request_sources(parent, ShareSources::current()).await
}

/// Like [`request`], offering only `sources`.
pub async fn request_sources(_parent: Option<&PickerParent>, sources: ShareSources) -> Result<ScreenCast> {
    let mut surfaces = Vec::new();
    if sources != ShareSources::Window {
        surfaces.extend(super::surfaces::screens());
    }
    if sources != ShareSources::Screen {
        surfaces.extend(super::surfaces::windows());
    }
    let picker = PICKER.get().ok_or_else(|| Error::Message("no screen picker".into()))?;
    let (chosen, answer) = oneshot::channel();
    picker(surfaces, chosen);
    match answer.await {
        Ok(Some(surface)) => Ok(ScreenCast { surface }),
        _ => Err(Error::Cancelled),
    }
}

#[derive(Clone, Debug)]
pub struct CameraChoice {
    /// Its place in the list; Windows has no numbers for cameras.
    pub node_id: u32,
    pub name: String,
    /// What `mfvideosrc` opens it by.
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
    let provider = gst::DeviceProviderFactory::by_name("mfdeviceprovider")
        .ok_or_else(|| Error::Message("the Media Foundation plugin is missing".into()))?;
    Ok(provider
        .devices()
        .into_iter()
        .filter(|device| device.has_classes("Video/Source"))
        .zip(1..)
        .filter_map(|(device, node_id)| {
            let path = device.properties()?.get::<String>("device.path").ok()?;
            Some(CameraChoice {
                node_id,
                name: device.display_name().to_string(),
                device_path: Some(path),
            })
        })
        .collect())
}

/// The first camera.
pub async fn request_camera() -> Result<Option<CameraCast>> {
    Ok(request_cameras().await?.and_then(|access| access.preferred()))
}
