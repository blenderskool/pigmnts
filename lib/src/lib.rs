pub mod color;
pub mod weights;

use rand::{distributions::WeightedIndex, prelude::*};
use color::{cie94_sq_precomp, LAB};
use weights::WeightFn;

#[cfg(target_arch = "wasm32")]
use {
    wasm_bindgen::{prelude::*, JsCast},
    web_sys::{CanvasRenderingContext2d, HtmlCanvasElement},
    weights::{Mood, resolve_mood},
    color::{RGB, HSL},
    serde_derive::Serialize,
};

#[cfg(not(target_arch = "wasm32"))]
use {
    std::cmp,
    crossbeam_utils::thread,
};

pub type Pixels = Vec<LAB>;

const BLOCK: usize = 64;
/// Coordinates with `|x| <= SAFE_COORD_BOUND` keep all squared differences
/// (`<= 1.6e37`) and chroma sums (`<= 8e36`) strictly finite in `f32`,
/// guaranteeing CIE94 squared distance cannot produce `NaN` via `inf - inf`.
const SAFE_COORD_BOUND: f32 = 1e18;

#[inline(always)]
fn is_bounded_lab(c: &LAB) -> bool {
    c.l.abs() <= SAFE_COORD_BOUND
        && c.a.abs() <= SAFE_COORD_BOUND
        && c.b.abs() <= SAFE_COORD_BOUND
}

/// 64-pixel AoSoA block of precomputed per-pixel CIE94 invariants.
/// Fixed `[f32; 64]` arrays eliminate inner bounds checks and allow LLVM
/// to auto-vectorize distance evaluation and argmin updates cleanly.
struct PixelBlock {
    l: [f32; BLOCK],
    a: [f32; BLOCK],
    b: [f32; BLOCK],
    c: [f32; BLOCK],
    inv_sc: [f32; BLOCK],
    inv_sh_sq: [f32; BLOCK],
    w: [f32; BLOCK],
}

struct PrecompPixels {
    blocks: Vec<PixelBlock>,
    len: usize,
    all_bounded: bool,
}

impl PrecompPixels {
    fn new(pixels: &[LAB], weight: WeightFn) -> Self {
        let len = pixels.len();
        let num_blocks = (len + BLOCK - 1) / BLOCK;
        let mut blocks = Vec::with_capacity(num_blocks);
        let mut all_bounded = true;

        let mut base = 0usize;
        while base < len {
            let count = if len - base < BLOCK { len - base } else { BLOCK };
            let mut blk = PixelBlock {
                l: [0.0; BLOCK],
                a: [0.0; BLOCK],
                b: [0.0; BLOCK],
                c: [0.0; BLOCK],
                inv_sc: [1.0; BLOCK],
                inv_sh_sq: [1.0; BLOCK],
                w: [0.0; BLOCK],
            };
            for lane in 0..count {
                let p = &pixels[base + lane];
                all_bounded &= is_bounded_lab(p);
                let chroma = (p.a * p.a + p.b * p.b).sqrt();
                let isc = 1.0 / (1.0 + 0.045 * chroma);
                let ish = 1.0 / (1.0 + 0.015 * chroma);
                blk.l[lane] = p.l;
                blk.a[lane] = p.a;
                blk.b[lane] = p.b;
                blk.c[lane] = chroma;
                blk.inv_sc[lane] = isc;
                blk.inv_sh_sq[lane] = ish * ish;
                blk.w[lane] = weight(p);
            }
            blocks.push(blk);
            base += BLOCK;
        }

        Self {
            blocks,
            len,
            all_bounded,
        }
    }
}

#[derive(Clone, Copy)]
struct ClusterAcc {
    sum_l: f32,
    sum_a: f32,
    sum_b: f32,
    sum_w: f32,
    count: usize,
}

impl ClusterAcc {
    fn zero() -> Self {
        Self {
            sum_l: 0.0,
            sum_a: 0.0,
            sum_b: 0.0,
            sum_w: 0.0,
            count: 0,
        }
    }
}

