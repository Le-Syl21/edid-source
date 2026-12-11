//! macOS: the IORegistry.
//!
//! Intel Macs publish each display's EDID as the `IODisplayEDID` property of
//! its `IODisplayConnect` service, through public IOKit API.
//!
//! Apple silicon has no `IODisplayConnect`, and no raw EDID property
//! anywhere in the registry. The display coprocessor keeps the EDID it read,
//! and the one way to it is `IOAVServiceCopyEDID` on the display's
//! `DCPAVServiceProxy`: private IOKit API, the route Wine, RetroArch,
//! BetterDisplay and Lunar take. Both symbols are looked up at run time, so
//! a macOS that drops them gets no EDID rather than a binary that will not
//! load. The built-in panel of an Apple silicon laptop has no EDID this way
//! either, and is not listed.
//!
//! Neither source says which `CGDirectDisplayID` an EDID belongs to; the
//! vendor, product and serial numbers in the EDID are matched against the
//! online displays' instead, as Wine and RetroArch do.

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

use crate::mac_match::{Online, match_display};
use crate::{Display, Error, PlatformId};

type CFTypeRef = *const c_void;
type CFIndex = isize;
type IoObject = u32;
type KernReturn = i32;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, encoding: u32) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: CFIndex, encoding: u32) -> u8;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: CFTypeRef,
        iterator: *mut IoObject,
    ) -> KernReturn;
    fn IOIteratorNext(iterator: IoObject) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> KernReturn;
    fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: CFTypeRef,
        alloc: CFTypeRef,
        options: u32,
    ) -> CFTypeRef;
    fn IODisplayCreateInfoDictionary(service: IoObject, options: u32) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayVendorNumber(display: u32) -> u32;
    fn CGDisplayModelNumber(display: u32) -> u32;
    fn CGDisplaySerialNumber(display: u32) -> u32;
}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// `RTLD_DEFAULT` on Apple platforms.
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
/// `kIODisplayOnlyPreferredName`.
const K_IO_DISPLAY_ONLY_PREFERRED_NAME: u32 = 0x0000_0200;

type CreateWithService = unsafe extern "C" fn(alloc: CFTypeRef, service: IoObject) -> CFTypeRef;
type CopyEdid = unsafe extern "C" fn(service: CFTypeRef, edid: *mut CFTypeRef) -> KernReturn;

#[allow(clippy::unnecessary_wraps)] // same signature as the other platforms
pub(crate) fn displays() -> Result<Vec<Display>, Error> {
    let mut edids = intel_edids();
    if edids.is_empty() {
        edids = apple_silicon_edids();
    }
    let online = online_displays();
    let mut taken = Vec::new();
    let mut displays = Vec::new();
    for edid in edids {
        let display_id = match_display(&edid, &online, &taken);
        if let Some(id) = display_id {
            taken.push(id);
        }
        displays.push(Display {
            connector: display_id.map_or_else(|| "unmatched".to_owned(), |id| id.to_string()),
            id: PlatformId::MacOs { display_id },
            edid,
        });
    }
    Ok(displays)
}

/// An owned CoreFoundation reference, released on drop.
struct Cf(CFTypeRef);

impl Drop for Cf {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: we own one reference to a live CF object.
            unsafe { CFRelease(self.0) };
        }
    }
}

fn cf_string(s: &CStr) -> Cf {
    // SAFETY: a NUL-terminated UTF-8 string; the result is owned by `Cf`.
    Cf(unsafe { CFStringCreateWithCString(ptr::null(), s.as_ptr(), K_CF_STRING_ENCODING_UTF8) })
}

/// The bytes of a `CFData`, or `None` when `cf` is not one.
fn data_bytes(cf: CFTypeRef) -> Option<Vec<u8>> {
    // SAFETY: `cf` is a live CF object; the type is checked before the data
    // accessors are used, and the bytes are copied out while it is alive.
    unsafe {
        if cf.is_null() || CFGetTypeID(cf) != CFDataGetTypeID() {
            return None;
        }
        let len = usize::try_from(CFDataGetLength(cf)).ok()?;
        let ptr = CFDataGetBytePtr(cf);
        (!ptr.is_null() && len > 0).then(|| std::slice::from_raw_parts(ptr, len).to_vec())
    }
}

