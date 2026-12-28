use crate::core::models::{AuroraColor, DetectionResult};

/// Aurora detection engine: pure logic, operates on image pixel data.
///
/// What tells an aurora from everything else in a night sky is one colour
/// axis, green against magenta. Clouds lit by a town (orange), moonlight
/// (white), twilight (blue): all these lights are close to the glow of a hot
/// body and move along the orange-blue axis only. An aurora leaves it: the
/// oxygen green line adds green alone, the red and violet ones add red and
/// blue without green. Steps:
/// 1. mean linear light of a 16×12 grid of cells, brightest pixels (stars)
///    left out, Moon and lamps masked;
/// 2. tint of each cell, `ln G - (ln R + ln B) / 2` ([`tint`]): a ratio, so
///    neither the exposure nor the white balance of the camera moves the
///    contrast between two cells;
/// 3. contrast of the greenest cells against the sky of the same photo, over
///    a threshold that follows the grain of that sky ([`grain`]): a smooth
///    moonlit sky lets a fainter aurora through than a noisy one. Same for
///    the magenta side (red and violet), and a fixed threshold for a sky
///    green all over;
///    A light whose green is weaker than its red or blue loses contrast
///    ([`off_green`]): a very saturated orange lamp or blue sky is not white
///    enough for the ratio of step 2 alone;
/// 4. at least [`MIN_BLOCKS`] blocks of the sky touched (not one lamp);
/// 5. hysteresis, and the twilight gate (`core::sky`).
///
/// The constants were chosen on real photos (Svalbard, then 105 night photos
/// of many cameras) and checked on 89 others: see `docs/DETECTION.md` for the figures and the limits.
pub struct AuroraDetector {
    /// ROI: top N% of the image (50–99)
    roi_top_percent: u32,
    green_threshold: f64,
    red_threshold: f64,
    blue_threshold: f64,
    luminosity_threshold: f64,
    area_min_percent: f64,
    hysteresis_on: f64,
    hysteresis_off: f64,
    moon_mask_enabled: bool,
    moon_luminance_threshold: f64,
    gate: DetectionGate,

    /// Hystérésis state
    was_detected: bool,
}

/// What the Sun and the Moon allow for the next frames (see `core::sky`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectionGate {
    /// The score is divided by this factor before the decision (>= 1).
    pub factor: f64,
    /// No detection at all (bright twilight).
    pub suspended: bool,
}

impl Default for DetectionGate {
    fn default() -> Self {
        Self { factor: 1.0, suspended: false }
    }
}

/// Grid of the cells over the ROI. On the 320×240 thumbnail a cell is 20×13
/// pixels with the default 65 % ROI.
const GRID_W: u32 = 16;
const GRID_H: u32 = 12;
/// Share of the cells (least green first) that gives the sky of the photo.
const BACKGROUND_QUANTILE: f64 = 0.25;
/// The sky of the photo is never taken more magenta than this under neutral
/// (or under the middle of the photo, for a camera with a cast): a dark rock
/// or a red aurora over a quarter of the image must not make the rest green.
const MAGENTA_FLOOR: f64 = 0.05;
/// Cells (greenest, or most magenta) whose mean gives the contrast: 3 % of
/// the grid, an aurora low on the horizon or in a corner.
const TOP_CELLS: usize = 6;
/// Green contrast needed, in grains of the sky, and its limits. The upper one
/// applies to a noisy or very structured sky, the lower one to a perfectly
/// smooth sky.
const GREEN_GRAINS: f64 = 8.0;
const GREEN_LIMITS: (f64, f64) = (0.10, 0.25);
/// Same on the magenta side, stricter: lamps and noise spill more there.
const RED_GRAINS: f64 = 10.0;
const RED_LIMITS: (f64, f64) = (0.15, 0.30);
/// A light whose green is weaker than its red or its blue is a lamp, a
/// twilight or a blue sky, however far it is from white: a very saturated
/// orange or blue also has a green [`tint`]. Past this margin (natural
/// logarithm), its contrast drops by [`OFF_GREEN_LOSS`] times the excess.
const OFF_GREEN_MARGIN: f64 = 0.10;
const OFF_GREEN_LOSS: f64 = 4.0;
/// Not applied where the light added to the sky is green by this factor over
/// red and blue: a faint aurora in front of a blue or orange sky.
const ADDED_GREEN: f64 = 1.7;
/// Share of the cells (least green first) that gives the colour of the sky
/// under that added light.
const SKY_COLOUR_QUANTILE: f64 = 0.35;
/// Tint of the sky itself above which the whole sky is green.
const WHOLE_SKY_TINT: f64 = 0.55;
/// Contrast at which the aurora counts as strong (confidence 1).
const STRONG_CONTRAST: f64 = 0.90;
/// Default thresholds of the configuration: the settings page scales the
/// thresholds above relatively to them (lower = more sensitive).
const DEFAULT_GREEN: f64 = 15.0;
const DEFAULT_RED: f64 = 10.0;
const DEFAULT_VIOLET: f64 = 8.0;
/// Blocks of 4×3 cells (4×4 blocks over the ROI) an aurora must touch, with
/// a cell that has at least this share of the contrast (not the rim of the
/// halo of a lamp).
const MIN_BLOCKS: usize = 2;
const BLOCK_SHARE: f64 = 0.25;
/// Share of the brightest pixels of a cell left out (stars, hot pixels).
const STAR_SHARE: f64 = 0.10;
/// A cell darker than this share of the light of `luminosity_threshold` has
/// no colour, only noise: mountains, black corners, lens cap. Left out.
const DARK_SHARE: f64 = 0.30;
/// Light added to every channel before the ratios (share of that limit).
const DARK_MARGIN: f64 = 0.12;
/// Fewer lit cells than this: nothing to compare.
const MIN_LIT_CELLS: usize = 2 * TOP_CELLS;
/// Saturated white pixels (all channels at least this value): the Moon,
/// street lamps. Never an aurora, which saturates one colour only.
const SATURATED: u8 = 250;

/// Colour dominance of a pixel: (green, red, blue) minus the mean of the
/// two other channels. Logged only, the decision uses [`tint`].
fn dominance(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    (g - (r + b) / 2.0, r - (g + b) / 2.0, b - (r + g) / 2.0)
}

/// Mean linear light (R, G, B) of a cell; `None`: masked.
pub type Cell = Option<[f64; 3]>;

