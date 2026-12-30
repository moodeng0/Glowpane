//! The dark shapes in front of the light on each built-in scene's button. They're drawn on a sheet that is 100
//! wide and 60 tall, then stretched to fit.

use super::canvas::{Canvas, Color, Stroke, rect};

/// Draws the art for a scene, if it has any.
pub fn draw(c: &mut Canvas, scene: &str, width: f32, height: f32) {
    c.push_scale(width / 100.0, height / 60.0, (0.0, 0.0));
    match scene {
        "Sunset" => sunset(c),
        "Ocean" => ocean(c),
        "Neon" => neon(c),
        "Forest" => forest(c),
        "Galaxy" => galaxy(c),
        _ => {}
    }
    c.pop_move();
}

fn sunset(c: &mut Canvas) {
    c.oval((64.0, 32.0), 19.0, 19.0, Color::argb(0x40FFE9B0));
    c.oval((64.0, 32.0), 11.0, 11.0, Color::argb(0xFFFFEFC4));
    c.fill_rect(rect(0.0, 34.0, 100.0, 26.0), Color::argb(0xD8260C26));
    for (y, half) in [(37.0, 10.0), (41.0, 7.0), (45.0, 4.0)] {
        c.fill(rect(64.0 - half, y, half * 2.0, 1.5), 0.75, Color::argb(0xB8FFC98A));
    }
}

fn ocean(c: &mut Canvas) {
    shape(c, 0x70002A66, "M0,27 C12,20 22,20 34,27 S56,34 68,27 S90,20 100,26 V60 H0 Z");
    shape(c, 0xA0001C4D, "M0,38 C10,32 20,31 30,37 S52,45 64,38 S88,31 100,38 V60 H0 Z");
    shape(c, 0xD0000F30, "M0,48 C14,42 26,43 38,48 S62,54 74,48 S92,43 100,47 V60 H0 Z");
}

fn neon(c: &mut Canvas) {
    shape(c, 0x80180830, "M0,34 H10 V24 H22 V30 H34 V18 H44 V28 H58 V20 H70 V32 H80 V23 H92 V30 H100 V60 H0 Z");
    shape(c, 0xF00A0414, "M0,44 H8 V36 H20 V46 H28 V26 H33 V21 H35 V26 H40 V42 H52 V34 H64 V45 H74 V30 H86 V40 H100 V60 H0 Z");
    for (x, y) in [(11, 39), (15, 42), (30, 30), (36, 34), (30, 38), (55, 37), (60, 41), (77, 34), (82, 38), (77, 42), (94, 44)] {
        c.fill_rect(rect(x as f32, y as f32, 2.0, 2.0), Color::hex(if (x + y) % 2 == 0 { 0xFF6FD8 } else { 0x6FF2FF }));
    }
}

fn forest(c: &mut Canvas) {
    shape(c, 0x80021F10, "M0,40 L14,26 L26,36 L42,20 L60,37 L76,24 L100,40 V60 H0 Z");
    for (x, tall) in [(6.0, 26.0), (19.0, 20.0), (32.0, 30.0), (47.0, 22.0), (62.0, 28.0), (76.0, 21.0), (91.0, 30.0)] {
        for part in 0..3 {
            let part = part as f32;
            let (top, half) = (56.0 - tall + part * tall * 0.24, 3.5 + part * 1.7);
            let tree = c.tools.path(|pen| {
                pen.move_to(x, top);
                pen.line_to(x + half, top + tall * 0.42);
                pen.line_to(x - half, top + tall * 0.42);
                pen.close();
            });
            if let Ok(tree) = tree {
                c.fill_shape(&tree, Color::argb(0xF0020F08));
            }
        }
    }
    c.fill_rect(rect(0.0, 54.0, 100.0, 6.0), Color::argb(0xF0020F08));
}

fn galaxy(c: &mut Canvas) {
    for (x, y) in [(9.0, 9.0), (22.0, 21.0), (35.0, 7.0), (48.0, 17.0), (91.0, 9.0), (87.0, 38.0), (14.0, 34.0), (41.0, 33.0)] {
        c.oval((x, y), 0.9, 0.9, Color::argb(0xD0FFFFFF));
    }
    c.push_turn(-18.0, (66.0, 26.0));
    c.oval((66.0, 26.0), 12.0, 12.0, Color::hex(0x1A0B33));
    c.oval((63.0, 22.5), 6.0, 5.0, Color::argb(0x50FFFFFF));
    if let Ok(ring) = c.tools.shape("M54.5,23 C44,27 48,32 66,31 S88,24 77.5,21") {
        c.stroke_shape(&ring, Color::argb(0xE8E3C8FF), 2.0, Stroke::Plain);
    }
    c.pop_move();
}

fn shape(c: &Canvas, color: u32, drawing: &str) {
    if let Ok(shape) = c.tools.shape(drawing) {
        c.fill_shape(&shape, Color::argb(color));
    }
}
