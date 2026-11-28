# Document scanning and image processing

`pdf-studio-imaging` is the platform-neutral Rust engine used by the browser
worker. It accepts validated, straight-alpha RGBA8 images. Decoding, camera
capture, image orientation metadata, persistence, and PDF construction belong
to the host application. The processing engine has one runtime dependency:
Serde for portable, versionable settings. It uses no network services, native
OpenCV runtime, filesystem access, or model downloads.

## Research and implementation choices

The implementation follows established geometry and document-processing
principles, with original Rust implementations where a native dependency would
make browser deployment heavier. It does not claim to implement a proprietary
scanner SDK or every feature of OpenCV.

| Problem | Selected approach | Source and reasoning |
| --- | --- | --- |
| Page boundary | Multi-cue edge hysteresis and luminance segmentation, connected components, convex hulls, four-corner simplification, edge-support scoring | OpenCV's [contour workflow](https://docs.opencv.org/4.x/df/d0d/tutorial_find_contours.html) and [shape analysis reference](https://docs.opencv.org/4.x/d3/dc0/group__imgproc__shape.html) establish the contour/approximation approach. Combining independent cues helps with soft edges and intersecting text. |
| Perspective | Normalized, destination-to-source homography solved with partial pivoting; alpha-correct bilinear sampling | OpenCV's [geometric transformations reference](https://docs.opencv.org/4.11.0/dd/d52/tutorial_js_geometric_transformations.html) describes the four-point projective mapping and inverse sampling. Normalization improves numerical conditioning. |
| Image reduction | Exact box-area integration | The same OpenCV documentation recommends area interpolation for reductions. This prevents aliasing of small text and checkerboard detail that nearest-neighbor previews would introduce. |
| Black-and-white documents | Sauvola local threshold with sliding first and second moments | [Scikit-image's primary implementation documentation](https://scikit-image.org/docs/stable/api/skimage.filters.html#skimage.filters.threshold_sauvola) gives the formula and parameter meaning, citing Sauvola and Pietikainen, *Adaptive document image binarization*, 2000. |
| Uneven lighting | Upper-percentile paper background estimation on local blocks; smoothed, bounded multiplicative gains | [Jung et al., *Removing Shadows from Images of Documents*, ACCV 2016](https://web.ece.ucsb.edu/~psen/Papers/ACCV16_RemovingShadows.pdf) motivates estimating paper/background appearance locally and matching a global reference. Our lightweight percentile-grid implementation is inspired by the physical assumption, not a reproduction of their complete algorithm. |
| Sharpening and noise | Edge-preserving 3x3 median passes; Gaussian unsharp mask with a small noise deadband | [Scikit-image's filter reference](https://scikit-image.org/docs/stable/api/skimage.filters.html#skimage.filters.unsharp_mask) describes the original-plus-high-frequency-residual construction. |
| Faint local detail | Bounded luminance CLAHE with clipped tile histograms and bilinear lookup interpolation | OpenCV's [CLAHE reference](https://docs.opencv.org/4.13.0/d6/db6/classcv_1_1CLAHE.html) documents clip limits and tile-grid equalization. This implementation preserves constant tiles and alpha and blends bounded luminance gains; it does not claim bitwise OpenCV equivalence. |
| Paper color cast | Bright, low-chroma paper samples; median channel estimates and bounded channel gains | An original robust neutral-paper estimator. Its assumption is explicit: colored artwork is not a known white reference. The automatic recipe separates paper-like from strongly colored content. |
| Lens and non-planar pages | Manual radial Brown coefficients and a validated piecewise-bilinear inverse mesh | The mesh is an explicit source-grid correction primitive. It does not infer a 3D book surface automatically. |

Heavy learning approaches can improve particular cases but need suitable
training data and a model-specific runtime and license. For example,
[BEDSR-Net (CVPR 2020)](https://openaccess.thecvf.com/content_CVPR_2020/html/Lin_BEDSR-Net_A_Deep_Shadow_Removal_Network_From_a_Single_Document_CVPR_2020_paper.html)
estimates document background and attention for shadow removal, and
[Zhang et al. (CVPR 2023)](https://openaccess.thecvf.com/content/CVPR2023/html/Zhang_Document_Image_Shadow_Removal_Guided_by_Color-Aware_Background_CVPR_2023_paper.html)
addresses colored backgrounds. Those networks are research references, not
bundled or silently downloaded features. The current local algorithm remains
deterministic, inspectable, and useful offline.

## Non-destructive processing recipe

`PipelineSettings` is serializable. Missing fields take neutral defaults, and
the original image remains unchanged. Geometry is applied in this order:

1. Optional radial lens correction.
2. Optional four-corner perspective rectification, or ordinary resizing.
3. Optional manual curved-page mesh.
4. Optional rectangular crop.
5. Lossless quarter-turn rotation and flips.
6. Fine rotation, optionally combined with the text deskew estimate.
7. Denoise, optional paper white balance, lighting correction, local contrast, levels, photographic adjustments, sharpening.
8. Optional Sauvola binarization.

```rust
use pdf_studio_imaging::{
    Adjustments, DetectionOptions, FilterMode, PipelineSettings, RgbaImage,
    detect_document, process,
};

fn example(width: u32, height: u32, rgba: Vec<u8>) -> Result<RgbaImage, Box<dyn std::error::Error>> {
    let original = RgbaImage::new(width, height, rgba)?;
    let detection = detect_document(&original, &DetectionOptions::default())?;
    let recipe = PipelineSettings {
        quad: detection.quad,
        adjustments: Adjustments {
            illumination: 0.8,
            sharpness: 0.35,
            ..Default::default()
        },
        filter: FilterMode::Color,
        ..Default::default()
    };
    Ok(process(&original, &recipe)?)
}
```

### Coordinates and page aspect

All `Point` and `Quad` coordinates are **source pixel coordinates**, with
inclusive pixel centers from `(0, 0)` to `(width - 1, height - 1)`. Quad order is
clockwise in screen coordinates: top-left, top-right, bottom-right, bottom-left.
`Quad::ordered` canonicalizes unordered vertices; validation rejects crossings,
concave shapes, nonfinite values, out-of-bounds corners, and degenerate edges.

The detected crop is inset by one analysis pixel by default to reduce dark
fringes from the desk at the sampled paper edge. `DetectionOptions.inset_pixels`
can be set to zero for exact edge placement. The returned points include this
inset, so the visible review handles show the actual crop. Manual coordinates
are used exactly as supplied and never receive an additional hidden inset.

A quadrilateral alone does not identify the original physical aspect of a
rectangle under an unknown camera projection. `Quad::natural_size` provides an
estimate from photographed edge lengths. Supply `PipelineSettings.output_size`
when the paper aspect is known, such as A4, Letter, or a measured custom page.
Setting only the eventual PDF media size cannot correct an incorrectly chosen
rectification aspect.

### Thresholding

For local mean `m`, local standard deviation `s`, configurable `k`, and dynamic
range `R`, the implemented threshold is:

`T = m * (1 + k * (s / R - 1)) + bias`

Pixels greater than `T` become white; the others become black. Defaults are a
31-pixel odd window, `k = 0.2`, `R = 128`, and zero bias. Larger windows suit
larger text and high-resolution pages. Strong binarization intentionally removes
light shading and can remove very faint rules; color/grayscale preserves those
marks. Statistical windows clip cleanly at image edges.

### Deskew and correction limits

Deskew searches a downsampled foreground projection profile at half-degree
steps, then refines around the best angle at 0.05 degrees. Its returned angle
is the **clockwise correction**, ready to pass to `rotate`. Blank or overly
dark scenes return zero confidence. The automated recipe applies a deskew only
above its confidence threshold.

### Measured preparation

`analyze_scan(&image, &ScanOptions)` returns `ScanAnalysis`: document detection,
paper-brightness and contrast percentiles, coarse lighting variation, neutral
and foreground fractions, clipped highlights, Laplacian detail energy, skew,
a recommended `Adjustments`, and explicit warnings. Quality is measured on an
analysis image bounded to 900 pixels per dimension. Confident detected paper
can be rectified before measurement; callers can disable detection when the
page's existing geometry is authoritative.

`balance_paper` uses bounded median-derived channel gains. `local_contrast`
keeps at most 8 × 8 × 256 byte lookup entries, clips each local histogram,
redistributes excess, and interpolates between tiles. Constant/near-constant
tiles retain an identity lookup to avoid inventing texture. Both functions
preserve alpha and retain neutral behavior at zero strength. The complete
recipe is validated before processing.

Automatic adjustment preserves existing crop, lens, and alignment settings.
Explicit preparation first selects reliable boundaries, then analyzes the
actual oriented page before accepting a text angle. The editor requires a
skew confidence of at least 0.12 and a correction within ±12 degrees; a low
score leaves existing alignment unchanged. Boundary and quality scores are
heuristics, not calibrated probabilities or a benchmarked recognition rate.
Blank images receive a neutral recipe; colored content receives a gentler
one. The user can inspect every resulting setting and undo the complete batch.

Lens coefficients are `k1 ∈ [-0.5, 0.5]` and `k2 ∈ [-0.25, 0.25]`, but this
range alone does not make every pair valid. The radial map must remain monotone
over the frame; folding corrections return an error. Smaller user-facing ranges
are appropriate for uncalibrated hand adjustment. A mesh has 2–33 rows and
columns, with every cell validated as convex and inside the image.

No geometric correction can restore text hidden by fingers, saturated glare,
motion blur that destroyed detail, or content outside the captured frame.
Lighting correction assumes largely uniform paper, so disable it for photos or
strongly colored backgrounds. Automated detection always needs review on
ambiguous scenes, objects with similar borders, clipped pages, or overlapping
sheets. A low-confidence/absent boundary is reported explicitly instead of being
replaced with a misleading successful full-frame detection.

## Resource and quality checks

Images are limited to 40 million pixels, with a maximum dimension of 32,768.
Output dimensions are checked before allocation. Detection defaults to a
960-pixel maximum analysis dimension, bounded between 128 and 2048. Deskew uses
at most a 700-pixel analysis dimension and 40,000 sampled foreground points.
The editor retains original source blobs. Raster processing uses a 24-million-
pixel browser budget, reduced to 12 million on constrained devices. Preview
buffers are smaller still. Geometry is planned before processing so both a
perspective-corrected intermediate and the expanded fine-rotation output fit
that budget; a long receipt cannot silently request a much larger destination
than its decoded source. Final raster pixels can therefore be reduced from the
original resolution. Imported PDF pages are rendered again from their original
source at the selected export DPI, subject to these processing limits.

Sauvola runs in linear time with `O(width)` rolling statistics, avoiding two
full-size 64-bit integral images. Neutral recipes return pixel-identical images.
The sampling functions interpolate alpha in premultiplied form and return
straight RGBA, preventing transparent colors from bleeding into visible edges.

Run the focused regression suite with:

```sh
cargo test -p pdf-studio-imaging
cargo clippy -p pdf-studio-imaging --all-targets -- -D warnings
```

The tests verify all four projective corner correspondences, exact identity and
quarter-turn transforms, alpha-aware area reduction, invalid input guards,
neutral recipe preservation, backward-compatible settings, mesh fold rejection,
Sauvola against an independent brute-force implementation including every image
border, signed deskew on tilted text, paper-gradient removal preserving ink,
page detection on a textured dark desk and faint page edges, and explicit
rejection of blank scenes.

## Reproducible photographic fixture

`tests/fixtures/scan-photo.png` is an authored 1100 × 850 image with text, fine
print, a table, checkboxes, perspective distortion, uneven light, warm cast,
desk texture, and a cast shadow. `scan-photo.expected.json` supplies the exact
pixel and normalized corners and known text. `scan-reference.png` is the
undistorted authored page. No third-party photo or personal information is used.
Regenerate with Pillow and NumPy:

```sh
python tests/fixtures/generate_document_photo.py
```

The portable `process_ppm` example accepts P6 PPM input and produces rectified
color and black-and-white PPM files, plus JSON detection information. This
provides a codec-independent way to inspect the same engine used in the browser.

```sh
cargo run --release -p pdf-studio-imaging --example process_ppm -- input.ppm output
```

The initial optimized run on the development host detected the authored fixture
with a 0.942 boundary score; before the optional inset, corner errors were below
1.4 source pixels. Detection, rectification, lighting correction, sharpening,
Sauvola processing, and writing both PPM outputs took approximately 156 ms in
that run. This is a single native-host sanity measurement, not a browser/mobile
performance claim or broad benchmark. Visual inspection confirmed straight
rows, readable fine print, preserved checkboxes, and a substantial lighting
improvement. The fixture also makes the need to choose a known paper aspect
visible, and shows how black-and-white thresholding sacrifices pale table rules.