/// Incrementally updates each pixel's squared distance to the nearest chosen center.
fn update_min_dists_sq(
    pre: &PrecompPixels,
    mean: &LAB,
    check_nan: bool,
    min_dists_sq: &mut [f32],
) {
    let ml = mean.l;
    let ma = mean.a;
    let mb = mean.b;
    let mc = (ma * ma + mb * mb).sqrt();
    let fast_finite = pre.all_bounded && is_bounded_lab(mean);
    let len = pre.len;

    if fast_finite {
        for (blk_idx, blk) in pre.blocks.iter().enumerate() {
            let base = blk_idx * BLOCK;
            let count = if len - base < BLOCK { len - base } else { BLOCK };
            if count == BLOCK {
                let dst = &mut min_dists_sq[base..base + BLOCK];
                for lane in 0..BLOCK {
                    let d_sq = cie94_sq_precomp(
                        blk.l[lane],
                        blk.a[lane],
                        blk.b[lane],
                        blk.c[lane],
                        blk.inv_sc[lane],
                        blk.inv_sh_sq[lane],
                        ml,
                        ma,
                        mb,
                        mc,
                    );
                    if d_sq < dst[lane] {
                        dst[lane] = d_sq;
                    }
                }
            } else {
                for lane in 0..count {
                    let d_sq = cie94_sq_precomp(
                        blk.l[lane],
                        blk.a[lane],
                        blk.b[lane],
                        blk.c[lane],
                        blk.inv_sc[lane],
                        blk.inv_sh_sq[lane],
                        ml,
                        ma,
                        mb,
                        mc,
                    );
                    if d_sq < min_dists_sq[base + lane] {
                        min_dists_sq[base + lane] = d_sq;
                    }
                }
            }
        }
    } else {
        for (blk_idx, blk) in pre.blocks.iter().enumerate() {
            let base = blk_idx * BLOCK;
            let count = if len - base < BLOCK { len - base } else { BLOCK };
            for lane in 0..count {
                let d_sq = cie94_sq_precomp(
                    blk.l[lane],
                    blk.a[lane],
                    blk.b[lane],
                    blk.c[lane],
                    blk.inv_sc[lane],
                    blk.inv_sh_sq[lane],
                    ml,
                    ma,
                    mb,
                    mc,
                );
                if check_nan && d_sq.is_nan() {
                    panic!("NaN encountered");
                }
                if d_sq < min_dists_sq[base + lane] {
                    min_dists_sq[base + lane] = d_sq;
                }
            }
        }
    }
}

