use std::{fs, path::Path};

fn main() {
    // Tauri's context generator expects the default icon path even when no
    // platform bundle icon is configured. Keep a tiny valid placeholder so
    // source checkouts can compile before final artwork is added.
    let icon_dir = Path::new("icons");
    fs::create_dir_all(icon_dir).expect("failed to create Tauri icon directory");
    let icon_path = icon_dir.join("icon.png");
    if !icon_path.exists() {
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
            0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
            0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
            0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41,
            0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x02, 0x00,
            0x00, 0x05, 0x00, 0x01, 0xa5, 0xf6, 0x45, 0x40,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
            0xae, 0x42, 0x60, 0x82,
        ];
        fs::write(&icon_path, PNG).expect("failed to write placeholder Tauri icon");
    }

    // Windows resource compilation requires an ICO even when bundle icons
    // are disabled. A one-entry ICO can embed the same tiny PNG payload.
    let ico_path = icon_dir.join("icon.ico");
    if !ico_path.exists() {
        const ICO_HEADER: [u8; 6] = [0, 0, 1, 0, 1, 0];
        let mut ico = Vec::with_capacity(22 + PNG.len());
        ico.extend_from_slice(&ICO_HEADER);
        ico.extend_from_slice(&[
            1, 1, 0, 0, // 1x1 image
            1, 0,       // one color plane
            32, 0,      // 32 bits per pixel
        ]);
        ico.extend_from_slice(&(PNG.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22_u32.to_le_bytes());
        ico.extend_from_slice(PNG);
        fs::write(&ico_path, ico).expect("failed to write placeholder Windows icon");
    }

    tauri_build::build()
}
