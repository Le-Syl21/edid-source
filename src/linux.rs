//! Linux: the kernel's DRM connectors in sysfs.
//!
//! The kernel reads the EDID from the display over DDC when a connector
//! comes up and exposes it unchanged, so the bytes are the same under
//! Wayland, under X and on a bare console.

use std::fs;
use std::io;
use std::path::Path;

use crate::{Display, Error, PlatformId};

const DRM: &str = "/sys/class/drm";

pub(crate) fn displays() -> Result<Vec<Display>, Error> {
    displays_in(Path::new(DRM))
}

/// The connected connectors under a `/sys/class/drm`-shaped directory.
pub(crate) fn displays_in(root: &Path) -> Result<Vec<Display>, Error> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        // No DRM at all (a container, a headless box): no displays.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut displays = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // `card1-DP-1`: a connector. `card1` alone is the device, and
        // `renderD128` has no connectors.
        let Some((card, connector)) = name.split_once('-') else {
            continue;
        };
        if !card.starts_with("card") {
            continue;
        }
        let dir = entry.path();
        let connected =
            fs::read_to_string(dir.join("status")).is_ok_and(|s| s.trim() == "connected");
        if !connected {
            continue;
        }
        // A connector the kernel could not read an EDID from has an empty
        // file; a permission problem is not worth failing the whole list.
        let Ok(edid) = fs::read(dir.join("edid")) else {
            continue;
        };
        if edid.is_empty() {
            continue;
        }
        displays.push(Display {
            connector: name.clone(),
            id: PlatformId::Drm {
                card: card.to_owned(),
                connector: connector.to_owned(),
            },
            edid,
        });
    }
    // Directory order is arbitrary; give callers a stable one.
    displays.sort_by(|a, b| a.connector.cmp(&b.connector));
    Ok(displays)
}

#[cfg(test)]
mod tests {
    use super::displays_in;
    use crate::PlatformId;
    use std::fs;

    fn connector(root: &std::path::Path, name: &str, status: &str, edid: &[u8]) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("status"), format!("{status}\n")).unwrap();
        fs::write(dir.join("edid"), edid).unwrap();
    }

    #[test]
    fn keeps_connected_connectors_with_an_edid() {
        let root = std::env::temp_dir().join(format!("edid-source-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        connector(&root, "card1-DP-1", "connected", &[1, 2, 3]);
        connector(&root, "card1-DP-2", "disconnected", &[]);
        connector(&root, "card1-HDMI-A-1", "connected", &[]);
        connector(&root, "card0-eDP-1", "connected", &[4]);
        fs::create_dir_all(root.join("card1")).unwrap();
        fs::create_dir_all(root.join("renderD128")).unwrap();

        let found = displays_in(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();

        let names: Vec<_> = found.iter().map(|d| d.connector.as_str()).collect();
        assert_eq!(names, ["card0-eDP-1", "card1-DP-1"]);
        assert_eq!(
            found[1].id,
            PlatformId::Drm {
                card: "card1".into(),
                connector: "DP-1".into()
            }
        );
        assert_eq!(found[1].edid, [1, 2, 3]);
    }

    #[test]
    fn no_drm_directory_means_no_displays() {
        let root = std::env::temp_dir().join("edid-source-test-missing");
        assert_eq!(displays_in(&root).unwrap(), Vec::<crate::Display>::new());
    }
}