/// Assigns pixels in `start..end` to their nearest centroid and accumulates weighted sums
/// directly into per-cluster accumulators without materializing per-cluster pixel vectors.
fn accumulate_range(
    pre: &PrecompPixels,
    pixels: &[LAB],
    start: usize,
    end: usize,
    means: &[LAB],
    mean_chromas: &[f32],
    fast_finite: bool,
    weight: WeightFn,
) -> Vec<ClusterAcc> {
    let k = means.len();
    let mut accs = vec![ClusterAcc::zero(); k];
    if start >= end {
        return accs;
    }

    if !fast_finite {
        for i in start..end {
            let col = &pixels[i];
            let idx = col.nearest(&means.to_vec()).0;
            let w = weight(col);
            let acc = &mut accs[idx];
            acc.sum_w += w;
            acc.sum_l += w * col.l;
            acc.sum_a += w * col.a;
            acc.sum_b += w * col.b;
            acc.count += 1;
        }
        return accs;
    }

    let first_blk = start / BLOCK;
    let last_blk = (end - 1) / BLOCK;

    for blk_idx in first_blk..=last_blk {
        let blk = &pre.blocks[blk_idx];
        let blk_base = blk_idx * BLOCK;
        let lo = if start > blk_base { start - blk_base } else { 0 };
        let hi = if end < blk_base + BLOCK { end - blk_base } else { BLOCK };

        let mut best_sq = [f32::INFINITY; BLOCK];
        let mut best_idx = [0u32; BLOCK];

        if lo == 0 && hi == BLOCK {
            for j in 0..k {
                let ml = means[j].l;
                let ma = means[j].a;
                let mb = means[j].b;
                let mc = mean_chromas[j];
                let j_u32 = j as u32;

                let mut d_buf = [0.0f32; BLOCK];
                for lane in 0..BLOCK {
                    d_buf[lane] = cie94_sq_precomp(
                        blk.l[lane],
                        blk.a[lane],
                        blk.b[lane],
                        blk.c[lane],
                        blk.inv_sc[lane],
                        blk.inv_sh_sq[lane],
                        ml,
                        ma,
                        mb,
                        mc,
                    );
                }
                for lane in 0..BLOCK {
                    let d = d_buf[lane];
                    let better = d < best_sq[lane];
                    best_sq[lane] = if better { d } else { best_sq[lane] };
                    best_idx[lane] = if better { j_u32 } else { best_idx[lane] };
                }
            }
        } else {
            for j in 0..k {
                let ml = means[j].l;
                let ma = means[j].a;
                let mb = means[j].b;
                let mc = mean_chromas[j];
                let j_u32 = j as u32;

                for lane in lo..hi {
                    let d = cie94_sq_precomp(
                        blk.l[lane],
                        blk.a[lane],
                        blk.b[lane],
                        blk.c[lane],
                        blk.inv_sc[lane],
                        blk.inv_sh_sq[lane],
                        ml,
                        ma,
                        mb,
                        mc,
                    );
                    if d < best_sq[lane] {
                        best_sq[lane] = d;
                        best_idx[lane] = j_u32;
                    }
                }
            }
        }

        for lane in lo..hi {
            let w = blk.w[lane];
            let acc = &mut accs[best_idx[lane] as usize];
            acc.sum_w += w;
            acc.sum_l += w * blk.l[lane];
            acc.sum_a += w * blk.a[lane];
            acc.sum_b += w * blk.b[lane];
            acc.count += 1;
        }
    }

    accs
}

#[cfg(target_arch = "wasm32")]
fn accumulate_clusters(
    pre: &PrecompPixels,
    pixels: &Pixels,
    means: &Pixels,
    mean_chromas: &[f32],
    fast_finite: bool,
    weight: WeightFn,
) -> Vec<ClusterAcc> {
    accumulate_range(pre, pixels, 0, pixels.len(), means, mean_chromas, fast_finite, weight)
}

#[cfg(not(target_arch = "wasm32"))]
fn accumulate_clusters(
    pre: &PrecompPixels,
    pixels: &Pixels,
    means: &Pixels,
    mean_chromas: &[f32],
    fast_finite: bool,
    weight: WeightFn,
) -> Vec<ClusterAcc> {
    const NUM_THREADS: usize = 5;

    let num_pixels = pixels.len();
    let sample_size = num_pixels / NUM_THREADS;
    let k = means.len();
    let mut totals = vec![ClusterAcc::zero(); k];

    thread::scope(|s| {
        let mut threads = Vec::with_capacity(NUM_THREADS);

        for i in 0..NUM_THREADS {
            let start = i * sample_size;
            let end = cmp::min(start + sample_size, num_pixels);

            threads.push(s.spawn(move |_| {
                accumulate_range(pre, pixels, start, end, means, mean_chromas, fast_finite, weight)
            }));
        }

        for t in threads {
            let partial = t.join().unwrap();
            for (tot, part) in totals.iter_mut().zip(partial.iter()) {
                tot.sum_l += part.sum_l;
                tot.sum_a += part.sum_a;
                tot.sum_b += part.sum_b;
                tot.sum_w += part.sum_w;
                tot.count += part.count;
            }
        }
    })
    .unwrap();

    totals
}

