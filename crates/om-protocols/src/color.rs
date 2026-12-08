//! Gamma ramps: 256 16-bit output levels per channel (red, green, blue), as
//! GDI's `Get/SetDeviceGammaRamp` take them.

/// One ramp: `[red, green, blue]`, 256 levels each.
pub type Ramp = [[u16; 256]; 3];

/// The neutral ramp Windows starts with: level `i` → `i * 257` (0 → 0, 255 → 65535).
pub fn identity() -> Ramp {
    let mut r = [[0u16; 256]; 3];
    for ch in &mut r {
        for (i, v) in ch.iter_mut().enumerate() {
            *v = (i as u16) * 257;
        }
    }
    r
}

/// The largest difference from the identity ramp, in 16-bit levels.
pub fn distance_from_identity(r: &Ramp) -> u16 {
    let id = identity();
    r.iter()
        .flatten()
        .zip(id.iter().flatten())
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0)
}

/// True if the ramp is neutral, within one 8-bit step (calibration loaders
/// and drivers round a little).
pub fn is_identity(r: &Ramp) -> bool {
    distance_from_identity(r) < 257
}

/// Splits GDI's flat `[u16; 768]` (red, then green, then blue) into a [`Ramp`].
pub fn from_flat(flat: &[u16; 768]) -> Ramp {
    let mut r = [[0u16; 256]; 3];
    for (c, ch) in r.iter_mut().enumerate() {
        ch.copy_from_slice(&flat[c * 256..(c + 1) * 256]);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_neutral() {
        let id = identity();
        assert_eq!((id[0][0], id[1][128], id[2][255]), (0, 128 * 257, 65535));
        assert!(is_identity(&id));
        assert_eq!(distance_from_identity(&id), 0);
    }

    #[test]
    fn a_changed_ramp_is_not_neutral() {
        let mut r = identity();
        r[1][10] += 100;
        assert!(is_identity(&r), "within one step");
        r[2][200] = 0;
        assert!(!is_identity(&r));
        assert_eq!(distance_from_identity(&r), 200 * 257);
    }

    #[test]
    fn flat_layout_is_red_green_blue() {
        let mut flat = [0u16; 768];
        flat[256] = 7; // green[0]
        flat[767] = 9; // blue[255]
        let r = from_flat(&flat);
        assert_eq!((r[1][0], r[2][255], r[0][0]), (7, 9, 0));
    }
}
