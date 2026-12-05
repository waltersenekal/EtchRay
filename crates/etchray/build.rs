//! Embeds the EtchRay icon and embeds it in the Windows executable.
//!
//! The artwork lives in `assets/brand/etchray.svg` and is rasterised here, at build time, with
//! `resvg` — so there is no Inkscape/ImageMagick step and no committed PNGs to keep in sync.
//! This script writes into OUT_DIR: `etchray.ico` (all sizes), `icon-256.rgba` (window icon) and
//! one `icon-<size>.png` per size in `DESKTOP_SIZES`, which the Linux desktop installer in
//! src/desktop.rs embeds and writes into the icon theme (the 256 px one doubles as the preview
//! image).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use image::ImageEncoder;
use resvg::{tiny_skia, usvg};

const ICO_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// Icon sizes for the Linux icon theme, in pixels. src/desktop.rs embeds one PNG per entry, so
/// this list and its `ICONS` have to agree: a missing PNG there fails that file's build.
const DESKTOP_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// Straight (non-premultiplied) RGBA of the artwork at `size` × `size` pixels.
///
/// The SVG is width-fitted and then centred vertically on a transparent square, which is how the
/// old Inkscape renderer scaled it (the artwork is 720 × 695, so a square icon needs padding).
fn icon_rgba(tree: &usvg::Tree, size: u32) -> Vec<u8> {
    let view = tree.size();
    let scale = size as f32 / view.width();
    let height = view.height() * scale;
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("icon pixmap");
    let transform =
        tiny_skia::Transform::from_translate(0.0, (size as f32 - height) / 2.0).pre_scale(scale, scale);
    resvg::render(tree, transform, &mut pixmap.as_mut());

    // tiny-skia works in premultiplied alpha; PNG and the egui window icon want straight alpha.
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for px in pixmap.data().chunks_exact(4) {
        let a = px[3] as u32;
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            rgba.extend_from_slice(&[
                (px[0] as u32 * 255 / a) as u8,
                (px[1] as u32 * 255 / a) as u8,
                (px[2] as u32 * 255 / a) as u8,
                a as u8,
            ]);
        }
    }
    rgba
}

/// PNG bytes for an RGBA buffer, for the .ico frames and the desktop icons.
fn png(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(rgba, size, size, image::ExtendedColorType::Rgba8)
        .expect("encode icon png");
    out
}

/// The branch, commit and remote of the source this binary is built from. They feed the About
/// window, so a build says exactly which repository and revision it came from.
fn build_identity() {
    println!("cargo:rerun-if-env-changed=ETCHRAY_BUILD_BRANCH");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let git = |args: &[&str]| -> Option<String> {
        let output = Command::new("git").arg("-C").arg(&root).args(args).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (!text.is_empty()).then_some(text)
    };
    let branch = std::env::var("ETCHRAY_BUILD_BRANCH")
        .ok()
        .filter(|branch| !branch.trim().is_empty())
        .or_else(|| git(&["rev-parse", "--abbrev-ref", "HEAD"]))
        .unwrap_or_else(|| "unknown".into());
    let mut commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    if git(&["status", "--porcelain"]).is_some_and(|changes| !changes.is_empty()) {
        commit.push_str("+dirty");
    }
    let origin = git(&["config", "--get", "remote.origin.url"]).unwrap_or_else(|| "unknown".into());
    let official = matches!(
        origin.trim_end_matches(".git"),
        "https://github.com/waltersenekal/EtchRay" | "git@github.com:waltersenekal/EtchRay"
    );
    println!("cargo:rustc-env=ETCHRAY_GIT_BRANCH={branch}");
    println!("cargo:rustc-env=ETCHRAY_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=ETCHRAY_GIT_ORIGIN={origin}");
    println!("cargo:rustc-env=ETCHRAY_UNOFFICIAL={}", u8::from(!official));
    // Refresh the identity when the checked-out branch or commit changes. Changes elsewhere in
    // the tree set "+dirty" through the next normal rebuild.
    let head = root.join(".git/HEAD");
    if head.exists() {
        println!("cargo:rerun-if-changed={}", head.display());
    }
    let reference = root.join(".git/refs/heads").join(&branch);
    if reference.exists() {
        println!("cargo:rerun-if-changed={}", reference.display());
    }
    let packed = root.join(".git/packed-refs");
    if packed.exists() {
        println!("cargo:rerun-if-changed={}", packed.display());
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/brand/etchray.svg");
    build_identity();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let svg_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand/etchray.svg");
    let svg = std::fs::read(&svg_path).unwrap_or_else(|e| panic!("cannot read {}: {e}", svg_path.display()));
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())
        .unwrap_or_else(|e| panic!("cannot parse {}: {e}", svg_path.display()));

    // Render each size once: the .ico sizes and the desktop sizes overlap.
    let mut rendered: BTreeMap<u32, (Vec<u8>, Vec<u8>)> = BTreeMap::new();
    for size in ICO_SIZES.iter().chain(DESKTOP_SIZES.iter()) {
        if rendered.contains_key(size) {
            continue;
        }
        let rgba = icon_rgba(&tree, *size);
        let encoded = png(&rgba, *size);
        rendered.insert(*size, (rgba, encoded));
    }

    let mut frames = Vec::new();
    for size in ICO_SIZES {
        let (_, encoded) = &rendered[&size];
        frames.push(
            image::codecs::ico::IcoFrame::with_encoded(encoded.clone(), size, size, image::ExtendedColorType::Rgba8)
                .expect("icon frame"),
        );
    }
    let ico_path = out.join("etchray.ico");
    let file = std::fs::File::create(&ico_path).expect("create icon");
    image::codecs::ico::IcoEncoder::new(file).encode_images(&frames).expect("write icon");

    for size in DESKTOP_SIZES {
        std::fs::write(out.join(format!("icon-{size}.png")), &rendered[&size].1).expect("write icon png");
    }

    // Straight (non-premultiplied) RGBA for the window icon.
    std::fs::write(out.join("icon-256.rgba"), &rendered[&256].0).expect("write rgba");

    // The camera uses Windows Media Foundation, which "N" editions of Windows don't have. Load it
    // only when the camera is used, so EtchRay still starts there (the camera says it's missing).
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for dll in ["mf.dll", "mfplat.dll", "mfreadwrite.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        // An 8 MB main-thread stack (Windows' default is 1 MB). Running out of stack ends a
        // program instantly with no message, so leave plenty of room.
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().unwrap());
        res.set("FileDescription", "EtchRay laser software");
        res.set("ProductName", "EtchRay");
        if let Err(e) = res.compile() {
            // Not fatal: the app still builds, just without the Explorer icon.
            println!("cargo:warning=could not embed the icon: {e}");
        }
    }
}
