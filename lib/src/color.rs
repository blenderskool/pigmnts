use std::{convert::From, fmt};
use serde_derive::Serialize;

#[derive(Serialize, Clone)]
pub struct RGB {
    pub r: u8,
    pub g: u8,
    pub b: u8
}

#[derive(Clone)]
pub struct LAB {
    pub l: f32,
    pub a: f32,
    pub b: f32
}

#[derive(Serialize, Clone)]
pub struct HSL {
    pub h: f32,
    pub s: f32,
    pub l: f32
}

// RGB -> XYZ -> LAB conversions and vice versa from https://www.easyrgb.com/en/math.php
// Continuity correction of the function from http://www.brucelindbloom.com/index.html?LContinuity.html
const KAPPA: f32 = 24389.0 / 27.0;
const EPSILON: f32 = 216.0 / 24389.0;
const EPSILON_CUBE_ROOT: f32 = 0.20689655172413796;

fn map_rgb_xyz(val: f32) -> f32 {
    return (val / 255.0).powf(2.19921875) * 100.0;
}

fn map_xyz_rgb(val: f32) -> u8 {
    (val.powf(1.0 / 2.19921875) * 255.0) as u8
}


fn map_xyz_lab(val: f32) -> f32 {
    if val > EPSILON {
        return val.powf(1.0 / 3.0);
    } else {
        return (KAPPA * val + 16.0) / 116.0;
    }
}

#[inline(always)]
pub(crate) fn cie94_sq_precomp(
    pl: f32,
    pa: f32,
    pb: f32,
    pc: f32,
    pinv_sc: f32,
    pinv_sh_sq: f32,
    ml: f32,
    ma: f32,
    mb: f32,
    mc: f32,
) -> f32 {
    let dl = ml - pl;
    let da = pa - ma;
    let db = pb - mb;
    let dc = mc - pc;
    let dh_raw = (da * da + db * db) - dc * dc;
    let dh_sq = if dh_raw > 0.0 { dh_raw } else { 0.0 };
    let dc_s = dc * pinv_sc;
    (dl * dl + dc_s * dc_s) + dh_sq * pinv_sh_sq
}

impl RGB {
    /**
     * Converts the color to the corresponding hex color code
     */
    pub fn hex(&self) -> String {
        return str::replace(
            &format!("#{:2X}{:2X}{:2X}", self.r, self.g, self.b),
            " ",
            "0",
        );
    }

    /**
     * Converts the color to the corresponding XYZ color space
     */
    pub fn to_xyz(&self) -> (f32, f32, f32) {
        let var_r = map_rgb_xyz(self.r.into());
        let var_g = map_rgb_xyz(self.g.into());
        let var_b = map_rgb_xyz(self.b.into());

        return (
            var_r*0.57667 + var_g*0.18555 + var_b*0.18819,
            var_r*0.29738 + var_g*0.62735 + var_b*0.07527,
            var_r*0.02703 + var_g*0.07069 + var_b*0.99110
        );
    }
}

impl From<&LAB> for RGB {

    /**
     * Creates equivalent RGB color from LAB color
     */
    fn from(color: &LAB) -> Self {
        let xyz = color.to_xyz();
        let var_x = xyz.0 / 100.0;
        let var_y = xyz.1 / 100.0;
        let var_z = xyz.2 / 100.0;
        
        return RGB {
            r: map_xyz_rgb(var_x*2.04137 + var_y*-0.56495 + var_z*-0.34469),
            g: map_xyz_rgb(var_x*-0.96927 + var_y*1.87601 + var_z*0.04156),
            b: map_xyz_rgb(var_x*0.01345 + var_y*-0.11839 + var_z*1.01541)
        };
    }
}

fn hue_to_rgb(v1: f32, v2: f32, mut vh: f32) -> f32 {
    if vh < 0.0 {
        vh += 1.0;
    }
    if vh > 1.0 {
        vh -= 1.0;
    }

    if 6.0 * vh < 1.0 {
        return v1 + ( v2 - v1 ) * 6.0 * vh;
    }
    if 2.0 * vh < 1.0 {
        return v2;
    }
    if 3.0 * vh < 2.0 {
        return v1 + ( v2 - v1 ) * ( ( 2.0 / 3.0 ) - vh ) * 6.0;
    }

    return v1;
}