/// Green (positive) or magenta (negative) tint of a linear light.
fn tint(c: &[f64; 3], dark: f64) -> f64 {
    (c[1] + dark).ln() - 0.5 * ((c[0] + dark).ln() + (c[2] + dark).ln())
}

/// What a cell loses because green is not its strongest colour
/// ([`OFF_GREEN_MARGIN`]). `sky`: colour of the sky of the photo.
fn off_green(c: &[f64; 3], sky: &[f64; 3], dark: f64) -> f64 {
    let c = c.map(|v| v + dark);
    let off = (c[0].max(c[2]) / c[1]).ln() - OFF_GREEN_MARGIN;
    if off <= 0.0 {
        return 0.0;
    }
    // Largest share of the sky that fits in this light; the rest was added
    let share = (0..3).map(|i| c[i] / sky[i]).fold(f64::MAX, f64::min);
    let added = [0, 1, 2].map(|i| c[i] - sky[i] * share);
    if added[1] > 0.0 && added[1] >= ADDED_GREEN * added[0].max(added[2]) { 0.0 } else { off * OFF_GREEN_LOSS }
}

/// Mean colour (geometric) of the least green cells, `dark` added.
fn sky_colour(cells: &[Cell], tints: &[Option<f64>], limit: f64, dark: f64) -> [f64; 3] {
    let (mut sum, mut n) = ([0.0; 3], 0.0);
    for (c, t) in cells.iter().zip(tints) {
        let (Some(c), Some(_)) = (c, t.filter(|t| *t <= limit)) else { continue };
        for (s, v) in sum.iter_mut().zip(c) {
            *s += (v + dark).ln();
        }
        n += 1.0;
    }
    sum.map(|s| (s / f64::max(n, 1.0)).exp())
}

/// Grain of a sky: usual tint difference between two neighbouring cells
/// (median, scaled to read as the standard deviation of one cell).
fn grain(tints: &[Option<f64>], gw: usize) -> f64 {
    let mut d = Vec::with_capacity(tints.len() * 2);
    for (i, t) in tints.iter().enumerate() {
        let Some(t) = t else { continue };
        let right = if (i + 1) % gw != 0 { tints.get(i + 1) } else { None };
        for n in [right, tints.get(i + gw)].into_iter().flatten().flatten() {
            d.push((t - n).abs());
        }
    }
    quantile(&mut d, 0.5) / 0.954
}

/// Value of rank `q` (0..1) of a list (sorted in place).
fn quantile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values[((values.len() - 1) as f64 * q).floor() as usize]
}

/// What the grid of one photo shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyScore {
    /// Contrast over its threshold (>= 1 for an aurora).
    pub score: f64,
    pub color: AuroraColor,
    /// Contrast itself (ratio of light, natural logarithm).
    pub contrast: f64,
    /// Cells above the threshold (% of the cells).
    pub area: f64,
    /// Tint of the sky of this photo.
    pub background: f64,
    /// Blocks of the sky with a cell above the hold threshold.
    pub blocks: usize,
}

impl SkyScore {
    const NONE: Self = Self { score: 0.0, color: AuroraColor::None, contrast: 0.0, area: 0.0, background: 0.0, blocks: 0 };
}

/// Blocks (4×4 over the grid) with a cell above `limit`.
fn blocks_above(excess: &[Option<f64>], gw: usize, limit: f64) -> usize {
    let gh = excess.len().div_ceil(gw).max(1);
    let mut blocks = [false; 16];
    for (i, e) in excess.iter().enumerate() {
        if e.is_some_and(|e| e > limit) {
            blocks[(i / gw * 4 / gh) * 4 + (i % gw) * 4 / gw] = true;
        }
    }
    blocks.iter().filter(|b| **b).count()
}

/// Contrast of the `TOP_CELLS` largest values of `excess`, over `threshold`.
fn contrast_score(excess: &[Option<f64>], gw: usize, threshold: f64, hold: f64) -> SkyScore {
    let mut v: Vec<f64> = excess.iter().flatten().copied().collect();
    if v.is_empty() || threshold <= 0.0 {
        return SkyScore::NONE;
    }
    v.sort_by(|a, b| b.total_cmp(a));
    let top = v.len().min(TOP_CELLS);
    let contrast = (v[..top].iter().sum::<f64>() / top as f64).max(0.0);
    SkyScore {
        score: contrast / threshold,
        contrast,
        area: v.iter().filter(|e| **e > threshold).count() as f64 / v.len() as f64 * 100.0,
        blocks: blocks_above(excess, gw, (threshold * hold).max(contrast * BLOCK_SHARE)),
        ..SkyScore::NONE
    }
}

/// Settings of [`score_cells`].
#[derive(Debug, Clone, Copy)]
pub struct Sensitivity {
    /// Thresholds of each colour, relative to the default ones (1).
    pub green: f64,
    pub red: f64,
    pub violet: f64,
    /// Share of the threshold that keeps an aurora already seen.
    pub hold: f64,
    /// Linear light under which a cell has no colour.
    pub dark: f64,
}

