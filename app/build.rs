// Turns assets/icon.jpg into the program's icon:
//  - icon.ico  : built into the .exe (what File Explorer, the desktop and shortcuts show)
//  - icon.rgba : 256x256 pixels for the window / taskbar icon
//  - icon.png  : 180x180 for the iPhone page ("Add to Home Screen" icon)
use std::path::PathBuf;

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat};

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.jpg");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let img = image::open("assets/icon.jpg").expect("assets/icon.jpg is missing or unreadable");
    // centre square crop
    let (w, h) = img.dimensions();
    let side = w.min(h);
    let square = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);

    // window / taskbar icon
    let big = square.resize_exact(256, 256, FilterType::Lanczos3).to_rgba8();
    std::fs::write(out.join("icon.rgba"), big.as_raw()).unwrap();

    // phone page icon
    square
        .resize_exact(180, 180, FilterType::Lanczos3)
        .to_rgb8()
        .save_with_format(out.join("icon.png"), ImageFormat::Png)
        .unwrap();

    // multi-size .ico for the .exe
    let frames: Vec<image::codecs::ico::IcoFrame> = [16u32, 24, 32, 48, 64, 128, 256]
        .iter()
        .map(|&s| {
            let px = DynamicImage::ImageRgba8(square.resize_exact(s, s, FilterType::Lanczos3).to_rgba8());
            image::codecs::ico::IcoFrame::as_png(px.as_bytes(), s, s, image::ExtendedColorType::Rgba8).unwrap()
        })
        .collect();
    let ico_path = out.join("icon.ico");
    let file = std::fs::File::create(&ico_path).unwrap();
    image::codecs::ico::IcoEncoder::new(file).encode_images(&frames).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let rc = out.join("icon.rc");
        let ico = ico_path.display().to_string().replace('\\', "/");
        std::fs::write(&rc, format!("1 ICON \"{ico}\"\n")).unwrap();
        embed_resource::compile(&rc, embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