/// Parallelized K-means++ clustering to create the palette from pixels
pub fn pigments_pixels(pixels: &Pixels, k: u8, weight: WeightFn, max_iter: Option<u16>) -> Vec<(LAB, f32)> {
    // Values referenced from https://scikit-learn.org/stable/modules/generated/sklearn.cluster.KMeans.html
    const TOLERANCE: f32 = 1e-4;
    const MAX_ITER: u16 = 300;

    let mut rng = rand::thread_rng();
    let k = k as usize;
    let num_pixels = pixels.len();

    // Randomly pick the starting cluster center
    let i: usize = rng.gen_range(0, num_pixels);
    let mut means: Pixels = Vec::with_capacity(k);
    means.push(pixels[i].clone());

    let pre = PrecompPixels::new(pixels, weight);

    // Pick the remaining (k-1) means using incremental min squared distances
    if k > 1 {
        let mut min_dists_sq = vec![f32::INFINITY; num_pixels];

        for _ in 0..(k - 1) {
            let check_nan = means.len() > 1;
            update_min_dists_sq(&pre, means.last().unwrap(), check_nan, &mut min_dists_sq);

            // Create a weighted distribution based on distance^2
            // If error occurs, return the means already found
            let dist = match WeightedIndex::new(&min_dists_sq) {
                Ok(t) => t,
                Err(_) => {
                    let mut palette: Vec<(LAB, f32)> =
                        means.iter().map(|c| (c.clone(), 0.0)).collect();

                    let len = num_pixels as f32;
                    if means.len() == 1 {
                        for _ in 0..num_pixels {
                            palette[0].1 += 1.0 / len;
                        }
                    } else {
                        for color in pixels.iter() {
                            let near = color.nearest(&means).0;
                            palette[near].1 += 1.0 / len;
                        }
                    }

                    return palette;
                }
            };

            // Using the distances^2 as weights, pick a color and use it as a cluster center
            means.push(pixels[dist.sample(&mut rng)].clone());
        }
    }

    let mut mean_chromas = vec![0.0f32; k];
    let mut accs: Vec<ClusterAcc>;
    let mut iters_left = max_iter.unwrap_or(MAX_ITER);

    loop {
        let mut fast_finite = pre.all_bounded;
        for (mc, m) in mean_chromas.iter_mut().zip(means.iter()) {
            fast_finite &= is_bounded_lab(m);
            *mc = (m.a * m.a + m.b * m.b).sqrt();
        }

        // Assignment and weighted-mean accumulation fused into a single pass
        accs = accumulate_clusters(&pre, pixels, &means, &mean_chromas, fast_finite, weight);

        // Updation step: New cluster means are calculated
        let mut changed: bool = false;
        for i in 0..k {
            let acc = accs[i];
            let new_mean = LAB {
                l: acc.sum_l / acc.sum_w,
                a: acc.sum_a / acc.sum_w,
                b: acc.sum_b / acc.sum_w,
            };
            if means[i].distance(&new_mean) > TOLERANCE {
                changed = true;
            }

            means[i] = new_mean;
        }

        iters_left -= 1;

        if !changed || iters_left <= 0 {
            break;
        }
    }

    // The length of every cluster divided by total pixels gives the dominance of each mean
    // For every mean, the corresponding dominance is added as a tuple item
    return accs
        .iter()
        .enumerate()
        .map(|(i, acc)| {
            (
                means[i].clone(),
                acc.count as f32 / num_pixels as f32,
            )
        })
        .collect();
}


