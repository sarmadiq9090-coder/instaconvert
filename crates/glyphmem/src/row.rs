//! One stored exemplar: IndicB's glyph feature (`glyphs::feats`: a 20×20 area-averaged bitmap
//! plus 4 geometry numbers, D = 404) quantized to 408 bytes. Shape values are `round(v·255)`;
//! the geometry values (already ×3 in `feats`) are little-endian i16 in 1/256 steps.

/// Shape values per glyph (`glyphs::S`², S = 20).
pub const SHAPE: usize = 400;
/// Geometry values per glyph.
pub const GEO: usize = 4;
/// Feature length. `engine_indic_digits::Templates::push` takes `[f32; glyphs::D]`, so this
/// crate stops compiling if IndicB's feature length ever changes.
pub const D: usize = SHAPE + GEO;
/// Bytes per stored exemplar.
pub const ROW_BYTES: usize = SHAPE + 2 * GEO;

pub(crate) type Row = [u8; ROW_BYTES];
pub(crate) type Feat = [f32; D];

pub(crate) fn quantize(f: &Feat) -> Row {
    let mut r = [0u8; ROW_BYTES];
    for (out, &v) in r[..SHAPE].iter_mut().zip(&f[..SHAPE]) {
        let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        *out = (v * 255.0).round() as u8;
    }
    for g in 0..GEO {
        let v = f[SHAPE + g];
        let q = if v.is_finite() { (v * 256.0).round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16 } else { 0 };
        r[SHAPE + 2 * g..SHAPE + 2 * g + 2].copy_from_slice(&q.to_le_bytes());
    }
    r
}

pub(crate) fn dequantize(r: &Row) -> Feat {
    let mut f = [0f32; D];
    for (out, &b) in f[..SHAPE].iter_mut().zip(&r[..SHAPE]) {
        *out = f32::from(b) / 255.0;
    }
    for g in 0..GEO {
        let q = i16::from_le_bytes([r[SHAPE + 2 * g], r[SHAPE + 2 * g + 1]]);
        f[SHAPE + g] = f32::from(q) / 256.0;
    }
    f
}

/// Squared Euclidean distance, the metric of IndicB's kNN.
pub(crate) fn dist2(a: &Feat, b: &Feat) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y) * (x - y)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantization_is_close_and_stable() {
        let mut f = [0f32; D];
        for (i, v) in f[..SHAPE].iter_mut().enumerate() {
            *v = (i % 17) as f32 / 16.0;
        }
        f[SHAPE..].copy_from_slice(&[3.0, 1.7, -0.9, 30.25]);
        let r = quantize(&f);
        let back = dequantize(&r);
        assert!(dist2(&f, &back) < 1e-3, "{}", dist2(&f, &back));
        assert_eq!(quantize(&back), r, "a stored row survives a second round trip unchanged");
    }

    #[test]
    fn out_of_range_and_non_finite_values_are_clamped() {
        let mut f = [f32::NAN; D];
        f[0] = 7.0;
        f[1] = -2.0;
        f[SHAPE] = 1e9;
        f[SHAPE + 1] = -1e9;
        let back = dequantize(&quantize(&f));
        assert_eq!((back[0], back[1], back[2]), (1.0, 0.0, 0.0));
        assert_eq!(back[SHAPE], f32::from(i16::MAX) / 256.0);
        assert_eq!(back[SHAPE + 1], f32::from(i16::MIN) / 256.0);
        assert_eq!(back[SHAPE + 2], 0.0);
    }
}
