# pdf-studio-selection

Reusable, dependency-free object picking, rectangular selection, and alignment
snapping. The crate owns immutable geometry and indexes; it does not depend on a
PDF parser, renderer, web framework, editor state, or an asynchronous runtime.

## Coordinates and source geometry

`Point = [x, y]`, `Bounds = [left, top, width, height]`, and
`Affine = [a, b, c, d, e, f]`. The affine maps `(x, y)` to
`(a*x + c*y + e, b*x + d*y + f)`. Bounds can have zero extents for hairlines.

Hosts can use PDF page coordinates, normalized page coordinates, or another
consistent page space. `Query.metric` and `SnapQuery.metric` give **display pixels
per coordinate unit** on each axis. For normalized geometry, pass the displayed
page width and height. Tolerance, hairlines, and flattening then remain stable
when zoom changes.

Supply the most specific available shape:

- `Quad`: four perimeter-ordered corners of a transformed image or text run.
- `Quads`: a union of glyph/run quads that preserves spaces and gaps.
- `Path`: move/line/cubic/close segments, a local-to-page transform, an optional
  fill rule, and an optional stroke style.
- `Bounds`: an explicitly conservative fallback for unsupported source geometry.

`Path.segments` remain in the local coordinate system in which the stroke width,
dash lengths, and dash phase are defined. The crate constructs the stroke there
and applies `Path.transform`, including nonuniform scales and shears. If a PDF
inspection layer supplies page-space segments plus the paint-time CTM, invert the
CTM to recover local segments before building the path. Do not apply a scalar
stroke-width adjustment to an anisotropic CTM.

`Object.bounds` is an additional conservative extent; it never replaces precise
geometry. The index derives bounds from actual geometry, including the cubic
control hull, stroke caps, and miter reach. An all-zero supplied bound means that
no additional extent was provided.

Clips live in a shared `Vec<Clip>`. Each object has an `Arc<[usize]>` containing
its clip chain, whose members are intersected. An empty clip paints nothing; an
unknown clip index does not create a selectable object. The source clip chain
remains available through `HitIndex::object`, and `HitIndex::clip` exposes the
same paths for hover outlines. Proven redundant axis-aligned rectangular clips
are omitted only from narrow-phase work. This allows a shared page CropBox to
coexist with inexpensive selection of ordinary objects inside the page.

## Picking and marquee selection

```rust
use pdf_studio_selection::*;

let index = HitIndex::new(
    vec![Object::new(17, Shape::Quad([
        [0.1, 0.1], [0.2, 0.1], [0.2, 0.2], [0.1, 0.2],
    ]))],
    vec![],
);
let mut cache = QueryCache::default();
let query = Query {
    metric: [800.0, 1100.0],
    tolerance_px: 4.0,
    ..Default::default()
};

let result = index.query_point_cached([0.15, 0.15], query, &mut cache, |_| true);
assert_eq!(result.hits[0].key, 17);
assert_eq!(result.hits[0].kind, HitKind::Exact);

let region = index.query_region_cached(
    [0.05, 0.05, 0.2, 0.2],
    RegionMode::Contain,
    Query { max_results: 4096, ..query },
    &mut cache,
    |_| true,
);
// Replacing an editor selection with an incomplete marquee would lose objects.
if !region.stats.limit_reached {
    let selected_keys: Vec<_> = region.hits.iter().map(|hit| hit.key).collect();
    assert_eq!(selected_keys, [17]);
}
```

`query_point`/`query_region` use a temporary cache. Their `_filtered` variants
accept a key predicate, and `_cached` variants accept both the host's cache and
the predicate. Apply visibility, object type, group isolation, and other dynamic
selection policy in this predicate. It runs **before** expensive geometry work
and result truncation, so filtering hundreds of overlapping paths does not hide
an eligible image below them. `Object.selectable` handles static exclusions when
building the index.

Point results are ordered by:

1. `Exact` painted interior/boundary hits, frontmost paint first.
2. `Proximity` hits, nearest visible painted boundary first, then paint order.
3. Conservative `Fallback` hits, distance and paint order.

Stable keys break remaining ties. The result list supports cycling overlapping
objects without repeating a reverse linear search. `Hit.approximate` reports
source confidence independently of this ordering: a useful glyph metric quad
still participates in ordinary painted stacking order. Approximate source
geometry does not automatically become an AABB fallback.

`Contain` requires all visible paint to lie within the rectangle. `Intersect`
requires visible paint to touch it. A rectangle inside a filled object intersects
it even when no object edge crosses the rectangle. Empty glyph gaps, unfilled
path interiors, fill holes, and clip holes are not treated as paint. Clip-free
polygon unions use a direct rectangle test; clipped geometry is evaluated using
visible boundary segments, including boundaries introduced by clips.

## Geometry preparation and limits

The broad phase is a balanced median-split BVH. Candidate shapes and shared clips
are prepared lazily in display space. Filled paths have an edge BVH for winding
queries; glyph/stroke polygon unions have a piece BVH. The crate supports:

- Nonzero and even-odd fill rules, including holes and implicit subpath closure.
- Device-space adaptive cubic flattening with a finite-chord distance test,
  including collinear reversals that an infinite-line test would miss.
- Distinct fill and stroke semantics; butt/round/square caps;
  bevel/round/miter joins; and miter-limit fallback.
- Odd dash arrays, phase normalization, closed dash seams, and zero-length
  round-cap dash dots.
- One-display-pixel hairlines, including miter extent and clipping.
- Nonconvex clips, intersected clip chains, clipping boundaries, and picking
  close to visible paint from outside a clip.