/// Score a grid of cells, `gw` cells wide.
pub fn score_cells(cells: &[Cell], gw: usize, set: Sensitivity) -> SkyScore {
    let Sensitivity { green, red, violet, hold, dark } = set;
    let lit = |c: &&[f64; 3]| c.iter().sum::<f64>() / 3.0 >= dark;
    let tints: Vec<Option<f64>> = cells.iter().map(|c| c.as_ref().filter(lit).map(|c| tint(c, dark * DARK_MARGIN))).collect();
    let mut sorted: Vec<f64> = tints.iter().flatten().copied().collect();
    if sorted.len() < MIN_LIT_CELLS || gw == 0 {
        return SkyScore::NONE;
    }
    let middle = quantile(&mut sorted, 0.5);
    let sky = quantile(&mut sorted, BACKGROUND_QUANTILE).max(middle.min(0.0) - MAGENTA_FLOOR);
    let grain = grain(&tints, gw);
    let limit = |grains: f64, (lo, hi): (f64, f64)| (grains * grain).clamp(lo, hi);

    // Green against the sky of the photo, for the lights that are green
    let colour = sky_colour(cells, &tints, quantile(&mut sorted, SKY_COLOUR_QUANTILE), dark * DARK_MARGIN);
    let losses: Vec<Option<f64>> = cells.iter().zip(&tints).map(|(c, t)| t.and(c.as_ref()).map(|c| off_green(c, &colour, dark * DARK_MARGIN))).collect();
    let excess: Vec<Option<f64>> = tints.iter().zip(&losses).map(|(t, l)| Some((*t)? - sky - (*l)?)).collect();
    let mut best = contrast_score(&excess, gw, limit(GREEN_GRAINS, GREEN_LIMITS) * green, hold);
    // Spread counted on the tint alone: the pale rim of an aurora in a corner
    // of the image is part of it
    if best.contrast > 0.0 {
        let tinted: Vec<Option<f64>> = tints.iter().map(|t| t.map(|t| t - sky)).collect();
        best.blocks = blocks_above(&tinted, gw, (limit(GREEN_GRAINS, GREEN_LIMITS) * green * hold).max(best.contrast * BLOCK_SHARE));
    }
    best.color = AuroraColor::Green;

    // Green all over: nothing to compare with, the tint itself
    let usual_loss = quantile(&mut losses.iter().flatten().copied().collect::<Vec<_>>(), 0.5);
    let whole = if green > 0.0 { (sky - usual_loss) / (WHOLE_SKY_TINT * green) } else { 0.0 };
    if whole > best.score {
        best = SkyScore { score: whole, contrast: sky, area: 100.0, blocks: 16, ..best };
    }

    // Magenta side. An aurora adds light: a cell darker than the sky (rock,
    // tree, black corner of the image) does not count.
    let light = |c: &[f64; 3]| c[0] + c[2];
    let mut lights: Vec<f64> = cells.iter().flatten().map(light).collect();
    let usual = quantile(&mut lights, 0.5);
    let excess: Vec<Option<f64>> = cells
        .iter()
        .zip(&tints)
        .map(|(c, t)| Some(if light(c.as_ref()?) > usual { middle - (*t)? } else { 0.0 }))
        .collect();
    // Red or violet: the stronger light of the most magenta cells
    let peak = excess.iter().flatten().copied().fold(0.0, f64::max);
    let balance: f64 = cells
        .iter()
        .zip(&excess)
        .filter_map(|(c, e)| Some((c.as_ref()?, (*e)?)))
        .filter(|(_, e)| *e > peak * 0.5)
        .map(|(c, _)| c[0] - c[2])
        .sum();
    let (color, scale) = if balance >= 0.0 { (AuroraColor::Red, red) } else { (AuroraColor::Violet, violet) };
    let magenta = contrast_score(&excess, gw, limit(RED_GRAINS, RED_LIMITS) * scale, hold);
    if magenta.score > best.score {
        best = SkyScore { color, ..magenta };
    }
    best.background = sky;
    best
}