/// Every service of an IOKit class, released after `each` has seen it.
fn for_each_service(class: &CStr, mut each: impl FnMut(IoObject)) {
    let mut iterator: IoObject = 0;
    // SAFETY: `IOServiceMatching` returns a dictionary that
    // `IOServiceGetMatchingServices` consumes; port 0 is the default port.
    let status = unsafe {
        IOServiceGetMatchingServices(0, IOServiceMatching(class.as_ptr()), &raw mut iterator)
    };
    if status != 0 {
        return;
    }
    loop {
        // SAFETY: a live iterator, released below.
        let service = unsafe { IOIteratorNext(iterator) };
        if service == 0 {
            break;
        }
        each(service);
        // SAFETY: we own the reference `IOIteratorNext` returned.
        unsafe { IOObjectRelease(service) };
    }
    // SAFETY: the iterator we were handed.
    unsafe { IOObjectRelease(iterator) };
}

/// Intel: `IODisplayEDID` from each `IODisplayConnect`'s info dictionary.
fn intel_edids() -> Vec<Vec<u8>> {
    let key = cf_string(c"IODisplayEDID");
    let mut edids = Vec::new();
    for_each_service(c"IODisplayConnect", |service| {
        // SAFETY: a live service; the dictionary is owned by `Cf`.
        let info =
            Cf(unsafe { IODisplayCreateInfoDictionary(service, K_IO_DISPLAY_ONLY_PREFERRED_NAME) });
        if info.0.is_null() {
            return;
        }
        // SAFETY: a live dictionary; the value is borrowed from it.
        let value = unsafe { CFDictionaryGetValue(info.0, key.0) };
        if let Some(edid) = data_bytes(value) {
            edids.push(edid);
        }
    });
    edids
}

/// Apple silicon: `IOAVServiceCopyEDID` on every external `DCPAVServiceProxy`.
fn apple_silicon_edids() -> Vec<Vec<u8>> {
    // SAFETY: looking up two functions by name; their signatures are the
    // ones Wine and RetroArch call them with.
    let (create, copy) = unsafe {
        let create = dlsym(RTLD_DEFAULT, c"IOAVServiceCreateWithService".as_ptr());
        let copy = dlsym(RTLD_DEFAULT, c"IOAVServiceCopyEDID".as_ptr());
        if create.is_null() || copy.is_null() {
            return Vec::new();
        }
        (
            std::mem::transmute::<*mut c_void, CreateWithService>(create),
            std::mem::transmute::<*mut c_void, CopyEdid>(copy),
        )
    };
    let location_key = cf_string(c"Location");
    let mut edids = Vec::new();
    for_each_service(c"DCPAVServiceProxy", |service| {
        // The built-in panel's proxy says "Embedded" and has no EDID.
        if string_property(service, &location_key).as_deref() != Some("External") {
            return;
        }
        // SAFETY: a live service; the AV service is owned by `Cf`.
        let av = Cf(unsafe { create(ptr::null(), service) });
        if av.0.is_null() {
            return;
        }
        let mut data: CFTypeRef = ptr::null();
        // SAFETY: a live AV service; on success `data` is a CFData we own.
        if unsafe { copy(av.0, &raw mut data) } != 0 {
            return;
        }
        let data = Cf(data);
        if let Some(edid) = data_bytes(data.0) {
            edids.push(edid);
        }
    });
    edids
}

fn string_property(service: IoObject, key: &Cf) -> Option<String> {
    // SAFETY: a live service; the property is owned by `Cf`.
    let value = Cf(unsafe { IORegistryEntryCreateCFProperty(service, key.0, ptr::null(), 0) });
    // SAFETY: the type is checked before the string is read into `buf`,
    // whose size is passed.
    unsafe {
        if value.0.is_null() || CFGetTypeID(value.0) != CFStringGetTypeID() {
            return None;
        }
        let mut buf = [0 as c_char; 64];
        if CFStringGetCString(value.0, buf.as_mut_ptr(), 64, K_CF_STRING_ENCODING_UTF8) == 0 {
            return None;
        }
        Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
    }
}

fn online_displays() -> Vec<Online> {
    let mut ids = [0u32; 32];
    let mut count = 0u32;
    // SAFETY: `ids` holds the 32 entries passed as the maximum.
    if unsafe { CGGetOnlineDisplayList(32, ids.as_mut_ptr(), &raw mut count) } != 0 {
        return Vec::new();
    }
    ids.iter()
        .take(count as usize)
        .map(|&id| {
            // SAFETY: plain queries on an online display ID.
            unsafe {
                Online {
                    id,
                    vendor: CGDisplayVendorNumber(id),
                    product: CGDisplayModelNumber(id),
                    serial: CGDisplaySerialNumber(id),
                }
            }
        })
        .collect()
}
