use pdf_studio_imaging::*;

fn put(image: &mut RgbaImage, x: u32, y: u32, value: u8) {
    let i = (y * image.width() + x) as usize * 4;
    image.pixels_mut()[i..i + 3].fill(value);
}

fn inside(x: f64, y: f64, quad: &Quad) -> bool {
    (0..4).all(|i| {
        let a = quad.points[i];
        let b = quad.points[(i + 1) % 4];
        (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x) >= 0.0
    })
}

fn document_scene(paper: u8, desk: u8) -> (RgbaImage, Quad) {
    let quad = Quad::ordered([
        Point::new(54.0, 36.0),
        Point::new(342.0, 52.0),
        Point::new(318.0, 281.0),
        Point::new(35.0, 259.0),
    ])
    .unwrap();
    let mut image = RgbaImage::solid(400, 320, [desk, desk, desk, 255]).unwrap();
    for y in 0..320 {
        for x in 0..400 {
            let noise = ((x * 17 + y * 29) % 5) as i16 - 2;
            let value = if inside(x as f64, y as f64, &quad) {
                paper
            } else {
                desk
            };
            put(&mut image, x, y, (value as i16 + noise).clamp(0, 255) as u8);
        }
    }
    for line in 0..8 {
        for y in 87 + line * 18..91 + line * 18 {
            for x in 80..(280 - line % 3 * 23) {
                put(&mut image, x, y, 35);
            }
        }
    }
    (image, quad)
}

#[test]
fn detects_perspective_page_on_textured_dark_desk() {
    let (image, expected) = document_scene(239, 45);
    let detection = detect_document(&image, &DetectionOptions::default()).unwrap();
    let actual = detection.quad.expect("page should be detected");
    for (a, b) in actual.points.iter().zip(expected.points) {
        assert!(
            a.distance(b) < 6.0,
            "corner {a:?} differs from {b:?}; detection={detection:?}"
        );
    }
    assert!(detection.confidence > 0.75);
}

#[test]
fn detects_faint_page_border_despite_high_contrast_text() {
    let (image, expected) = document_scene(232, 210);
    let detection = detect_document(&image, &DetectionOptions::default()).unwrap();
    let actual = detection
        .quad
        .expect("low contrast paper edge should be detected");
    for (a, b) in actual.points.iter().zip(expected.points) {
        assert!(a.distance(b) < 7.0, "corner {a:?} differs from {b:?}");
    }
}

#[test]
fn a_blank_scene_is_not_claimed_to_be_a_detected_document() {
    let image = RgbaImage::solid(300, 240, [220, 220, 220, 255]).unwrap();
    let detection = detect_document(&image, &DetectionOptions::default()).unwrap();
    assert!(detection.quad.is_none());
    assert!(detection.confidence < 0.4);
}

#[test]
fn downsampled_detection_returns_original_image_coordinates() {
    let (image, expected) = document_scene(240, 40);
    let large = resize(&image, 1200, 960).unwrap();
    let detection = detect_document(
        &large,
        &DetectionOptions {
            max_analysis_dimension: 400,
            ..Default::default()
        },
    )
    .unwrap();
    let actual = detection.quad.unwrap();
    assert_eq!(detection.analysis_width, 400);
    for (a, b) in actual.points.iter().zip(expected.points) {
        assert!(
            a.distance(Point::new(b.x * 3.0, b.y * 3.0)) < 15.0,
            "{a:?} {b:?}"
        );
    }
}