impl AuroraDetector {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        roi_top_percent: u32,
        green_threshold: f64,
        red_threshold: f64,
        blue_threshold: f64,
        luminosity_threshold: f64,
        area_min_percent: f64,
        hysteresis_on: f64,
        hysteresis_off: f64,
        moon_mask_enabled: bool,
        moon_luminance_threshold: f64,
    ) -> Self {
        Self {
            roi_top_percent: roi_top_percent.clamp(50, 99),
            green_threshold,
            red_threshold,
            blue_threshold,
            luminosity_threshold,
            area_min_percent,
            hysteresis_on,
            hysteresis_off,
            moon_mask_enabled,
            moon_luminance_threshold,
            gate: DetectionGate::default(),
            was_detected: false,
        }
    }

    /// Create from config (convenience).
    pub fn from_config(cfg: &crate::core::config::DetectionConfig) -> Self {
        Self::new(
            cfg.roi_top_percent,
            cfg.green_threshold,
            cfg.red_threshold,
            cfg.blue_threshold,
            cfg.luminosity_threshold,
            cfg.area_min_percent,
            cfg.hysteresis_on,
            cfg.hysteresis_off,
            cfg.moon_mask_enabled,
            cfg.moon_luminance_threshold,
        )
    }

    pub fn update_config(&mut self, cfg: &crate::core::config::DetectionConfig) {
        self.roi_top_percent = cfg.roi_top_percent.clamp(50, 99);
        self.green_threshold = cfg.green_threshold;
        self.red_threshold = cfg.red_threshold;
        self.blue_threshold = cfg.blue_threshold;
        self.luminosity_threshold = cfg.luminosity_threshold;
        self.area_min_percent = cfg.area_min_percent;
        self.hysteresis_on = cfg.hysteresis_on;
        self.hysteresis_off = cfg.hysteresis_off;
        self.moon_mask_enabled = cfg.moon_mask_enabled;
        self.moon_luminance_threshold = cfg.moon_luminance_threshold;
    }

    /// Sun/Moon gate for the next frames (default: none).
    pub fn set_gate(&mut self, gate: DetectionGate) {
        self.gate = DetectionGate { factor: gate.factor.max(1.0), suspended: gate.suspended };
    }

    /// Analyze an image (RGB pixel data, width, height).
    /// Returns a DetectionResult with multi-color scoring.
    pub fn analyze(&mut self, rgb_data: &[u8], width: u32, height: u32) -> DetectionResult {
        if rgb_data.len() < (width * height * 3) as usize {
            return DetectionResult::negative();
        }

        // 1. Extract ROI (top N% of image)
        let roi_height = (height as f64 * self.roi_top_percent as f64 / 100.0) as u32;
        let roi_pixels = &rgb_data[0..(width * roi_height * 3) as usize];
        let total_roi_pixels = (width * roi_height) as usize;

        if total_roi_pixels == 0 {
            return DetectionResult::negative();
        }

        // 2. Build moon mask (if enabled): bright cells, and saturated
        // white blobs (the Moon itself is 1 to 2 pixels on the thumbnail,
        // its halo is what saturates)
        let moon_mask = if self.moon_mask_enabled {
            let mut m = self.compute_moon_mask(roi_pixels, width, roi_height);
            mask_saturated_blobs(roi_pixels, width, roi_height, &mut m);
            m
        } else {
            vec![false; total_roi_pixels]
        };
        let moon_masked = moon_mask.iter().any(|&m| m);

        // 3. Per-colour dominance (global means, logged only) and pixels of
        // each cell of the grid.
        let hold = if self.hysteresis_on > 0.0 { (self.hysteresis_off / self.hysteresis_on).clamp(0.0, 1.0) } else { 1.0 };
        let gw = GRID_W.min(width).max(1);
        let gh = GRID_H.min(roi_height).max(1);
        let mut cell_px: Vec<Vec<[u8; 3]>> = vec![Vec::with_capacity(total_roi_pixels / (gw * gh) as usize + 1); (gw * gh) as usize];
        let mut green_total = 0.0_f64;
        let mut red_total = 0.0_f64;
        let mut blue_total = 0.0_f64;
        let mut lum_total = 0.0_f64;
        let mut pixel_count = 0u32;

        for i in 0..total_roi_pixels {
            if moon_mask[i] {
                continue;
            }
            let (x, y) = (i as u32 % width, i as u32 / width);
            let px = [roi_pixels[i * 3], roi_pixels[i * 3 + 1], roi_pixels[i * 3 + 2]];
            cell_px[((y * gh / roi_height) * gw + x * gw / width) as usize].push(px);
            pixel_count += 1;

            let [r, g, b] = px.map(f64::from);
            let lum = (r + g + b) / 3.0;
            if lum < self.luminosity_threshold {
                continue;
            }
            let (gs, rs, bs) = dominance(r, g, b);
            green_total += gs.max(0.0);
            red_total += rs.max(0.0);
            blue_total += bs.max(0.0);
            lum_total += lum;
        }

        if pixel_count == 0 {
            return DetectionResult::negative();
        }

        let pf = pixel_count as f64;
        let green_score = green_total / pf;
        let red_score = red_total / pf;
        let violet_score = blue_total / pf; // blue serves as violet proxy
        let luminosity = lum_total / pf;

        // 4. Score of the grid
        let lut = crate::core::denoise::to_linear_lut();
        // A cell mostly hidden by the mask is left out
        let full = total_roi_pixels / cell_px.len();
        let cells: Vec<Cell> = cell_px.iter_mut().map(|p| if p.len() * 4 < full { None } else { cell_light(p, lut) }).collect();
        let dark = DARK_SHARE * lut[self.luminosity_threshold.clamp(0.0, 255.0) as usize] as f64 + 1e-6;
        let s = score_cells(&cells, gw as usize, Sensitivity {
            green: self.green_threshold / DEFAULT_GREEN,
            red: self.red_threshold / DEFAULT_RED,
            violet: self.blue_threshold / DEFAULT_VIOLET,
            hold,
            dark,
        });
        let mut aurora_color = s.color;
        let background = s.background;
        let aurora_score = s.score;
        let area_percent = s.area;

        // 5. Not a single lamp
        let is_spread = s.blocks >= MIN_BLOCKS;

        // 6. Sun/Moon gate, then hystérésis decision on the gated score
        let gated = aurora_score / self.gate.factor.max(1.0);
        let detected = if self.gate.suspended {
            false
        } else if self.was_detected {
            // Was detected: stay detected unless score drops below hysteresis_off
            gated >= self.hysteresis_off && is_spread
        } else {
            // Not detected: trigger only on a clear aurora over enough area
            gated >= self.hysteresis_on && area_percent > self.area_min_percent && is_spread
        };
        self.was_detected = detected;
        // Below the hold threshold the dominant colour is noise, not aurora
        if aurora_score < self.hysteresis_off {
            aurora_color = AuroraColor::None;
        }

        // Confidence: strength of the aurora against the sky, it sets how
        // short the exposure gets.
        let confidence = if detected {
            let floor = GREEN_LIMITS.0 * hold;
            ((s.contrast - floor) / (STRONG_CONTRAST - floor)).clamp(0.01, 1.0)
        } else {
            0.0
        };

        DetectionResult {
            detected,
            aurora_score,
            aurora_color,
            green_score,
            red_score,
            violet_score,
            area_percent,
            luminosity,
            confidence,
            moon_masked,
            background,
            gate_factor: self.gate.factor.max(1.0),
            suspended: self.gate.suspended,
        }
    }

    /// Compute a boolean mask for "moon" bright blobs.
    /// Works on a downscaled grid (16×12) for speed, then expands back.
    fn compute_moon_mask(&self, rgb_data: &[u8], width: u32, height: u32) -> Vec<bool> {
        let total = (width * height) as usize;
        let mut mask = vec![false; total];

        let grid_w = 16u32.min(width);
        let grid_h = 12u32.min(height);
        let cell_w = width / grid_w;
        let cell_h = height / grid_h;

        if cell_w == 0 || cell_h == 0 {
            return mask;
        }

        // Compute mean luminance per grid cell
        let mut grid_lum = vec![0.0_f64; (grid_w * grid_h) as usize];
        for gy in 0..grid_h {
            for gx in 0..grid_w {
                let mut sum = 0.0_f64;
                let mut count = 0u32;
                for y in (gy * cell_h)..((gy + 1) * cell_h).min(height) {
                    for x in (gx * cell_w)..((gx + 1) * cell_w).min(width) {
                        let idx = ((y * width + x) * 3) as usize;
                        if idx + 2 < rgb_data.len() {
                            let r = rgb_data[idx] as f64;
                            let g = rgb_data[idx + 1] as f64;
                            let b = rgb_data[idx + 2] as f64;
                            sum += (r + g + b) / 3.0;
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    grid_lum[(gy * grid_w + gx) as usize] = sum / count as f64;
                }
            }
        }

        // Find bright cells (moon candidates)
        let mut bright_cells: Vec<bool> = grid_lum.iter()
            .map(|&l| l > self.moon_luminance_threshold)
            .collect();

        // Expand: if a cell is bright, also mark its 8 neighbors (dilate)
        let mut expanded = bright_cells.clone();
        for gy in 0..grid_h {
            for gx in 0..grid_w {
                if bright_cells[(gy * grid_w + gx) as usize] {
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let ny = gy as i32 + dy;
                            let nx = gx as i32 + dx;
                            if ny >= 0 && ny < grid_h as i32 && nx >= 0 && nx < grid_w as i32 {
                                expanded[(ny as u32 * grid_w + nx as u32) as usize] = true;
                            }
                        }
                    }
                }
            }
        }
        bright_cells = expanded;

        // Mark mask for all pixels in bright cells (only if at least one bright cell)
        if !bright_cells.iter().any(|&b| b) {
            return mask;
        }

        for gy in 0..grid_h {
            for gx in 0..grid_w {
                if !bright_cells[(gy * grid_w + gx) as usize] {
                    continue;
                }
                for y in (gy * cell_h)..((gy + 1) * cell_h).min(height) {
                    for x in (gx * cell_w)..((gx + 1) * cell_w).min(width) {
                        let idx = (y * width + x) as usize;
                        if idx < total {
                            mask[idx] = true;
                        }
                    }
                }
            }
        }

        mask
    }

    /// Reset hystérésis state (e.g., when entering Watch phase).
    pub fn reset(&mut self) {
        self.was_detected = false;
    }
}


