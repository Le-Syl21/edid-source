//! Which online macOS display an EDID belongs to. Kept apart from the IOKit
//! code so it is tested on every platform.

/// Vendor, product and serial numbers of an online display, as
/// CoreGraphics reports them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Online {
    pub(crate) id: u32,
    pub(crate) vendor: u32,
    pub(crate) product: u32,
    pub(crate) serial: u32,
}

/// The online display an EDID belongs to: same vendor and product, and the
/// same serial unless either side has none (CoreGraphics sometimes reports
/// 0). A display already given to an earlier EDID is skipped, so two
/// identical monitors without serials still get one each.
pub(crate) fn match_display(edid: &[u8], online: &[Online], taken: &[u32]) -> Option<u32> {
    if edid.len() < 16 {
        return None;
    }
    let vendor = u32::from(u16::from_be_bytes([edid[8], edid[9]]));
    let product = u32::from(u16::from_le_bytes([edid[10], edid[11]]));
    let serial = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
    let fits = |d: &&Online| {
        d.vendor == vendor
            && d.product == product
            && !taken.contains(&d.id)
            && (serial == 0 || d.serial == 0 || d.serial == serial)
    };
    // An exact serial match first, then anything that fits.
    online
        .iter()
        .filter(fits)
        .find(|d| serial != 0 && d.serial == serial)
        .or_else(|| online.iter().find(fits))
        .map(|d| d.id)
}

#[cfg(test)]
mod tests {
    use super::{Online, match_display};

    /// An EDID header with this vendor (packed PnP id), product and serial.
    fn edid(vendor: u16, product: u16, serial: u32) -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[8..10].copy_from_slice(&vendor.to_be_bytes());
        e[10..12].copy_from_slice(&product.to_le_bytes());
        e[12..16].copy_from_slice(&serial.to_le_bytes());
        e
    }

    const GSM: u16 = 0x1E6D; // "GSM", LG

    fn online(id: u32, serial: u32) -> Online {
        Online {
            id,
            vendor: u32::from(GSM),
            product: 0x5B09,
            serial,
        }
    }

    #[test]
    fn matches_vendor_product_and_serial() {
        let displays = [online(1, 111), online(2, 222)];
        assert_eq!(
            match_display(&edid(GSM, 0x5B09, 222), &displays, &[]),
            Some(2)
        );
        assert_eq!(match_display(&edid(GSM, 0x5B10, 222), &displays, &[]), None);
    }

    #[test]
    fn a_missing_serial_matches_and_each_display_is_used_once() {
        let displays = [online(1, 0), online(2, 0)];
        let e = edid(GSM, 0x5B09, 0);
        assert_eq!(match_display(&e, &displays, &[]), Some(1));
        assert_eq!(match_display(&e, &displays, &[1]), Some(2));
        assert_eq!(match_display(&e, &displays, &[1, 2]), None);
    }

    #[test]
    fn an_exact_serial_wins_over_a_display_without_one() {
        let displays = [online(1, 0), online(2, 222)];
        assert_eq!(
            match_display(&edid(GSM, 0x5B09, 222), &displays, &[]),
            Some(2)
        );
    }
}
