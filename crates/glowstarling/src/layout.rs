//! Where each LED sits on the shared 2D canvas.
//!
//! Every device gets a rectangle on a canvas that spans 0.0 to 1.0 on both axes
//! (shown 16:9 on the settings page). Inside that rectangle, each zone gets an equal
//! band. Matrix zones (keyboards, matrices) use OpenRGB's matrix map; other zones are
//! laid out as a line. Wide rectangles stack bands top to bottom and run lines left
//! to right; tall ones (RAM sticks, upright strips) turn that around.

use openrgb_sdk::Controller;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// An LED's position on the whole canvas (`x`, `y`), inside its own device
/// (`lx`, `ly`) and inside its own zone (`zx`, `zy`): for a keyboard's key grid,
/// `zy` runs from the top row to the bottom row even when the keyboard has more
/// zones (underglow, logo). A line of LEDs has `zy` 0.5.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LedPos {
    pub x: f32,
    pub y: f32,
    pub lx: f32,
    pub ly: f32,
    pub zx: f32,
    pub zy: f32,
}

/// Width over height of the canvas as the settings page shows it.
pub const CANVAS_ASPECT: f32 = 16.0 / 9.0;

/// Positions for every LED of `c`, indexed like the controller's LED list.
pub fn led_positions(c: &Controller, rect: Rect) -> Vec<LedPos> {
    let total = c.colors.len().max(c.leds.len());
    let mut local = vec![None; total];
    let mut in_zone = vec![(0.5f32, 0.5f32); total];
    let tall = rect.h > rect.w * CANVAS_ASPECT;
    // (along the line, across the bands) to (lx, ly).
    let place = |along: f32, across: f32| if tall { (across, along) } else { (along, across) };

    let zones: Vec<_> = c.zones.iter().filter(|z| z.leds_count > 0).collect();
    let bands = zones.len().max(1) as f32;

    for (band, zone) in zones.iter().enumerate() {
        let top = band as f32 / bands;
        let count = zone.leds_count as usize;
        let start = zone.start_index as usize;

        if let Some(m) = &zone.matrix {
            let (w, h) = (m.width.max(1) as f32, m.height.max(1) as f32);
            for (cell, &idx) in m.map.iter().enumerate() {
                let idx = idx as usize;
                if idx >= count || start + idx >= total {
                    continue;
                }
                let col = (cell % m.width.max(1) as usize) as f32;
                let row = (cell / m.width.max(1) as usize) as f32;
                in_zone[start + idx] = ((col + 0.5) / w, (row + 0.5) / h);
                // A matrix keeps its own orientation; only its band moves.
                local[start + idx] = Some(if tall {
                    (top + (col + 0.5) / w / bands, (row + 0.5) / h)
                } else {
                    ((col + 0.5) / w, top + (row + 0.5) / h / bands)
                });
            }
        }
        // Linear zones, and matrix LEDs the map left out.
        for i in 0..count {
            if let Some(slot) = local.get_mut(start + i)
                && slot.is_none() {
                    *slot = Some(place((i as f32 + 0.5) / count as f32, top + 0.5 / bands));
                    in_zone[start + i] = ((i as f32 + 0.5) / count as f32, 0.5);
                }
        }
    }

    local
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let (lx, ly) = p.unwrap_or_else(|| place((i as f32 + 0.5) / total as f32, 0.5));
            let (zx, zy) = in_zone[i];
            LedPos { x: rect.x + lx * rect.w, y: rect.y + ly * rect.h, lx, ly, zx, zy }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openrgb_sdk::{Color, Matrix, Zone};

    fn controller(zones: Vec<Zone>) -> Controller {
        let n: u32 = zones.iter().map(|z| z.leds_count).sum();
        Controller {
            index: 0,
            device_type: 0,
            name: "t".into(),
            vendor: String::new(),
            description: String::new(),
            version: String::new(),
            serial: String::new(),
            location: String::new(),
            modes: vec![],
            active_mode: 0,
            zones,
            leds: vec![],
            colors: vec![Color::BLACK; n as usize],
        }
    }

    fn zone(count: u32, start: u32, matrix: Option<Matrix>) -> Zone {
        Zone {
            name: "z".into(),
            zone_type: 0,
            leds_min: count,
            leds_max: count,
            leds_count: count,
            start_index: start,
            matrix,
        }
    }

    #[test]
    fn linear_zone_spreads_left_to_right() {
        let c = controller(vec![zone(4, 0, None)]);
        let p = led_positions(&c, Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 });
        assert_eq!(p.len(), 4);
        assert!((p[0].x - 0.125).abs() < 1e-6);
        assert!((p[3].x - 0.875).abs() < 1e-6);
        assert!((p[0].y - 0.5).abs() < 1e-6);
    }

    #[test]
    fn tall_box_runs_lines_top_to_bottom() {
        let c = controller(vec![zone(4, 0, None)]);
        // 0.05 wide and 0.6 tall is tall on a 16:9 canvas.
        let p = led_positions(&c, Rect { x: 0.0, y: 0.0, w: 0.05, h: 0.6 });
        assert!((p[0].ly - 0.125).abs() < 1e-6 && (p[3].ly - 0.875).abs() < 1e-6);
        assert!((p[0].lx - 0.5).abs() < 1e-6);
    }

    #[test]
    fn matrix_and_second_zone_get_separate_bands() {
        let m = Matrix { height: 1, width: 2, map: vec![1, 0] };
        let c = controller(vec![zone(2, 0, Some(m)), zone(1, 2, None)]);
        let p = led_positions(&c, Rect { x: 0.5, y: 0.0, w: 0.5, h: 0.2 });
        // LED 1 sits in the first matrix column.
        assert!((p[1].lx - 0.25).abs() < 1e-6);
        assert!((p[1].x - 0.625).abs() < 1e-6);
        assert!(p[0].ly < 0.5 && p[2].ly > 0.5);
        // Inside its own zone the matrix is one row; the line has zy 0.5.
        assert_eq!((p[1].zx, p[1].zy), (0.25, 0.5));
        assert_eq!(p[2].zy, 0.5);
    }

    /// A keyboard with an underglow zone: the key grid still spans its own rows.
    #[test]
    fn key_rows_span_their_zone() {
        let m = Matrix { height: 2, width: 1, map: vec![0, 1] };
        let c = controller(vec![zone(2, 0, Some(m)), zone(3, 2, None)]);
        let p = led_positions(&c, Rect { x: 0.0, y: 0.0, w: 1.0, h: 0.3 });
        assert!(p[0].ly < 0.5 && p[1].ly < 0.5, "both key rows in the top band");
        assert!(p[0].zy < 0.5 && p[1].zy > 0.5, "but top and bottom of their own zone");
    }
}
