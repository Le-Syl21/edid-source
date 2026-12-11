//! Read the raw EDID of every connected display, on Linux, Windows and macOS.
//!
//! This crate only fetches bytes. It does not decode them: hand them to an
//! EDID parser such as [piaf](https://crates.io/crates/piaf). Keeping the two
//! apart lets the parser stay free of I/O and of any operating system.
//!
//! ```no_run
//! for display in edid_source::connected_displays()? {
//!     println!("{}: {} bytes of EDID", display.connector, display.edid.len());
//! }
//! # Ok::<(), edid_source::Error>(())
//! ```
//!
//! # Where the bytes come from
//!
//! | Platform | Source |
//! |----------|--------|
//! | Linux    | `/sys/class/drm/<card>-<connector>/edid`, connectors whose `status` is `connected` |
//! | Windows  | the `EDID` value of each present monitor's device registry key (SetupAPI) |
//! | macOS    | Intel: `IODisplayEDID` of each `IODisplayConnect`. Apple silicon: `IOAVServiceCopyEDID` on each external `DCPAVServiceProxy` |
//!
//! Each source returns the EDID as the operating system read it from the
//! display. That copy can be incomplete: some drivers keep only the blocks
//! they could read, while the base block still counts the ones that are
//! missing. The bytes are returned as they are, so the parser decides what
//! to do with a short EDID.

#![cfg_attr(docsrs, feature(doc_cfg))]

use std::fmt;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod mac_match;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// One connected display and the EDID the operating system holds for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// A name for the connection, as the platform spells it: `card1-DP-1`
    /// on Linux, `\\.\DISPLAY1` on Windows, the display ID on macOS.
    pub connector: String,
    /// How the platform identifies this display, to match it with what a
    /// windowing library reports.
    pub id: PlatformId,
    /// The raw EDID: the 128-byte base block, then the extension blocks the
    /// operating system kept.
    pub edid: Vec<u8>,
}

/// How a platform identifies a display.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlatformId {
    /// A DRM connector: `card` is `card1`, `connector` is `DP-1`. Wayland
    /// compositors name their outputs after the connector; X servers often do
    /// too, though some drivers use their own names (`DisplayPort-0`).
    Drm {
        /// The DRM device, such as `card1`.
        card: String,
        /// The connector on that device, such as `DP-1` or `HDMI-A-1`.
        connector: String,
    },
    /// A Windows monitor device.
    Windows {
        /// The monitor's device instance ID, such as
        /// `DISPLAY\GSM5B09\5&2d8e4f1&0&UID4353`.
        instance_id: String,
        /// The GDI device name of the screen it shows, such as
        /// `\\.\DISPLAY1`, when the monitor is part of the desktop.
        /// Windows only reports it to a process in an interactive desktop
        /// session: a service, or a program started over SSH, gets `None`.
        gdi_device: Option<String>,
    },
    /// A macOS display.
    MacOs {
        /// The `CGDirectDisplayID` of the online display whose vendor,
        /// product and serial match the EDID's. `None` when no online
        /// display matches.
        display_id: Option<u32>,
    },
}

/// Why the displays could not be listed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The operating system refused or failed a call.
    Io(std::io::Error),
    /// This platform has no EDID source in this crate.
    Unsupported,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "could not read the displays' EDID: {e}"),
            Self::Unsupported => f.write_str("reading EDID is not supported on this platform"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Unsupported => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Every connected display with an EDID.
///
/// A display the operating system holds no EDID for is left out: a
/// projector on an analogue adapter, a virtual display, a panel that never
/// answered, and the built-in screen of an Apple silicon Mac, which macOS
/// does not expose an EDID for. An EDID shorter than its 128-byte base block, or one that does
/// not start with the EDID header, is left out too.
///
/// # Errors
///
/// [`Error::Io`] when the platform's display list cannot be read at all;
/// [`Error::Unsupported`] on a platform this crate has no source for.
pub fn connected_displays() -> Result<Vec<Display>, Error> {
    let mut displays = platform_displays()?;
    displays.retain(|d| has_edid_header(&d.edid));
    Ok(displays)
}

#[cfg(target_os = "linux")]
fn platform_displays() -> Result<Vec<Display>, Error> {
    linux::displays()
}

#[cfg(windows)]
fn platform_displays() -> Result<Vec<Display>, Error> {
    windows::displays()
}

#[cfg(target_os = "macos")]
fn platform_displays() -> Result<Vec<Display>, Error> {
    macos::displays()
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn platform_displays() -> Result<Vec<Display>, Error> {
    Err(Error::Unsupported)
}

const EDID_HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];

fn has_edid_header(bytes: &[u8]) -> bool {
    bytes.len() >= 128 && bytes[..8] == EDID_HEADER
}

#[cfg(test)]
mod tests {
    use super::has_edid_header;

    #[test]
    fn a_short_or_headerless_blob_is_not_an_edid() {
        let mut edid = vec![0u8; 128];
        assert!(!has_edid_header(&edid));
        edid[..8].copy_from_slice(&super::EDID_HEADER);
        assert!(has_edid_header(&edid));
        assert!(!has_edid_header(&edid[..64]));
    }
}