impl From<&HSL> for RGB {
    fn from(color: &HSL) -> Self {
        let mut rgb_color = RGB {
            r: (color.l * 255.0) as u8,
            g: (color.l * 255.0) as u8,
            b: (color.l * 255.0) as u8
        };

        if color.s != 0.0 {
            let var_2 = if color.l < 0.5 {
                color.l * (1.0 + color.s)
            } else {
                (color.l + color.s) - (color.s * color.l)
            };

            let var_1 = 2.0 * color.l - var_2;

            rgb_color.r = (255.0 * hue_to_rgb(var_1, var_2, color.h + 1.0/3.0)) as u8;
            rgb_color.g = (255.0 * hue_to_rgb(var_1, var_2, color.h)) as u8;
            rgb_color.b = (255.0 * hue_to_rgb(var_1, var_2, color.h - ( 1.0 / 3.0 ) )) as u8;
        }

        return rgb_color;
    }
}


impl LAB {

    /**
     * Helper function to create a LAB color from RGB values without creating intermediate struct
     */
    pub fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self::from(&RGB {
            r: r,
            g: g,
            b: b,
        })
    }

    /**
     * Calculates the chroma of the color 
     */
    pub fn chroma(&self) -> f32 {
        (self.a.powi(2) + self.b.powi(2)).sqrt()
    }

    /**
     * Finds the index and distance from nearest color from a group of colors
     */
    pub fn nearest(&self, colors: &Vec<LAB>) -> (usize, f32) {
        let (first, rest) = colors.split_first().unwrap();
        let (xc1, inv_xsc, inv_xsh_sq) = self.cie94_factors();
        let mut best_idx = 0usize;
        let mut best_sq = self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, first);

        if rest.is_empty() {
            return (0, best_sq.sqrt());
        }
        if best_sq.is_nan() {
            panic!("NaN encountered");
        }
        let mut best_dist = best_sq.sqrt();

        let chunks = rest.chunks_exact(4);
        let rem = chunks.remainder();
        let mut base = 1usize;

        for chunk in chunks {
            let d0 = self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, &chunk[0]);
            let d1 = self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, &chunk[1]);
            let d2 = self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, &chunk[2]);
            let d3 = self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, &chunk[3]);

            if !(d0 >= best_sq && d1 >= best_sq && d2 >= best_sq && d3 >= best_sq) {
                let ds = [d0, d1, d2, d3];
                for (k, &d_sq) in ds.iter().enumerate() {
                    if d_sq < best_sq {
                        let d = d_sq.sqrt();
                        if d < best_dist {
                            best_sq = d_sq;
                            best_dist = d;
                            best_idx = base + k;
                        }
                    } else if d_sq.is_nan() {
                        panic!("NaN encountered");
                    }
                }
            }
            base += 4;
        }

        for (offset, c) in rem.iter().enumerate() {
            let d_sq = self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, c);
            if d_sq < best_sq {
                let d = d_sq.sqrt();
                if d < best_dist {
                    best_sq = d_sq;
                    best_dist = d;
                    best_idx = base + offset;
                }
            } else if d_sq.is_nan() {
                panic!("NaN encountered");
            }
        }

        (best_idx, best_dist)
    }

    /**
     * Calculates Delta E(1994) between two colors
     */
    pub fn distance(&self, color: &LAB) -> f32 {
        let (xc1, inv_xsc, inv_xsh_sq) = self.cie94_factors();
        self.distance_sq_with_factors(xc1, inv_xsc, inv_xsh_sq, color).sqrt()
    }

    #[inline(always)]
    fn cie94_factors(&self) -> (f32, f32, f32) {
        let xc1 = (self.a * self.a + self.b * self.b).sqrt();
        let inv_xsc = 1.0 / (1.0 + 0.045 * xc1);
        let inv_xsh = 1.0 / (1.0 + 0.015 * xc1);
        (xc1, inv_xsc, inv_xsh * inv_xsh)
    }

    #[inline(always)]
    fn distance_sq_with_factors(&self, xc1: f32, inv_xsc: f32, inv_xsh_sq: f32, color: &LAB) -> f32 {
        let xc2 = (color.a * color.a + color.b * color.b).sqrt();
        cie94_sq_precomp(
            self.l,
            self.a,
            self.b,
            xc1,
            inv_xsc,
            inv_xsh_sq,
            color.l,
            color.a,
            color.b,
            xc2,
        )
    }

    pub fn to_xyz(&self) -> (f32, f32, f32) {
        let mut var_y = (self.l + 16.0) / 116.0;
        let mut var_x = self.a / 500.0 + var_y;
        let mut var_z = var_y - self.b / 200.0;

        if var_x > EPSILON_CUBE_ROOT {
            var_x = var_x.powi(3);
        } else {
            var_x = ((var_x * 116.0) - 16.0) / KAPPA;
        }
        if self.l > EPSILON * KAPPA {
            var_y = var_y.powi(3);
        } else {
            var_y = self.l / KAPPA;
        }
        if var_z > EPSILON_CUBE_ROOT {
            var_z = var_z.powi(3);
        } else {
            var_z = ((var_z * 116.0) - 16.0) / KAPPA;
        }

        return (var_x * 95.047, var_y * 100.0, var_z * 108.883);
    }

}

