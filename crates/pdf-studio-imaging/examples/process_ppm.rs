//! Small portable CLI for reproducible scan-quality inspection without a
//! platform image codec. Input/output use the P6 PPM interchange format.
use pdf_studio_imaging::*;
use std::{error::Error, fs, path::Path, time::Instant};

fn read_ppm(path: &Path) -> Result<RgbaImage, Box<dyn Error>> {
    let bytes = fs::read(path)?;
    let mut position = 0;
    let mut token = || -> Result<String, Box<dyn Error>> {
        loop {
            while position < bytes.len() && bytes[position].is_ascii_whitespace() {
                position += 1;
            }
            if bytes.get(position) == Some(&b'#') {
                while position < bytes.len() && bytes[position] != b'\n' {
                    position += 1;
                }
            } else {
                break;
            }
        }
        let start = position;
        while position < bytes.len() && !bytes[position].is_ascii_whitespace() {
            position += 1;
        }
        Ok(std::str::from_utf8(&bytes[start..position])?.to_owned())
    };
    if token()? != "P6" {
        return Err("Expected binary P6 PPM".into());
    }
    let width = token()?.parse::<u32>()?;
    let height = token()?.parse::<u32>()?;
    if token()? != "255" {
        return Err("Expected 8-bit PPM".into());
    }
    if bytes.get(position) == Some(&b'\r') && bytes.get(position + 1) == Some(&b'\n') {
        position += 2;
    } else {
        position += 1;
    }
    let expected = width as u64 * height as u64 * 3;
    if expected != bytes.len().saturating_sub(position) as u64 {
        return Err("Invalid PPM pixel buffer".into());
    }
    let pixels = bytes[position..]
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    Ok(RgbaImage::new(width, height, pixels)?)
}
fn write_ppm(path: &str, image: &RgbaImage) -> Result<(), Box<dyn Error>> {
    let mut bytes = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
    for p in image.pixels().as_chunks::<4>().0 {
        bytes.extend_from_slice(&p[..3]);
    }
    fs::write(path, bytes)?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("Usage: process_ppm <input.ppm> <output-prefix>".into());
    }
    let image = read_ppm(Path::new(&args[1]))?;
    let start = Instant::now();
    let detection = detect_document(&image, &DetectionOptions::default())?;
    let quad = detection.quad.ok_or("No reliable document detected")?;
    let recipe = PipelineSettings {
        quad: Some(quad),
        adjustments: Adjustments {
            illumination: 0.9,
            sharpness: 0.35,
            contrast: 1.04,
            ..Default::default()
        },
        ..Default::default()
    };
    let color = process(&image, &recipe)?;
    let bw = sauvola(&color, SauvolaOptions::default())?;
    write_ppm(&format!("{}-color.ppm", args[2]), &color)?;
    write_ppm(&format!("{}-bw.ppm", args[2]), &bw)?;
    println!("{}", serde_json::to_string_pretty(&detection)?);
    println!(
        "Processed {} × {} image in {:?}",
        image.width(),
        image.height(),
        start.elapsed()
    );
    Ok(())
}