/// Mean linear light of the pixels of a cell without the brightest ones.
fn cell_light(px: &mut [[u8; 3]], lut: &[f32; 256]) -> Cell {
    if px.is_empty() {
        return None;
    }
    let keep = ((px.len() as f64 * (1.0 - STAR_SHARE)).round() as usize).max(1);
    let sum = |p: &[u8; 3]| p.iter().map(|&v| v as u32).sum::<u32>();
    if keep < px.len() {
        px.select_nth_unstable_by_key(keep, sum);
    }
    let mut light = [0.0; 3];
    for p in &px[..keep] {
        for (l, &v) in light.iter_mut().zip(p) {
            *l += lut[v as usize] as f64;
        }
    }
    Some(light.map(|l| l / keep as f64))
}

/// Mask the connected blobs of saturated white pixels and a margin around
/// them (3 times their radius plus 2 pixels): the Moon and its halo, street
/// lamps. Used while the orientation of the camera is unknown (no position
/// of the Moon in the image).
fn mask_saturated_blobs(rgb: &[u8], width: u32, height: u32, mask: &mut [bool]) {
    let (w, h) = (width as usize, height as usize);
    let n = w * h;
    let white = |i: usize| rgb[i * 3] >= SATURATED && rgb[i * 3 + 1] >= SATURATED && rgb[i * 3 + 2] >= SATURATED;
    let mut seen = vec![false; n];
    let mut discs: Vec<(f64, f64, f64)> = Vec::new();
    for start in 0..n {
        if seen[start] || !white(start) {
            continue;
        }
        // Flood fill (4-connectivity)
        let (mut sx, mut sy, mut count) = (0.0, 0.0, 0usize);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % w, p / w);
            sx += x as f64;
            sy += y as f64;
            count += 1;
            let mut push = |q: usize| {
                if !seen[q] && white(q) {
                    seen[q] = true;
                    stack.push(q);
                }
            };
            if x > 0 { push(p - 1); }
            if x + 1 < w { push(p + 1); }
            if y > 0 { push(p - w); }
            if y + 1 < h { push(p + w); }
        }
        let radius = (count as f64 / std::f64::consts::PI).sqrt();
        discs.push((sx / count as f64, sy / count as f64, 3.0 * radius + 2.0));
    }
    // The largest blobs first, at most 64 (a lit village)
    discs.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    for (cx, cy, r) in discs.into_iter().take(64) {
        let (x0, x1) = ((cx - r).floor().max(0.0) as usize, ((cx + r).ceil() as usize).min(w.saturating_sub(1)));
        let (y0, y1) = ((cy - r).floor().max(0.0) as usize, ((cy + r).ceil() as usize).min(h.saturating_sub(1)));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                if dx * dx + dy * dy <= r * r {
                    mask[y * w + x] = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_detector() -> AuroraDetector {
        AuroraDetector::new(
            65, 15.0, 10.0, 8.0, 30.0,
            1.0, 1.0, 0.7,
            true, 240.0,
        )
    }

    /// Create a uniform color image (RGB).
    fn make_uniform_image(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let pixel_count = (width * height) as usize;
        let mut data = vec![0u8; pixel_count * 3];
        for i in 0..pixel_count {
            data[i * 3] = r;
            data[i * 3 + 1] = g;
            data[i * 3 + 2] = b;
        }
        data
    }

    /// Create an image with a green aurora-like glow in the top half.
    fn make_aurora_image(width: u32, height: u32) -> Vec<u8> {
        let pixel_count = (width * height) as usize;
        let mut data = vec![0u8; pixel_count * 3];
        let half = height / 2;
        for y in 0..height {
            for x in 0..width {
                let i = (y * width + x) as usize;
                if y < half {
                    // Green aurora glow
                    data[i * 3] = 20;     // R
                    data[i * 3 + 1] = 120; // G (dominant)
                    data[i * 3 + 2] = 30;  // B
                } else {
                    // Dark ground
                    data[i * 3] = 10;
                    data[i * 3 + 1] = 10;
                    data[i * 3 + 2] = 10;
                }
            }
        }
        data
    }

    /// Create a red aurora image.
    fn make_red_aurora_image(width: u32, height: u32) -> Vec<u8> {
        let pixel_count = (width * height) as usize;
        let mut data = vec![0u8; pixel_count * 3];
        let half = height / 2;
        for y in 0..height {
            for x in 0..width {
                let i = (y * width + x) as usize;
                if y < half {
                    data[i * 3] = 130;     // R (dominant)
                    data[i * 3 + 1] = 30;  // G
                    data[i * 3 + 2] = 40;  // B
                } else {
                    data[i * 3] = 10;
                    data[i * 3 + 1] = 10;
                    data[i * 3 + 2] = 10;
                }
            }
        }
        data
    }

    /// Create an image with a very bright moon blob.
    fn make_moon_image(width: u32, height: u32) -> Vec<u8> {
        let pixel_count = (width * height) as usize;
        let mut data = vec![0u8; pixel_count * 3];
        // Dark sky with a bright moon in top-left corner
        for y in 0..height {
            for x in 0..width {
                let i = (y * width + x) as usize;
                if x < width / 4 && y < height / 4 {
                    // Bright moon
                    data[i * 3] = 250;
                    data[i * 3 + 1] = 250;
                    data[i * 3 + 2] = 250;
                } else {
                    data[i * 3] = 15;
                    data[i * 3 + 1] = 15;
                    data[i * 3 + 2] = 15;
                }
            }
        }
        data
    }

    #[test]
    fn test_dark_sky_no_detection() {
        let mut det = default_detector();
        let img = make_uniform_image(100, 100, 10, 10, 10);
        let result = det.analyze(&img, 100, 100);
        assert!(!result.detected);
        assert_eq!(result.aurora_color, AuroraColor::None);
    }

    #[test]
    fn test_green_aurora_detection() {
        let mut det = default_detector();
        let img = make_aurora_image(100, 100);
        let result = det.analyze(&img, 100, 100);
        assert!(result.green_score > 0.0);
        assert!(result.aurora_score > 0.0);
        // Green should be the dominant color
        assert!(result.green_score > result.red_score);
    }

    #[test]
    fn test_red_aurora_detection() {
        let mut det = default_detector();
        let img = make_red_aurora_image(100, 100);
        let result = det.analyze(&img, 100, 100);
        assert!(result.red_score > 0.0);
        assert!(result.red_score > result.green_score);
    }

    #[test]
    fn test_moon_mask_excludes_bright_blob() {
        let mut det = default_detector();
        let img = make_moon_image(100, 100);
        let result = det.analyze(&img, 100, 100);
        assert!(result.moon_masked, "Moon should be detected and masked");
    }

    #[test]
    fn test_hysteresis_stickiness() {
        let mut det = default_detector();
        // Clear green aurora (dominance 95 for a threshold of 15): triggers
        let img = make_aurora_image(100, 100);
        let r1 = det.analyze(&img, 100, 100);
        assert!(r1.detected && r1.aurora_score >= 1.0, "{:?}", r1);

        // Fading aurora, over the whole sky (between 0.7 and 1.0)
        let weak = make_uniform_image(100, 100, 50, 62, 50);
        let held = det.analyze(&weak, 100, 100);
        assert!(held.detected, "held by the hysteresis: {:?}", held);
        assert!(held.aurora_score > 0.7 && held.aurora_score < 1.0);
        assert!(held.confidence > 0.0 && held.confidence < r1.confidence);

        // The same weak sky does not trigger from scratch
        let mut fresh = default_detector();
        assert!(!fresh.analyze(&weak, 100, 100).detected, "below the trigger threshold");

        // Gone: releases the detection
        let gone = det.analyze(&make_uniform_image(100, 100, 50, 55, 50), 100, 100);
        assert!(!gone.detected);
        assert_eq!(gone.aurora_color, AuroraColor::None);
    }

    #[test]
    fn confidence_grows_with_the_aurora_strength() {
        let mut a = default_detector();
        let mut b = default_detector();
        let medium = a.analyze(&make_uniform_image(100, 100, 40, 60, 40), 100, 100);
        let strong = b.analyze(&make_uniform_image(100, 100, 30, 80, 30), 100, 100);
        assert!(medium.detected && strong.detected);
        assert!(medium.confidence < strong.confidence, "{} < {}", medium.confidence, strong.confidence);
        assert_eq!(strong.confidence, 1.0);
    }

    #[test]
    fn a_red_aurora_is_seen_and_a_sky_all_red_is_not() {
        // Red glow on a third of a grey sky
        let img = sky_with_band(320, 240, (40, 40, 40), (75, 42, 45), 0.05, 0.25);
        let r = default_detector().analyze(&img, 320, 240);
        assert!(r.detected, "{:?}", r);
        assert_eq!(r.aurora_color, AuroraColor::Red);
        // The whole sky reddish: a town under the clouds, not an aurora
        let r = default_detector().analyze(&make_uniform_image(320, 240, 70, 45, 45), 320, 240);
        assert!(!r.detected, "{:?}", r);
    }

    #[test]
    fn clouds_lit_by_a_town_are_not_a_red_aurora() {
        // Before: score 3 to 4, "red" (colours of the photo of 25/02/2014
        // 23:34, Longyearbyen), here with a glow getting stronger downwards
        let (w, h) = (320, 240);
        let mut img = make_uniform_image(w, h, 0, 0, 0);
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 3) as usize;
                let k = 0.6 + y as f64 / h as f64;
                for (c, v) in [96.0, 60.0, 34.0].into_iter().enumerate() {
                    img[i + c] = (v * k) as u8;
                }
            }
        }
        let r = default_detector().analyze(&img, w, h);
        assert!(!r.detected && r.aurora_score < 0.7, "{:?}", r);
    }

    #[test]
    fn a_black_photo_or_black_corners_are_not_an_aurora() {
        // Lens cap, purple noise and a few grey letters: seen as an aurora
        // on a real photo of the camera of Longyearbyen (01/01/2014)
        let mut img = make_uniform_image(320, 240, 10, 1, 10);
        for i in 0..320 * 12 {
            img[i * 3 + 1] = if i % 3 == 0 { 40 } else { 1 };
        }
        let r = default_detector().analyze(&img, 320, 240);
        assert!(!r.detected && r.aurora_score == 0.0, "{:?}", r);
        // Round image of a fisheye: grey sky, black purple corners
        for (i, p) in img.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (dx, dy) = ((i % 320) as f64 - 160.0, (i / 320) as f64 - 120.0);
            *p = if dx.hypot(dy) < 110.0 { [55, 58, 52] } else { [10, 3, 10] };
        }
        let r = default_detector().analyze(&img, 320, 240);
        assert!(!r.detected, "{:?}", r);
    }

    #[test]
    fn a_dark_purple_rock_is_not_a_red_aurora() {
        let img = sky_with_band(320, 240, (40, 40, 40), (14, 8, 14), 0.50, 0.65);
        let r = default_detector().analyze(&img, 320, 240);
        assert!(!r.detected, "{:?}", r);
    }

    /// Grids of real photos (`testdata/aurores_svalbard`): label and cells.
    fn real_grids() -> Vec<(String, &'static str, Vec<Cell>)> {
        let labels = include_str!("../../testdata/aurores_svalbard/etiquettes.csv");
        let data = include_bytes!("../../testdata/aurores_svalbard/grilles.bin");
        let size = (GRID_W * GRID_H) as usize * 6;
        let grids: Vec<_> = labels
            .lines()
            .skip(1)
            .zip(data.chunks_exact(size))
            .map(|(line, g)| {
                let (name, label) = line.rsplit_once(',').unwrap();
                let v = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]) as f64 / 65535.0;
                (name.to_string(), label, g.as_chunks::<6>().0.iter().map(|c| Some([v(c), v(&c[2..]), v(&c[4..])])).collect())
            })
            .collect();
        assert_eq!((grids.len(), data.len()), (59, 59 * size));
        grids
    }

    const DEFAULT_SET: Sensitivity = Sensitivity { green: 1.0, red: 1.0, violet: 1.0, hold: 0.7, dark: 0.0039 };

    fn seen(cells: &[Cell]) -> bool {
        let s = score_cells(cells, GRID_W as usize, DEFAULT_SET);
        s.score >= 1.0 && s.area > 1.0 && s.blocks >= MIN_BLOCKS
    }

    /// Grids of real photos that were not used to write the detection
    /// (`testdata/nuits_openimages`): group, half and cells.
    fn unseen_grids() -> Vec<(String, &'static str, &'static str, Vec<Cell>)> {
        let labels = include_str!("../../testdata/nuits_openimages/etiquettes.csv");
        let data = include_bytes!("../../testdata/nuits_openimages/grilles.bin");
        let size = (GRID_W * GRID_H) as usize * 6;
        let grids: Vec<_> = labels
            .lines()
            .skip(1)
            .zip(data.chunks_exact(size))
            .map(|(line, g)| {
                let f: Vec<&str> = line.split(',').collect();
                let v = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
                let cell = |c: &[u8; 6]| {
                    let c = [v(c), v(&c[2..]), v(&c[4..])];
                    (c != [u16::MAX; 3]).then(|| c.map(|v| v as f64 / 65535.0))
                };
                (f[0].to_string(), f[1], f[2], g.as_chunks::<6>().0.iter().map(cell).collect())
            })
            .collect();
        assert_eq!((grids.len(), data.len()), (labels.lines().count() - 1, grids.len() * size));
        grids
    }

    /// Share (seen, total) of the photos of a group.
    fn count(half: Option<&str>, groups: &[&str]) -> (usize, usize) {
        unseen_grids().iter().filter(|(_, g, h, _)| groups.contains(g) && half.is_none_or(|x| x == *h)).fold((0, 0), |(n, t), (.., cells)| {
            let s = score_cells(cells, GRID_W as usize, DEFAULT_SET);
            (n + (s.score >= 1.0 && s.area > 1.0 && s.blocks >= MIN_BLOCKS) as usize, t + 1)
        })
    }

    #[test]
    fn dark_skies_without_aurora_rarely_trigger_on_unseen_photos() {
        let (seen, all) = count(Some("reglage"), &["aurore nette", "aurore faible"]);
        assert_eq!(seen, all, "every aurora still seen");
        let (seen, all) = count(Some("reglage"), &["etoiles", "lune", "nuages"]);
        // 22 before the colour rule
        assert!(seen <= 14, "{} false alarms out of {}", seen, all);
        // Half never looked at to choose the rule (18 before)
        assert!(count(Some("controle"), &["aurore nette", "aurore faible"]).0 >= 16);
        assert!(count(Some("controle"), &["etoiles", "lune", "nuages"]).0 <= 9);
        assert_eq!(count(None, &["noir"]).0, 0, "lens cap");
    }

    #[test]
    fn real_photos_with_and_without_aurora() {
        let (mut missed, mut false_alarms) = (Vec::new(), Vec::new());
        for (name, label, cells) in real_grids() {
            match (label, seen(&cells)) {
                ("nette" | "faible", false) => missed.push(name),
                ("aucune", true) => false_alarms.push(name),
                _ => {}
            }
        }
        // 29 with an aurora, 30 without (before: 18 seen, 19 false alarms)
        assert!(missed.len() <= 1, "{:?}", missed);
        assert!(false_alarms.len() <= 1, "{:?}", false_alarms);
    }

    #[test]
    fn the_exposure_does_not_change_the_score_of_a_real_sky() {
        let set = Sensitivity { dark: 1e-9, ..DEFAULT_SET };
        for (name, _, cells) in real_grids() {
            let half: Vec<Cell> = cells.iter().map(|c| c.map(|c| c.map(|v| v * 0.5))).collect();
            let (a, b) = (score_cells(&cells, GRID_W as usize, set), score_cells(&half, GRID_W as usize, set));
            assert!((a.score - b.score).abs() < 1e-3 && a.color == b.color, "{}: {:?} {:?}", name, a, b);
        }
    }

    #[test]
    fn a_real_aurora_is_seen_under_the_moon() {
        // Real light of an aurora (23/02/2014 03:06) added to a real sky
        // with the Moon up (18/02/2014 23:54), four times brighter than
        // the sky the aurora was photographed in.
        let grids = real_grids();
        let get = |n: &str| &grids.iter().find(|g| g.0 == n).unwrap().2;
        let light = |c: &[Cell]| c.iter().flatten().map(|c| c.iter().sum::<f64>()).sum::<f64>();
        let (aurora, moon) = (get("20140223030640,centre"), get("20140218235440,centre"));
        assert!(!seen(moon), "the moonlit clouds alone");
        let k = 4.0 * light(aurora) / light(moon);
        let sum: Vec<Cell> = aurora
            .iter()
            .zip(moon)
            .map(|(a, m)| Some(std::array::from_fn(|i| (a.unwrap()[i] + k * m.unwrap()[i]) * 0.2)))
            .collect();
        assert!(seen(&sum), "{:?}", score_cells(&sum, GRID_W as usize, DEFAULT_SET));
    }

    #[test]
    fn test_roi_clamp() {
        let det = AuroraDetector::new(30, 15.0, 10.0, 8.0, 30.0, 1.0, 1.0, 0.7, true, 240.0);
        assert_eq!(det.roi_top_percent, 50); // Clamped to 50
    }

    #[test]
    fn test_reset() {
        let mut det = default_detector();
        det.was_detected = true;
        det.reset();
        assert!(!det.was_detected);
    }

    #[test]
    fn test_night_without_aurora_never_run() {
        // Dark sky: should never detect aurora
        let mut det = default_detector();
        let img = make_uniform_image(100, 100, 5, 5, 5);
        for _ in 0..10 {
            let result = det.analyze(&img, 100, 100);
            assert!(!result.detected, "Dark sky should never trigger detection");
        }
    }

    /// Neutral sky of luminance `sky`, with rows `y0..y1` (fraction of the
    /// image height) painted `band`.
    fn sky_with_band(w: u32, h: u32, sky: (u8, u8, u8), band: (u8, u8, u8), y0: f64, y1: f64) -> Vec<u8> {
        let mut data = vec![0u8; (w * h * 3) as usize];
        for y in 0..h {
            let f = y as f64 / h as f64;
            let c = if f >= y0 && f < y1 { band } else { sky };
            for x in 0..w {
                let i = ((y * w + x) * 3) as usize;
                data[i] = c.0;
                data[i + 1] = c.1;
                data[i + 2] = c.2;
            }
        }
        data
    }

    #[test]
    fn faint_aurora_low_on_the_horizon_is_detected() {
        // D-8: faint band on the lowest 20 % of the 65 % ROI (rows 52 % to
        // 65 %), on a grey sky of luminance 40.
        let (w, h) = (320, 240);
        let img = sky_with_band(w, h, (40, 40, 40), (30, 50, 30), 0.52, 0.65);
        let r = default_detector().analyze(&img, w, h);
        assert!(r.detected, "{:?}", r);
        assert_eq!(r.aurora_color, AuroraColor::Green);
        assert!(r.area_percent > 15.0 && r.area_percent < 30.0, "{}", r.area_percent);
        // The same sky without the band: nothing
        let none = default_detector().analyze(&sky_with_band(w, h, (40, 40, 40), (40, 40, 40), 0.0, 0.0), w, h);
        assert!(!none.detected && none.aurora_score == 0.0, "{:?}", none);
    }

    /// Round picture of a circular fisheye: black corners around the sky.
    fn circle(mut img: Vec<u8>, w: u32, h: u32) -> Vec<u8> {
        let (cx, cy, r) = (w as f64 / 2.0, h as f64 / 2.0, w.min(h) as f64 / 2.0);
        for (i, p) in img.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (x, y) = ((i as u32 % w) as f64 - cx, (i as u32 / w) as f64 - cy);
            if x * x + y * y > r * r {
                p.fill(0);
            }
        }
        img
    }

    #[test]
    fn black_corners_of_a_fisheye_neither_hide_nor_make_an_aurora() {
        // Lying and standing camera
        for (w, h) in [(320, 240), (240, 320)] {
            let band = circle(sky_with_band(w, h, (40, 40, 40), (30, 50, 30), 0.40, 0.60), w, h);
            let r = default_detector().analyze(&band, w, h);
            assert!(r.detected, "{}x{} {:?}", w, h, r);
            for sky in [(40, 40, 40), (40, 45, 40), (52, 44, 36)] {
                let calm = circle(sky_with_band(w, h, sky, sky, 0.0, 0.0), w, h);
                let r = default_detector().analyze(&calm, w, h);
                assert!(!r.detected, "{}x{} {:?} {:?}", w, h, sky, r);
            }
        }
    }

    /// Darker and darker towards the corners, like a very wide straight lens
    /// (a tenth of the light in the corners).
    fn vignetted(mut img: Vec<u8>, w: u32, h: u32) -> Vec<u8> {
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        for (i, p) in img.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (x, y) = ((i as u32 % w) as f64 - cx, (i as u32 / w) as f64 - cy);
            let light = 1.0 - 0.9 * (x * x + y * y) / (cx * cx + cy * cy);
            for v in p {
                *v = (*v as f64 * light.powf(1.0 / 2.2)).round() as u8;
            }
        }
        img
    }

    #[test]
    fn dark_corners_of_a_wide_lens_neither_hide_nor_make_an_aurora() {
        for (w, h) in [(320, 240), (240, 320)] {
            for (from, to) in [(0.40, 0.60), (0.0, 0.15)] {
                let band = vignetted(sky_with_band(w, h, (40, 40, 40), (30, 50, 30), from, to), w, h);
                let r = default_detector().analyze(&band, w, h);
                assert!(r.detected, "{}x{} {} {:?}", w, h, from, r);
            }
            for sky in [(20, 20, 20), (40, 40, 40), (40, 45, 40), (52, 44, 36), (36, 40, 60), (90, 80, 70)] {
                let calm = vignetted(sky_with_band(w, h, sky, sky, 0.0, 0.0), w, h);
                let r = default_detector().analyze(&calm, w, h);
                assert!(!r.detected, "{}x{} {:?} {:?}", w, h, sky, r);
            }
        }
    }

    #[test]
    fn a_colour_cast_is_removed_as_sky_background() {
        let (w, h) = (320, 240);
        // Whole sky slightly green (dominance 5: light pollution, airglow)
        let cast = sky_with_band(w, h, (40, 45, 40), (40, 45, 40), 0.0, 0.0);
        let r = default_detector().analyze(&cast, w, h);
        assert!(!r.detected && r.aurora_score < 0.7, "{:?}", r);
        assert!((r.background - 0.21).abs() < 0.02, "background {}", r.background);
        // The same cast with a greener band
        let band = sky_with_band(w, h, (40, 45, 40), (33, 58, 33), 0.30, 0.45);
        let r = default_detector().analyze(&band, w, h);
        assert!(r.detected, "{:?}", r);
    }

    #[test]
    fn a_compact_green_light_is_not_spread() {
        // Green dominance 60 in a 40×30 corner (one block of the 4×4 grid)
        let (w, h) = (320, 240);
        let mut img = sky_with_band(w, h, (40, 40, 40), (40, 40, 40), 0.0, 0.0);
        for y in 10..40 {
            for x in 10..50 {
                let i = ((y * w + x) * 3) as usize;
                img[i] = 20;
                img[i + 1] = 80;
                img[i + 2] = 20;
            }
        }
        let r = default_detector().analyze(&img, w, h);
        assert!(!r.detected, "{:?}", r);
    }

    #[test]
    fn a_saturated_moon_and_its_halo_are_masked() {
        // Moon: 3×3 white pixels; halo: bluish pixels around (moonlit sky
        // under a daylight white balance) that would look violet otherwise
        let (w, h) = (320, 240);
        let mut img = sky_with_band(w, h, (40, 40, 40), (40, 40, 40), 0.0, 0.0);
        for y in 40..60u32 {
            for x in 150..170u32 {
                let i = ((y * w + x) * 3) as usize;
                let (dx, dy) = (x as i32 - 160, y as i32 - 50);
                if dx.abs() <= 1 && dy.abs() <= 1 {
                    img[i..i + 3].copy_from_slice(&[255, 255, 255]);
                } else if dx * dx + dy * dy <= 16 {
                    img[i..i + 3].copy_from_slice(&[120, 60, 140]);
                }
            }
        }
        let r = default_detector().analyze(&img, w, h);
        assert!(r.moon_masked);
        assert_eq!(r.violet_score, 0.0, "halo inside the mask: {:?}", r);
        assert!(!r.detected);
    }

    #[test]
    fn the_gate_raises_the_thresholds_or_suspends_the_detection() {
        // Triggers without gate
        let img = make_uniform_image(100, 100, 40, 60, 40);
        let mut det = default_detector();
        det.set_gate(DetectionGate { factor: 1.5, suspended: false });
        let r = det.analyze(&img, 100, 100);
        assert!(!r.detected, "{:?}", r);
        assert!(r.aurora_score > 1.0, "raw score kept for the log");
        assert_eq!(r.gate_factor, 1.5);
        // A strong aurora still triggers
        let strong = det.analyze(&make_uniform_image(100, 100, 30, 80, 30), 100, 100);
        assert!(strong.detected);
        // Twilight: nothing, whatever the score
        det.set_gate(DetectionGate { factor: 1.0, suspended: true });
        let r = det.analyze(&make_uniform_image(100, 100, 30, 80, 30), 100, 100);
        assert!(!r.detected && r.suspended && r.aurora_score > 3.0);
        // Gate lifted: back to normal
        det.set_gate(DetectionGate::default());
        assert!(det.analyze(&img, 100, 100).detected);
    }
}