impl From<&RGB> for LAB {

    /**
     * Creates equivalent LAB color from RGB color
     */
    fn from(color: &RGB) -> Self {
        let xyz = color.to_xyz();

        let var_x = map_xyz_lab(xyz.0 / 95.047);
        let var_y = map_xyz_lab(xyz.1 / 100.0);
        let var_z = map_xyz_lab(xyz.2 / 108.883);

        return LAB {
            l: 116.0 * var_y - 16.0,
            a: 500.0 * (var_x - var_y),
            b: 200.0 * (var_y - var_z)
        };
    }
}

impl From<&RGB> for HSL {
    fn from(color: &RGB) -> Self {
        let var_r = color.r as f32 / 255.0;
        let var_g = color.g as f32 / 255.0;
        let var_b = color.b as f32 / 255.0;

        let var_max = var_r.max(var_g.max(var_b));
        let var_min = var_r.min(var_g.min(var_b));
        let del_max = var_max - var_min;

        let mut hsl_color = HSL {
            h: 0.0,
            s: 0.0,
            l: (var_max + var_min) / 2.0
        };

        if del_max != 0.0 {
            hsl_color.s = if hsl_color.l < 0.5 {
                del_max / (var_max + var_min)
            } else {
                del_max / (2.0 - var_max - var_min)
            };

            let del_r = (((var_max - var_r) / 6.0) + del_max / 2.0) / del_max;
            let del_g = (((var_max - var_g) / 6.0) + del_max / 2.0) / del_max;
            let del_b = (((var_max - var_b) / 6.0) + del_max / 2.0) / del_max;

            hsl_color.h = if var_r == var_max {
                del_b - del_g
            } else if var_g == var_max {
                1.0 / 3.0 + del_r - del_b
            } else if var_b == var_max {
                2.0 / 3.0 + del_g - del_r
            } else {
                hsl_color.h
            };

            if hsl_color.h < 0.0 {
                hsl_color.h += 1.0;
            } else if hsl_color.h > 1.0 {
                hsl_color.h -= 1.0;
            }
        }

        return hsl_color;
    }
}

impl From<&LAB> for HSL {
    fn from(color: &LAB) -> Self {
        return HSL::from(&RGB::from(color));
    }
}

impl PartialEq for LAB {
    fn eq(&self, other: &Self) -> bool {
        return !(self.l != other.l || self.a != other.a || self.b != other.b);
    }
}

impl PartialEq for RGB {
    fn eq(&self, other: &Self) -> bool {
        return !(self.r != other.r || self.g != other.g || self.b != other.b);
    }
}

impl fmt::Display for LAB {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "lab({}, {}, {})", self.l, self.a, self.b)
    }
}

impl fmt::Display for HSL {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "hsl({}, {}%, {}%)", self.h * 360.0, self.s * 100.0, self.l * 100.0)
    }
}

impl fmt::Display for RGB {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rgb({}, {}, {})", self.r, self.g, self.b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cie94_f64_ref(c1: &LAB, c2: &LAB) -> f64 {
        let l1 = c1.l as f64;
        let a1 = c1.a as f64;
        let b1 = c1.b as f64;
        let l2 = c2.l as f64;
        let a2 = c2.a as f64;
        let b2 = c2.b as f64;

