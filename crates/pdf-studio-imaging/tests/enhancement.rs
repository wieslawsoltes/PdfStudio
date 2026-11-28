use pdf_studio_imaging::{
    Adjustments, FilterMode, RgbaImage, ScanOptions, adjust, analyze_scan, balance_paper,
    local_contrast,
};

#[test]
fn paper_balance_removes_cast_preserves_alpha_and_original() {
    let mut pixels = vec![240, 210, 170, 255].repeat(64 * 64);
    pixels[..4].copy_from_slice(&[25, 80, 200, 0]);
    let image = RgbaImage::new(64, 64, pixels.clone()).unwrap();
    let output = balance_paper(&image, 1.0).unwrap();
    let white = &output.pixels()[4..7];
    assert!(white.iter().max().unwrap() - white.iter().min().unwrap() <= 2);
    assert_eq!(&output.pixels()[..4], &pixels[..4]);
    assert_eq!(image.pixels(), pixels);
    assert!(balance_paper(&image, f32::NAN).is_err());
}

#[test]
fn clahe_is_neutral_on_flat_paper_and_bounded_on_tiny_images() {
    for (w, h) in [(1, 1), (1, 80), (90, 1), (127, 93)] {
        let image = RgbaImage::solid(w, h, [173, 173, 173, 255]).unwrap();
        assert_eq!(
            local_contrast(&image, 1.0).unwrap().pixels(),
            image.pixels()
        );
    }
    let image = RgbaImage::solid(8, 8, [100, 120, 150, 75]).unwrap();
    assert_eq!(local_contrast(&image, 0.0).unwrap(), image);
    assert!(local_contrast(&image, -0.1).is_err());
    assert!(local_contrast(&image, 1.1).is_err());
}

#[test]
fn clahe_improves_faint_gray_marks_without_changing_alpha() {
    let mut pixels = Vec::new();
    for y in 0..192 {
        for x in 0..192 {
            let value = if (x / 6 + y / 6) % 2 == 0 { 150 } else { 170 };
            pixels.extend_from_slice(&[value, value, value, 255]);
        }
    }
    let image = RgbaImage::new(192, 192, pixels).unwrap();
    let enhanced = local_contrast(&image, 0.8).unwrap();
    let mut dark = 0.0;
    let mut light = 0.0;
    for (before, after) in image
        .pixels()
        .chunks_exact(4)
        .zip(enhanced.pixels().chunks_exact(4))
    {
        assert_eq!(after[0], after[1]);
        assert_eq!(after[1], after[2]);
        assert_eq!(after[3], 255);
        if before[0] == 150 {
            dark += after[0] as f64;
        } else {
            light += after[0] as f64;
        }
    }
    assert!((light - dark) / (192.0 * 192.0 / 2.0) > 20.0);
}

#[test]
fn scan_analysis_measures_shadows_and_selects_safe_recipe() {
    let mut pixels = Vec::new();
    for y in 0..320 {
        for x in 0..240 {
            let light = 115 + x * 110 / 239;
            let value = if y % 32 >= 18 && y % 32 <= 22 && x > 20 && x < 200 {
                35
            } else {
                light as u8
            };
            pixels.extend_from_slice(&[
                value,
                value.saturating_sub(6),
                value.saturating_sub(13),
                255,
            ]);
        }
    }
    let image = RgbaImage::new(240, 320, pixels).unwrap();
    let result = analyze_scan(
        &image,
        &ScanOptions {
            detect_page: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.paper_like);
    assert!(result.quality.shadow_range > 0.22);
    assert!(result.recommended.illumination > 0.5);
    assert!(result.recommended.white_balance > 0.0);
    result.recommended.validate().unwrap();
    let output = adjust(&image, &result.recommended, FilterMode::Color).unwrap();
    let after = analyze_scan(
        &output,
        &ScanOptions {
            detect_page: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(after.quality.shadow_range < result.quality.shadow_range);
}

#[test]
fn scan_analysis_keeps_blank_and_colored_pages_conservative() {
    let blank = RgbaImage::solid(140, 180, [230; 4]).unwrap();
    let result = analyze_scan(&blank, &ScanOptions::default()).unwrap();
    assert!(result.detection.quad.is_none());
    assert_eq!(result.recommended, Adjustments::default());
    let colored = RgbaImage::solid(150, 190, [45, 100, 210, 255]).unwrap();
    let result = analyze_scan(&colored, &ScanOptions::default()).unwrap();
    assert!(!result.paper_like);
    assert_eq!(result.recommended.illumination, 0.0);
    assert_eq!(result.recommended.white_balance, 0.0);
    for pixel in [
        RgbaImage::solid(1, 1, [0; 4]).unwrap(),
        RgbaImage::solid(1, 3, [255; 4]).unwrap(),
    ] {
        let result = analyze_scan(&pixel, &ScanOptions::default()).unwrap();
        assert!(result.quality.edge_energy.is_finite());
        assert!(result.quality.paper_brightness.is_finite());
    }
    assert!(
        analyze_scan(
            &blank,
            &ScanOptions {
                aspect_ratio: Some(f64::NAN),
                ..Default::default()
            }
        )
        .is_err()
    );
}
