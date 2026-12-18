use std::{fs, fs::File, path::Path};

fn main() {
    let icon_dir = Path::new("icons");
    fs::create_dir_all(icon_dir).expect("failed to create Tauri icon directory");

    let png_path = icon_dir.join("icon.png");
    let file = File::create(&png_path).expect("failed to create PNG icon");
    let mut encoder = png::Encoder::new(file, 256, 256);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("failed to write PNG header");

    // Temporary wxflow mark: dark blue rounded-square field and a white
    // conversation glyph. Replace with the final product artwork later.
    let mut pixels = vec![0_u8; 256 * 256 * 4];
    for y in 0..256_i32 {
        for x in 0..256_i32 {
            let dx = x - 128;
            let dy = y - 128;
            let in_round = dx.abs() <= 104 && dy.abs() <= 104
                && (dx.abs() <= 80 || dy.abs() <= 80
                    || (dx.abs() - 80).pow(2) + (dy.abs() - 80).pow(2) <= 24_i32.pow(2));
            let i = ((y as usize) * 256 + x as usize) * 4;
            if in_round {
                pixels[i..i + 4].copy_from_slice(&[27, 76, 125, 255]);
            }
            // White speech bubble body.
            if (52..=194).contains(&x) && (65..=166).contains(&y)
                && (x > 66 && x < 180 || y > 78 && y < 153)
            {
                pixels[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
            // Blue conversation lines inside the bubble.
            if (91..=154).contains(&x) && ((y >= 98 && y <= 105) || (y >= 119 && y <= 126)) {
                pixels[i..i + 4].copy_from_slice(&[27, 76, 125, 255]);
            }
        }
    }
    writer.write_image_data(&pixels).expect("failed to encode PNG icon");
    drop(writer);

    let png = fs::read(&png_path).expect("failed to read generated PNG icon");
    let mut ico = Vec::with_capacity(22 + png.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]);
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22_u32.to_le_bytes());
    ico.extend_from_slice(&png);
    fs::write(icon_dir.join("icon.ico"), ico).expect("failed to write Windows ICO icon");

    tauri_build::build()
}