        let c1_mag = (a1 * a1 + b1 * b1).sqrt();
        let c2_mag = (a2 * a2 + b2 * b2).sqrt();
        let dl = l2 - l1;
        let da = a1 - a2;
        let db = b1 - b2;
        let dc = c2_mag - c1_mag;
        let dh_sq = (da * da + db * db - dc * dc).max(0.0);
        let sc = 1.0 + 0.045 * c1_mag;
        let sh = 1.0 + 0.015 * c1_mag;
        (dl * dl + (dc / sc).powi(2) + dh_sq / (sh * sh)).sqrt()
    }

    fn nearest_bruteforce(query: &LAB, colors: &[LAB]) -> (usize, f32) {
        colors
            .iter()
            .map(|c| query.distance(c))
            .enumerate()
            .min_by(|(_, a), (_, b)| a.partial_cmp(b).expect("NaN encountered"))
            .unwrap()
    }

    fn next_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    fn next_range(state: &mut u64, lo: f32, hi: f32) -> f32 {
        let u = ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32);
        lo + (hi - lo) * u
    }

    #[test]
    fn lab_distance_matches_f64_reference() {
        let mut rng = 0x5049_474D_4E54_5301u64;
        let mut max_err = 0.0f64;

        for i in 0..4000 {
            let c1 = LAB {
                l: next_range(&mut rng, 0.0, 100.0),
                a: next_range(&mut rng, -128.0, 128.0),
                b: next_range(&mut rng, -128.0, 128.0),
            };
            let c2 = if i % 16 == 0 {
                c1.clone()
            } else {
                LAB {
                    l: next_range(&mut rng, 0.0, 100.0),
                    a: next_range(&mut rng, -128.0, 128.0),
                    b: next_range(&mut rng, -128.0, 128.0),
                }
            };
            let got = c1.distance(&c2);
            let want = cie94_f64_ref(&c1, &c2);
            let err = (got as f64 - want).abs();
            if err > max_err {
                max_err = err;
            }
            assert!(
                err <= 5e-5,
                "pair {} mismatch: got={} want={} err={}",
                i,
                got,
                want,
                err
            );
        }
        assert!(max_err <= 5e-5);
    }

    #[test]
    fn lab_distance_clamps_negative_dh_sq_to_zero() {
        // Identical non-zero chroma with tiny rounding jitter can produce dh_raw < 0;
        // result must remain finite and non-negative.
        let c = LAB {
            l: 50.0,
            a: 37.12345,
            b: -61.98765,
        };
        assert_eq!(c.distance(&c), 0.0);

        // Pure hue difference exercises the positive dh_sq branch.
        let c_a = LAB {
            l: 50.0,
            a: 40.0,
            b: 0.0,
        };
        let c_b = LAB {
            l: 50.0,
            a: 0.0,
            b: 40.0,
        };
        let got = c_a.distance(&c_b);
        let want = cie94_f64_ref(&c_a, &c_b) as f32;
        assert!((got - want).abs() < 1e-4, "got={} want={}", got, want);
        assert!(got > 30.0);
    }

    #[test]
    fn lab_nearest_matches_bruteforce_across_sizes_and_scales() {
        let mut rng = 0x5049_474D_4E54_5302u64;

        for &len in &[1usize, 2, 3, 4, 5, 6, 7, 8, 9, 17, 65] {
            let mut palette = Vec::with_capacity(len);
            for _ in 0..len {
                palette.push(LAB {
                    l: next_range(&mut rng, 0.0, 100.0),
                    a: next_range(&mut rng, -128.0, 128.0),
                    b: next_range(&mut rng, -128.0, 128.0),
                });
            }
            for _ in 0..32 {
                let q = LAB {
                    l: next_range(&mut rng, 0.0, 100.0),
                    a: next_range(&mut rng, -128.0, 128.0),
                    b: next_range(&mut rng, -128.0, 128.0),
                };
                let (got_i, got_d) = q.nearest(&palette);
                let (want_i, want_d) = nearest_bruteforce(&q, &palette);
                assert_eq!(got_i, want_i, "index mismatch for len={}", len);
                assert_eq!(got_d.to_bits(), want_d.to_bits(), "dist bits mismatch");
            }
        }
    }

    #[test]
    fn lab_nearest_preserves_first_minimum_on_rounded_distance_ties() {
        let q = LAB {
            l: 0.0,
            a: 0.0,
            b: 0.0,
        };
        let c_tie_first = LAB {
            l: 1.0,
            a: 0.0004,
            b: 0.0,
        };
        let c_tie_second = LAB {
            l: 1.0,
            a: 0.0,
            b: 0.0,
        };
        assert_eq!(q.distance(&c_tie_first), 1.0);
        assert_eq!(q.distance(&c_tie_second), 1.0);

        // Remainder path (2 elements)
        let pal_small = vec![c_tie_first.clone(), c_tie_second.clone()];
        assert_eq!(q.nearest(&pal_small), (0, 1.0));

        // Chunked-4 path (tie inside 4-element chunk)
        let far = LAB {
            l: 80.0,
            a: 0.0,
            b: 0.0,
        };
        let pal_chunk = vec![
            far.clone(),
            c_tie_first.clone(),
            c_tie_second.clone(),
            far.clone(),
            far.clone(),
        ];
        assert_eq!(q.nearest(&pal_chunk), (1, 1.0));

        // Tie spanning chunk boundary (winner in chunk, tie in remainder)
        let pal_span = vec![
            far.clone(),
            far.clone(),
            c_tie_first,
            far.clone(),
            far,
            c_tie_second,
        ];
        assert_eq!(q.nearest(&pal_span), (2, 1.0));
    }

    #[test]
    fn lab_nearest_matches_distance_with_extreme_palette_entry() {
        let q = LAB {
            l: 0.0,
            a: -67.10331,
            b: 36.806255,
        };
        let palette = vec![
            LAB {
                l: 11.226018,
                a: -54.88852,
                b: -86.17122,
            },
            LAB {
                l: 57.679855,
                a: -67.10331,
                b: 36.806255,
            },
            LAB {
                l: 1e20,
                a: 0.0,
                b: 0.0,
            },
        ];
        let (got_i, got_d) = q.nearest(&palette);
        let (want_i, want_d) = nearest_bruteforce(&q, &palette);
        assert_eq!(got_i, want_i);
        assert_eq!(got_d.to_bits(), want_d.to_bits());
    }

    #[test]
    fn lab_nearest_single_element_nan_returns_without_panic() {
        let q = LAB {
            l: 0.0,
            a: 0.0,
            b: 0.0,
        };
        let (idx, d) = q.nearest(&vec![LAB {
            l: f32::NAN,
            a: 0.0,
            b: 0.0,
        }]);
        assert_eq!(idx, 0);
        assert!(d.is_nan());
    }

    #[test]
    #[should_panic(expected = "NaN encountered")]
    fn lab_nearest_panics_on_nan_in_first_of_multiple() {
        let q = LAB {
            l: 0.0,
            a: 0.0,
            b: 0.0,
        };
        let _ = q.nearest(&vec![
            LAB {
                l: f32::NAN,
                a: 0.0,
                b: 0.0,
            },
            LAB {
                l: 1.0,
                a: 0.0,
                b: 0.0,
            },
        ]);
    }

    #[test]
    #[should_panic(expected = "NaN encountered")]
    fn lab_nearest_panics_on_nan_in_chunk4() {
        let q = LAB {
            l: 0.0,
            a: 0.0,
            b: 0.0,
        };
        let ok = LAB {
            l: 10.0,
            a: 0.0,
            b: 0.0,
        };
        let _ = q.nearest(&vec![
            ok.clone(),
            ok.clone(),
            ok.clone(),
            LAB {
                l: f32::NAN,
                a: 0.0,
                b: 0.0,
            },
            ok,
        ]);
    }

    #[test]
    #[should_panic(expected = "NaN encountered")]
    fn lab_nearest_panics_on_nan_in_remainder() {
        let q = LAB {
            l: 0.0,
            a: 0.0,
            b: 0.0,
        };
        let ok = LAB {
            l: 10.0,
            a: 0.0,
            b: 0.0,
        };
        let _ = q.nearest(&vec![
            ok.clone(),
            ok.clone(),
            ok.clone(),
            ok.clone(),
            ok,
            LAB {
                l: f32::NAN,
                a: 0.0,
                b: 0.0,
            },
        ]);
    }
}