#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn pigments(canvas: HtmlCanvasElement, k: u8, mood: Mood, batch_size: Option<u32>) -> JsValue {

    #[derive(Serialize)]
    struct PaletteColor {
        pub dominance: f32,
        pub hex: String,
        pub rgb: RGB,
        pub hsl: HSL,
    }

    // Get context from canvas element
    let ctx = canvas
        .get_context("2d")
        .unwrap()
        .unwrap()
        .dyn_into::<CanvasRenderingContext2d>()
        .unwrap();

    // Image data gathered from the canvas
    let data = ctx
        .get_image_data(0.0, 0.0, canvas.width() as f64, canvas.height() as f64)
        .unwrap()
        .data();

    // Convert to Pixels type
    let mut pixels: Pixels = (0..data.len())
        .step_by(4)
        .map(|i| LAB::from_rgb(data[i], data[i+1], data[i+2]))
        .collect();

    // Randomly choose a sample of batch size if given
    let batch = batch_size.unwrap_or(0);
    if batch != 0 && batch < canvas.width() * canvas.height() && batch > k.into() {
        let mut rng = rand::thread_rng();
        pixels = pixels
            .choose_multiple(&mut rng, batch as usize)
            .cloned()
            .collect();
    }
    
    // Generate the color palette and store it in a Vector of PaletteColor
    let weight: WeightFn = resolve_mood(&mood);
    let palettes: Vec<PaletteColor> = pigments_pixels(&pixels, k, weight, None)
        .iter()
        .map(|(color, dominance)| {
            let rgb = RGB::from(color);
            PaletteColor {
                dominance: *dominance,
                hex: rgb.hex(),
                rgb: rgb,
                hsl: HSL::from(color),
            }
        })
        .collect();

    // Convert to a JS value
    return JsValue::from_serde(&palettes).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weights::{resolve_mood, Mood};

    #[test]
    fn pigments_pixels_k1_exact_weighted_mean() {
        let weight = resolve_mood(&Mood::Dominant);
        // 335 pixels (> 5 * 64, exercises full BLOCK=64 vectorized path and partial tail)
        let mut pixels = Vec::with_capacity(335);
        for i in 0..335 {
            pixels.push(LAB {
                l: (i % 100) as f32,
                a: ((i % 41) as f32) - 20.0,
                b: ((i % 37) as f32) - 18.0,
            });
        }
        let res = pigments_pixels(&pixels, 1, weight, None);
        assert_eq!(res.len(), 1);

        let expected_n = if cfg!(target_arch = "wasm32") {
            pixels.len()
        } else {
            (pixels.len() / 5) * 5
        };
        let mut sl = 0.0f64;
        let mut sa = 0.0f64;
        let mut sb = 0.0f64;
        for p in &pixels[..expected_n] {
            sl += p.l as f64;
            sa += p.a as f64;
            sb += p.b as f64;
        }
        let n_f = expected_n as f64;
        assert!((res[0].0.l as f64 - sl / n_f).abs() < 1e-4);
        assert!((res[0].0.a as f64 - sa / n_f).abs() < 1e-4);
        assert!((res[0].0.b as f64 - sb / n_f).abs() < 1e-4);
        assert!((res[0].1 - (expected_n as f32 / pixels.len() as f32)).abs() < 1e-6);
    }

    #[test]
    fn pigments_pixels_respects_custom_weight_fn() {
        fn lightness_weight(c: &LAB) -> f32 {
            1.0 + c.l
        }
        let mut pixels = Vec::new();
        for _ in 0..200 {
            pixels.push(LAB {
                l: 10.0,
                a: 0.0,
                b: 0.0,
            });
            pixels.push(LAB {
                l: 90.0,
                a: 0.0,
                b: 0.0,
            });
        }
        let res = pigments_pixels(&pixels, 1, lightness_weight, None);
        assert_eq!(res.len(), 1);
        // Weighted mean of (10 with w=11) and (90 with w=91): (110 + 8190) / 102 = 81.37255
        let expected_l = (11.0 * 10.0 + 91.0 * 90.0) / (11.0 + 91.0);
        assert!(
            (res[0].0.l - expected_l).abs() < 1e-3,
            "got={} expected={}",
            res[0].0.l,
            expected_l
        );
    }

    #[test]
    fn pigments_pixels_recovers_well_separated_clusters() {
        let weight = resolve_mood(&Mood::Dominant);
        let centers = [
            LAB {
                l: 20.0,
                a: 50.0,
                b: -40.0,
            },
            LAB {
                l: 55.0,
                a: -45.0,
                b: 35.0,
            },
            LAB {
                l: 85.0,
                a: 10.0,
                b: 60.0,
            },
        ];
        // 450 pixels (divisible by 5, > 64 per thread -> hits vectorized block + tail)
        let mut pixels = Vec::with_capacity(450);
        for i in 0..450 {
            let base = &centers[i % 3];
            let jitter = ((i % 7) as f32 - 3.0) * 0.05;
            pixels.push(LAB {
                l: base.l + jitter,
                a: base.a - jitter,
                b: base.b + jitter,
            });
        }
        let mut res = pigments_pixels(&pixels, 3, weight, None);
        assert_eq!(res.len(), 3);
        res.sort_by(|(a, _), (b, _)| a.l.partial_cmp(&b.l).unwrap());
        for (got, want) in res.iter().zip(centers.iter()) {
            assert!(
                got.0.distance(want) < 0.25,
                "cluster mean drift: got={} want={}",
                got.0,
                want
            );
            assert!(
                (got.1 - (1.0 / 3.0)).abs() < 0.02,
                "dominance mismatch: {}",
                got.1
            );
        }
    }

    #[test]
    fn pigments_pixels_uniform_image_triggers_weighted_index_fallback() {
        let weight = resolve_mood(&Mood::Dominant);
        let c = LAB {
            l: 42.0,
            a: -12.0,
            b: 28.0,
        };
        let pixels = vec![c.clone(); 500];
        let res = pigments_pixels(&pixels, 5, weight, None);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].0.distance(&c), 0.0);
        assert!((res[0].1 - 1.0).abs() < 1e-4);
    }

    #[test]
    fn accumulate_range_handles_extreme_coords_via_fallback() {
        let weight = resolve_mood(&Mood::Dominant);
        let mut pixels = vec![
            LAB {
                l: 25.0,
                a: 10.0,
                b: -10.0,
            };
            99
        ];
        // Extreme finite coordinate (> SAFE_COORD_BOUND) forces !all_bounded fallback.
        pixels.push(LAB {
            l: 1e19,
            a: 0.0,
            b: 0.0,
        });
        let pre = PrecompPixels::new(&pixels, weight);
        assert!(!pre.all_bounded);
        let means = vec![
            LAB {
                l: 25.0,
                a: 10.0,
                b: -10.0,
            },
            LAB {
                l: 1e19,
                a: 0.0,
                b: 0.0,
            },
        ];
        let chromas: Vec<f32> = means.iter().map(|m| m.chroma()).collect();
        let accs = accumulate_range(&pre, &pixels, 0, pixels.len(), &means, &chromas, false, weight);
        assert_eq!(accs[0].count, 99);
        assert_eq!(accs[1].count, 1);
    }

    #[test]
    #[should_panic(expected = "NaN encountered")]
    fn accumulate_range_panics_on_nan_in_fallback() {
        let weight = resolve_mood(&Mood::Dominant);
        let pixels = vec![
            LAB {
                l: 10.0,
                a: 0.0,
                b: 0.0,
            },
            LAB {
                l: f32::NAN,
                a: 0.0,
                b: 0.0,
            },
        ];
        let pre = PrecompPixels::new(&pixels, weight);
        assert!(!pre.all_bounded);
        let means = vec![
            LAB {
                l: 10.0,
                a: 0.0,
                b: 0.0,
            },
            LAB {
                l: 80.0,
                a: 0.0,
                b: 0.0,
            },
        ];
        let chromas: Vec<f32> = means.iter().map(|m| m.chroma()).collect();
        let _ = accumulate_range(&pre, &pixels, 0, pixels.len(), &means, &chromas, false, weight);
    }

    #[test]
    #[should_panic(expected = "NaN encountered")]
    fn update_min_dists_sq_panics_on_nan_when_checked() {
        let weight = resolve_mood(&Mood::Dominant);
        let pixels = vec![
            LAB {
                l: 10.0,
                a: 0.0,
                b: 0.0,
            },
            LAB {
                l: f32::NAN,
                a: 0.0,
                b: 0.0,
            },
        ];
        let pre = PrecompPixels::new(&pixels, weight);
        let mut min_dists_sq = vec![f32::INFINITY; pixels.len()];
        update_min_dists_sq(&pre, &pixels[0], true, &mut min_dists_sq);
    }
}