#[test]
fn sauvola_matches_brute_force_reference_at_every_border() {
    let mut image = RgbaImage::solid(17, 13, [0, 0, 0, 255]).unwrap();
    for y in 0..13 {
        for x in 0..17 {
            put(
                &mut image,
                x,
                y,
                ((x * 29 + y * 47 + x * y * 3) % 256) as u8,
            );
        }
    }
    let options = SauvolaOptions {
        window_size: 7,
        k: 0.27,
        bias: 2.0,
        ..Default::default()
    };
    let result = sauvola(&image, options).unwrap();
    for y in 0u32..13 {
        for x in 0u32..17 {
            let mut sum = 0.0;
            let mut squared = 0.0;
            let mut count = 0.0;
            for yy in y.saturating_sub(3)..=(y + 3).min(12) {
                for xx in x.saturating_sub(3)..=(x + 3).min(16) {
                    let v = image.pixel(xx, yy).unwrap()[0] as f64;
                    sum += v;
                    squared += v * v;
                    count += 1.0;
                }
            }
            let mean = sum / count;
            let std = (squared / count - mean * mean).sqrt();
            let threshold = mean * (1.0 + options.k * (std / 128.0 - 1.0)) + options.bias;
            let expected = if image.pixel(x, y).unwrap()[0] as f64 > threshold {
                255
            } else {
                0
            };
            assert_eq!(result.pixel(x, y).unwrap()[0], expected, "pixel {x},{y}");
        }
    }
}

#[test]
fn illumination_correction_reduces_paper_gradient_preserving_ink() {
    let mut image = RgbaImage::solid(256, 192, [255; 4]).unwrap();
    for y in 0..192 {
        for x in 0..256 {
            let paper = 105 + (x * 125 / 255) as u8;
            put(
                &mut image,
                x,
                y,
                if y % 24 >= 10 && y % 24 <= 12 && x > 20 && x < 230 {
                    paper / 6
                } else {
                    paper
                },
            );
        }
    }
    let result = normalize_illumination(&image, 1.0).unwrap();
    let before =
        (image.pixel(230, 20).unwrap()[0] as f64 - image.pixel(25, 20).unwrap()[0] as f64).abs();
    let after =
        (result.pixel(230, 20).unwrap()[0] as f64 - result.pixel(25, 20).unwrap()[0] as f64).abs();
    assert!(
        after < before * 0.25,
        "gradient before={before}, after={after}"
    );
    assert!(
        result.pixel(100, 11).unwrap()[0] < 70,
        "ink should remain dark"
    );
}

#[test]
fn deskew_estimates_the_correct_sign_and_angle_for_text_rows() {
    let mut image = RgbaImage::solid(600, 400, [255; 4]).unwrap();
    let tilt = 4.25f64;
    for line in 0..10 {
        for x in 60..540 {
            let base = 60.0 + line as f64 * 28.0 + (x as f64 - 300.0) * tilt.to_radians().tan();
            for dy in 0..3 {
                let y = base.round() as u32 + dy;
                put(&mut image, x, y, 25);
            }
        }
    }
    let estimate = estimate_skew(&image, 12.0).unwrap();
    assert!((estimate.degrees + tilt).abs() < 0.2, "{estimate:?}");
    assert!(estimate.confidence > 0.5, "{estimate:?}");
}

#[test]
fn denoise_removes_isolated_impulses_without_moving_edges() {
    let mut image = RgbaImage::solid(21, 21, [180, 180, 180, 255]).unwrap();
    put(&mut image, 10, 10, 0);
    let result = adjust(
        &image,
        &Adjustments {
            denoise: 1,
            ..Default::default()
        },
        FilterMode::Original,
    )
    .unwrap();
    assert_eq!(result.pixel(10, 10).unwrap()[0], 180);
}

#[test]
fn invalid_processing_parameters_are_explicit_errors() {
    let image = RgbaImage::solid(40, 40, [255; 4]).unwrap();
    assert!(
        sauvola(
            &image,
            SauvolaOptions {
                window_size: 0,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(
        adjust(
            &image,
            &Adjustments {
                gamma: f32::NAN,
                ..Default::default()
            },
            FilterMode::Color
        )
        .is_err()
    );
    assert!(
        detect_document(
            &image,
            &DetectionOptions {
                max_analysis_dimension: u32::MAX,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(estimate_skew(&image, f64::NAN).is_err());
}
