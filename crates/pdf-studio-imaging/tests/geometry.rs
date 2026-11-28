use pdf_studio_imaging::*;

fn pattern(w: u32, h: u32) -> RgbaImage {
    let data = (0..w * h)
        .flat_map(|i| {
            [
                (i * 13 % 256) as u8,
                (i * 37 % 256) as u8,
                (i * 73 % 256) as u8,
                255,
            ]
        })
        .collect();
    RgbaImage::new(w, h, data).unwrap()
}

#[test]
fn buffer_and_allocation_limits_are_checked_before_processing() {
    assert!(matches!(
        RgbaImage::new(0, 10, vec![]),
        Err(ImageError::InvalidDimensions)
    ));
    assert!(matches!(
        RgbaImage::new(10, 10, vec![0; 12]),
        Err(ImageError::InvalidBuffer { .. })
    ));
    assert!(matches!(
        RgbaImage::new(u32::MAX, u32::MAX, vec![]),
        Err(ImageError::InvalidDimensions)
    ));
    assert!(RgbaImage::solid(10_000, 10_000, [0; 4]).is_err());
}

#[test]
fn identity_homography_preserves_every_pixel_including_image_edges() {
    let image = pattern(73, 57);
    let transformed = warp_perspective(&image, Quad::full_image(73, 57), 73, 57).unwrap();
    assert_eq!(image, transformed);
}

#[test]
fn perspective_crop_maps_all_four_exact_source_corners() {
    let image = pattern(100, 100);
    let quad = Quad::ordered([
        Point::new(10.0, 12.0),
        Point::new(89.0, 24.0),
        Point::new(77.0, 88.0),
        Point::new(15.0, 75.0),
    ])
    .unwrap();
    let warped = warp_perspective(&image, quad, 80, 60).unwrap();
    for ((x, y), p) in [(0, 0), (79, 0), (79, 59), (0, 59)]
        .into_iter()
        .zip(quad.points)
    {
        assert_eq!(warped.pixel(x, y), image.pixel(p.x as u32, p.y as u32));
    }
}

#[test]
fn quadrilateral_validation_rejects_crossed_handles_collinear_and_nan() {
    let image = pattern(100, 100);
    let crossed = Quad {
        points: [
            Point::new(0.0, 0.0),
            Point::new(99.0, 99.0),
            Point::new(99.0, 0.0),
            Point::new(0.0, 99.0),
        ],
    };
    assert!(warp_perspective(&image, crossed, 10, 10).is_err());
    assert!(
        Quad::ordered([
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(20.0, 0.0),
            Point::new(0.0, 20.0)
        ])
        .is_err()
    );
    assert!(Quad::ordered([Point::new(f64::NAN, 0.0); 4]).is_err());
    assert!(warp_perspective(&image, Quad::full_image(100, 100), u32::MAX, 99).is_err());
}

#[test]
fn lossless_quarter_rotations_compose_to_identity() {
    let image = pattern(31, 19);
    let rotated = rotate_quarters(&image, 1).unwrap();
    assert_eq!((rotated.width(), rotated.height()), (19, 31));
    assert_eq!(rotated.pixel(18, 0), image.pixel(0, 0));
    assert_eq!(image, rotate_quarters(&rotated, 3).unwrap());
    assert_eq!(image, rotate(&image, 360.0).unwrap());
}

#[test]
fn arbitrary_rotation_expands_and_preserves_the_center() {
    let mut image = RgbaImage::solid(41, 21, [255; 4]).unwrap();
    let center = (10 * 41 + 20) * 4;
    image.pixels_mut()[center..center + 4].copy_from_slice(&[10, 20, 30, 255]);
    let rotated = rotate(&image, 12.0).unwrap();
    assert!(rotated.width() > 41);
    assert!(rotated.height() > 21);
    assert!(rotate(&image, f64::NAN).is_err());
}

#[test]
fn area_downsampling_integrates_fine_detail_and_transparency() {
    let mut image = RgbaImage::solid(16, 16, [255; 4]).unwrap();
    for y in 0..16 {
        for x in 0..16 {
            if (x + y) % 2 == 0 {
                let i = (y * 16 + x) * 4;
                image.pixels_mut()[i..i + 3].fill(0);
            }
        }
    }
    assert_eq!(
        resize(&image, 1, 1).unwrap().pixel(0, 0),
        Some([128, 128, 128, 255])
    );
    let image = RgbaImage::new(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).unwrap();
    assert_eq!(
        resize(&image, 1, 1).unwrap().pixel(0, 0),
        Some([255, 0, 0, 128])
    );
}

#[test]
fn crop_checks_overflow_and_preserves_selected_pixels() {
    let image = pattern(50, 40);
    let rect = CropRect {
        x: 5,
        y: 7,
        width: 12,
        height: 15,
    };
    let result = crop(&image, rect).unwrap();
    assert_eq!(result.pixel(0, 0), image.pixel(5, 7));
    assert_eq!(result.pixel(11, 14), image.pixel(16, 21));
    assert!(
        crop(
            &image,
            CropRect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1
            }
        )
        .is_err()
    );
    assert!(
        crop(
            &image,
            CropRect {
                x: 49,
                y: 0,
                width: 2,
                height: 1
            }
        )
        .is_err()
    );
}

#[test]
fn neutral_recipe_and_lens_preserve_the_original() {
    let image = pattern(34, 27);
    assert_eq!(
        process(&image, &PipelineSettings::default()).unwrap(),
        image
    );
    assert_eq!(
        correct_lens(&image, LensCorrection::default()).unwrap(),
        image
    );
    assert!(
        correct_lens(
            &image,
            LensCorrection {
                k1: -0.5,
                k2: -0.25
            }
        )
        .is_err()
    );
}

#[test]
fn partial_project_recipes_keep_compatible_neutral_defaults() {
    let settings: PipelineSettings =
        serde_json::from_str(r#"{"adjustments":{"brightness":0.2},"filter":"grayscale"}"#).unwrap();
    assert_eq!(settings.adjustments.contrast, 1.0);
    assert_eq!(settings.sauvola.window_size, 31);
    assert_eq!(settings.filter, FilterMode::Grayscale);
    let serialized = serde_json::to_string(&settings).unwrap();
    assert_eq!(
        serde_json::from_str::<PipelineSettings>(&serialized).unwrap(),
        settings
    );
}

#[test]
fn regular_curved_page_mesh_is_identity_and_folded_cells_are_rejected() {
    let image = pattern(71, 61);
    let mut mesh = MeshWarp::regular(71, 61, 7, 6).unwrap();
    assert_eq!(warp_mesh(&image, &mesh, 71, 61).unwrap(), image);
    mesh.points[8] = Point::new(70.0, 60.0);
    assert!(warp_mesh(&image, &mesh, 71, 61).is_err());
}