Prepared shapes also retain a boundary-edge BVH. Proximity and boundary clipping
query nearby edges instead of rebuilding or scanning whole outline arrays on
every hover. Intersections with the source's own contours partition partially
cancelled fill/clip boundaries before nearest-distance evaluation.

`QueryCache` is bounded by both entry count and prepared vertex count. Defaults
are 512 entries and 262,144 vertices. It keeps a weak reference to its source
index and invalidates on scene identity, metric, flatness, or subdivision changes.
Changing only a selection filter or point does not discard prepared geometry.
`HitIndex` and `SnapIndex` clones share their immutable data.

`flatness_px` bounds the cubic **centerline** approximation and the generated
round-arc polygons. Stroke offsets and dash lengths operate on the flattened
polyline; this is not a certified error bound on every wide offset curve or dash
endpoint. Defaults are 0.2 px flatness and 16 subdivision levels. Queries clamp
flatness to 0.01–1 px, subdivision depth to 1–20, tolerance to 0–128 px, work to
4,194,304 segment operations, and results to 65,536. The default work budget is
262,144 and the default result cap is 64.

`QueryStats` exposes broad-phase node visits, tested objects/segments, prepared
shapes/clips, cache hits, and `limit_reached`. When a point candidate exhausts a
work/subdivision bound, it receives a conservative `Fallback` hit if its known
clip-intersected bounds admit the point. Such a hit has `approximate = true`;
unknown clip holes or source details are never asserted exact. Other candidates
can still use remaining work and outrank that fallback with precise geometry.
When a marquee hits a computation or result bound, its partial result carries
`limit_reached`; the host should retain the current selection and report the
limit instead of silently applying a partial selection.

The parser/renderer remains responsible for alpha masks, glyph ink outlines,
patterns, blend visibility, optional content, text clipping, and malformed PDF
recovery. Mark useful approximations with `Object.approximate`, use
`Shape::Bounds` for an explicit unsupported-geometry fallback, and expose query
limits in the UI. The host can promote leaf hits to groups using its existing
hierarchy; the index does not duplicate child geometry for group objects.

## Alignment snapping

```rust
use pdf_studio_selection::*;

let index = SnapIndex::new(
    vec![SnapObject {
        key: 42,
        bounds: [0.4, 0.2, 0.1, 0.1],
        paint_order: 42,
    }],
    Some([0.0, 0.0, 1.0, 1.0]),
);
let result = index.snap(
    [0.1, 0.2, 0.1, 0.1],
    [0.198, 0.0],
    SnapQuery {
        metric: [1000.0, 1400.0],
        tolerance_px: 5.0,
        axes: [true, false],
        include_page: false,
        ..Default::default()
    },
    |key| key != 17, // Exclude every object in the moving selection.
);
assert!((result.delta[0] - 0.2).abs() < 1e-12);
assert_eq!(result.x.unwrap().key, Some(42));
```

Each axis stores sorted start/center/end anchors. A query binary-searches the
three moving anchors against those lists and merges a fixed set of nearest
streams. It ranks candidates by distance, matching anchor kind, frontmost paint,
and stable key order, including dense coincident anchors on either side of the
pointer. A filter excludes moving/hidden objects before target acceptance.

`HitIndex::visible_cached(key, query, cache)` validates one candidate directly by
key. It performs no page-wide BVH traversal, candidate collection, or sorting.
It returns `Some(true)` for known quad/path paint after clipping, `Some(false)`
for empty coverage, and `None` when a computation limit or unsupported
bounds-only shape prevents a definite answer. Missing indexed keys are empty.
Hairline and cap extent is included in its local visibility rectangle.

The native adapter memoizes complete visibility answers per scene and display
metric, checks groups through their child adjacency, and shares a cumulative
262,144-segment budget plus a 4,096-key traversal quota across each drag gesture.
Unknown candidates are skipped and reported through the snap-limit diagnostic.
Completed memoized targets can be reused without repeating geometry work.
This verifies that a target has paint; it does **not** compute exact clipped
extrema. Group anchors remain conservative unions of descendant bounds.

`SnapQuery.axes` preserves disabled delta components exactly.
`SnapQuery.include_page` toggles configured page edges/centers without rebuilding
or duplicating the index. The default candidate budget is 128 per enabled axis,
including excluded candidates; the maximum is 4096. `SnapStats` counts binary
comparisons and inspected anchors. An axis that exhausts this budget without an
eligible target remains unchanged and sets `limit_reached`.

`SnapResult.delta` is the adjusted movement. Optional `x` and `y` guides contain
the target coordinate, the span covering the target and final moved selection,
the target key (`None` for the page), and both anchor kinds. The host draws guides
and applies any drag modifier that disables snapping. Snapping is based on axis-
aligned visible object bounds; distribution, object rotation, and curve-node
snapping are separate editor features.

## Verification

Run `cargo test --locked -p pdf-studio-selection` from the workspace. The 56 tests
include 45 picking tests and 11 snapping tests. Adversarial
tests cover winding cancellation, holes, cubic reversals, anisotropic strokes,
caps/joins/dashes, clipping, hairlines, oriented quads, filtering, cache lifetime,
fallback confidence, and incomplete marquee results. Operation-count tests
exercise 20,000-object point/marquee scenes and a 100,000-object snapping scene.
Another checks that a prepared 10,000-glyph object needs fewer than 32 segment
operations for a local near-boundary hover.
Reflected nonzero fills under an even-odd ring are checked at 2,000 display
metrics, including fractional extents that previously caused a winding-ray
endpoint to round inward. BVH overlap uses a conservative floating-point margin
while painted containment retains its fill-rule semantics.
These are deterministic algorithmic checks, not claims about browser render or
end-to-end editing latency.
