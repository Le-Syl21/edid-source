//! Windows: the monitor devices' registry keys, through SetupAPI.
//!
//! Windows keeps the EDID it read from each monitor in that monitor's device
//! key. The registry also remembers every monitor ever plugged in, so the
//! list comes from SetupAPI's *present* monitors rather than from walking
//! `HKLM\SYSTEM\CurrentControlSet\Enum\DISPLAY`, which would return stale
//! EDIDs for screens long gone.

use std::collections::HashMap;
use std::io;
use std::mem::size_of;
use std::ptr;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DICS_FLAG_GLOBAL, DIGCF_PRESENT, DIREG_DEV, GUID_DEVCLASS_MONITOR, SP_DEVINFO_DATA,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiOpenDevRegKey,
};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Gdi::{
    DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, EnumDisplayDevicesW,
};
use windows_sys::Win32::System::Registry::{HKEY, KEY_READ, RegCloseKey, RegQueryValueExW};

use crate::{Display, Error, PlatformId};

/// `EDD_GET_DEVICE_INTERFACE_NAME`: report a monitor's device interface path
/// in `DeviceID`, which carries its instance ID.
const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 0x0000_0001;

pub(crate) fn displays() -> Result<Vec<Display>, Error> {
    let gdi = gdi_devices_by_instance();
    let mut displays = Vec::new();
    // SAFETY: a null enumerator and parent window are allowed; the class GUID
    // is a static.
    let set = unsafe {
        SetupDiGetClassDevsW(
            &GUID_DEVCLASS_MONITOR,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT,
        )
    };
    if set == INVALID_HANDLE_VALUE as isize || set == 0 {
        return Err(io::Error::last_os_error().into());
    }
    for index in 0.. {
        let mut info = SP_DEVINFO_DATA {
            cbSize: u32::try_from(size_of::<SP_DEVINFO_DATA>()).unwrap_or(u32::MAX),
            ..unsafe_zeroed()
        };
        // SAFETY: `set` is a valid device information set; `info` has its
        // size set as the API requires.
        if unsafe { SetupDiEnumDeviceInfo(set, index, &raw mut info) } == 0 {
            break; // ERROR_NO_MORE_ITEMS, or a failure: either way, done.
        }
        let Some(instance_id) = instance_id(set, &info) else {
            continue;
        };
        let Some(edid) = edid_of(set, &info) else {
            continue;
        };
        let gdi_device = gdi.get(&instance_id.to_ascii_uppercase()).cloned();
        displays.push(Display {
            connector: gdi_device.clone().unwrap_or_else(|| instance_id.clone()),
            id: PlatformId::Windows {
                instance_id,
                gdi_device,
            },
            edid,
        });
    }
    // SAFETY: destroying the set we created; nothing borrows it any more.
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    displays.sort_by(|a, b| a.connector.cmp(&b.connector));
    Ok(displays)
}

/// All-zero value of a plain C struct from `windows-sys`.
fn unsafe_zeroed<T>() -> T {
    // SAFETY: only used for `windows-sys` structs, which are plain data for
    // which all-zero is a valid value.
    unsafe { std::mem::zeroed() }
}

fn instance_id(
    set: windows_sys::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    info: &SP_DEVINFO_DATA,
) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut needed = 0u32;
    // SAFETY: the buffer length passed matches `buf`.
    let ok = unsafe {
        SetupDiGetDeviceInstanceIdW(
            set,
            info,
            buf.as_mut_ptr(),
            u32::try_from(buf.len()).ok()?,
            &raw mut needed,
        )
    };
    (ok != 0).then(|| wide_to_string(&buf))
}

/// The `EDID` value of the monitor's device key.
fn edid_of(
    set: windows_sys::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    info: &SP_DEVINFO_DATA,
) -> Option<Vec<u8>> {
    // SAFETY: valid set and device; the key is closed below.
    let key: HKEY =
        unsafe { SetupDiOpenDevRegKey(set, info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ) };
    if key == INVALID_HANDLE_VALUE || key.is_null() {
        return None;
    }
    let name: Vec<u16> = "EDID\0".encode_utf16().collect();
    let mut len = 0u32;
    // SAFETY: a size query: null data pointer, `len` receives the size.
    let mut status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut len,
        )
    };
    let mut data = vec![0u8; len as usize];
    if status == ERROR_SUCCESS && len > 0 {
        // SAFETY: `data` holds `len` bytes, as passed.
        status = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                data.as_mut_ptr(),
                &raw mut len,
            )
        };
        data.truncate(len as usize);
    }
    // SAFETY: closing the key opened above.
    unsafe { RegCloseKey(key) };
    (status == ERROR_SUCCESS && !data.is_empty()).then_some(data)
}

/// Monitor instance ID (upper case) → GDI device name of the screen it is
/// showing, for the monitors that are part of the desktop.
fn gdi_devices_by_instance() -> HashMap<String, String> {
    let mut map = HashMap::new();
    for adapter_index in 0.. {
        let mut adapter = display_device();
        // SAFETY: `adapter` has its size set; null device means adapters.
        if unsafe { EnumDisplayDevicesW(ptr::null(), adapter_index, &raw mut adapter, 0) } == 0 {
            break;
        }
        let adapter_name = wide_to_string(&adapter.DeviceName);
        let mut name_z: Vec<u16> = adapter_name.encode_utf16().collect();
        name_z.push(0);
        for monitor_index in 0.. {
            let mut monitor = display_device();
            // SAFETY: as above, with the adapter's NUL-terminated name.
            let ok = unsafe {
                EnumDisplayDevicesW(
                    name_z.as_ptr(),
                    monitor_index,
                    &raw mut monitor,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            };
            if ok == 0 {
                break;
            }
            if monitor.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
                continue;
            }
            if let Some(id) = instance_from_interface(&wide_to_string(&monitor.DeviceID)) {
                map.insert(id, adapter_name.clone());
            }
        }
    }
    map
}

fn display_device() -> DISPLAY_DEVICEW {
    DISPLAY_DEVICEW {
        cb: u32::try_from(size_of::<DISPLAY_DEVICEW>()).unwrap_or(u32::MAX),
        ..unsafe_zeroed()
    }
}

/// `\\?\DISPLAY#GSM5B09#5&2d8e4f1&0&UID4353#{e6f07b5f-…}` →
/// `DISPLAY\GSM5B09\5&2D8E4F1&0&UID4353`.
pub(crate) fn instance_from_interface(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let (id, _class) = rest.rsplit_once('#')?;
    Some(id.replace('#', "\\").to_ascii_uppercase())
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(test)]
mod tests {
    #[test]
    fn interface_path_gives_the_instance_id() {
        assert_eq!(
            super::instance_from_interface(
                r"\\?\DISPLAY#GSM5B09#5&2d8e4f1&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
            )
            .as_deref(),
            Some(r"DISPLAY\GSM5B09\5&2D8E4F1&0&UID4353")
        );
        assert_eq!(super::instance_from_interface("MONITOR\\GSM5B09"), None);
    }
}
