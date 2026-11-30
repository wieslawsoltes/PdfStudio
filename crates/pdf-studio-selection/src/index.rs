use crate::geometry::{self, Fill, Prepared};
use crate::math::*;
use crate::spatial::Bvh;
use crate::{
    Bounds, Clip, Hit, HitKind, Object, Point, Query, QueryResult, QueryStats, RegionMode, Shape,
    VisibilityResult,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};

#[derive(Debug)]
struct IndexedObject {
    object: Object,
    bounds: Bounds,
    /// The public object retains its original shared clip chain for outlines;
    /// narrow phase may omit rectangular clips proved to contain all paint.
    effective_clip_ids: Arc<[usize]>,
}
#[derive(Debug)]
struct Data {
    objects: Vec<IndexedObject>,
    clips: Vec<Clip>,
    clip_bounds: Vec<Option<Bounds>>,
    tree: Bvh,
    by_key: HashMap<usize, usize>,
    invalid: usize,
    hairline_extent: f64,
}

/// Immutable, clone-cheap object geometry and balanced broad-phase index.
/// The index computes conservative path/stroke bounds and intersects them with
/// known clip bounds. It never uses an object's supplied AABB as exact paint.
#[derive(Clone, Debug)]
pub struct HitIndex {
    data: Arc<Data>,
}
impl PartialEq for HitIndex {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
    }
}
impl Eq for HitIndex {}

#[derive(Clone, Copy, Debug)]
enum CacheKey {
    Shape(usize),
    Clip(usize),
}

/// Explicitly owned, bounded lazy preparation cache. It retains neither editor
/// state nor the source index and can be dropped on a document switch. A new
/// index, display metric, flatness, or subdivision limit invalidates its entries.
#[derive(Debug)]
pub struct QueryCache {
    owner: Weak<Data>,
    configuration: Option<[u64; 4]>,
    shapes: HashMap<usize, Arc<Prepared>>,
    clips: HashMap<usize, Arc<Fill>>,
    order: VecDeque<(CacheKey, usize)>,
    weight: usize,
    max_entries: usize,
    max_vertices: usize,
}
impl Default for QueryCache {
    fn default() -> Self {
        Self::with_limits(512, 262_144)
    }
}
impl QueryCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_limits(max_entries: usize, max_vertices: usize) -> Self {
        Self {
            owner: Weak::new(),
            configuration: None,
            shapes: HashMap::new(),
            clips: HashMap::new(),
            order: VecDeque::new(),
            weight: 0,
            max_entries: max_entries.min(16_384),
            max_vertices: max_vertices.min(4_194_304),
        }
    }
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.clips.clear();
        self.order.clear();
        self.weight = 0;
        self.configuration = None;
        self.owner = Weak::new();
    }
    pub fn len(&self) -> usize {
        self.shapes.len() + self.clips.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn vertex_count(&self) -> usize {
        self.weight
    }
    fn bind(&mut self, data: &Arc<Data>, query: Query) {
        let configuration = [
            query.metric[0].to_bits(),
            query.metric[1].to_bits(),
            query.flatness_px.to_bits(),
            query.max_depth as u64,
        ];
        let same = self
            .owner
            .upgrade()
            .is_some_and(|owner| Arc::ptr_eq(&owner, data));
        if !same || self.configuration != Some(configuration) {
            self.clear();
            self.owner = Arc::downgrade(data);
            self.configuration = Some(configuration);
        }
    }
    fn reserve(&mut self, key: CacheKey, weight: usize) -> bool {
        if self.max_entries == 0 || weight > self.max_vertices {
            return false;
        }
        while self.len() >= self.max_entries
            || self.weight.saturating_add(weight) > self.max_vertices
        {
            let Some((old, size)) = self.order.pop_front() else {
                break;
            };
            match old {
                CacheKey::Shape(key) => {
                    self.shapes.remove(&key);
                }
                CacheKey::Clip(key) => {
                    self.clips.remove(&key);
                }
            }
            self.weight = self.weight.saturating_sub(size);
        }
        self.order.push_back((key, weight));
        self.weight += weight;
        true
    }
    fn shape(
        &mut self,
        index: usize,
        data: &Data,
        query: Query,
        stats: &mut QueryStats,
    ) -> Option<Arc<Prepared>> {
        if let Some(shape) = self.shapes.get(&index) {
            stats.cache_hits += 1;
            return Some(shape.clone());
        }
        stats.prepared_shapes += 1;
        let shape = Arc::new(geometry::prepare(
            &data.objects[index].object.shape,
            query,
            stats,
        )?);
        if self.reserve(CacheKey::Shape(index), shape.weight()) {
            self.shapes.insert(index, shape.clone());
        }
        Some(shape)
    }
    fn clip(
        &mut self,
        index: usize,
        data: &Data,
        query: Query,
        stats: &mut QueryStats,
    ) -> Option<Arc<Fill>> {
        if let Some(clip) = self.clips.get(&index) {
            stats.cache_hits += 1;
            return Some(clip.clone());
        }
        stats.prepared_clips += 1;
        let clip = Arc::new(geometry::prepare_clip(
            data.clips.get(index)?,
            query,
            stats,
        )?);
        if self.reserve(CacheKey::Clip(index), clip.weight()) {
            self.clips.insert(index, clip.clone());
        }
        Some(clip)
    }
}

fn normalized(mut query: Query) -> Option<Query> {
    if query
        .metric
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0 || *v > 1e12)
        || !query.tolerance_px.is_finite()
        || !query.flatness_px.is_finite()
    {
        return None;
    }
    query.tolerance_px = query.tolerance_px.clamp(0.0, 128.0);
    query.flatness_px = query.flatness_px.clamp(0.01, 1.0);
    query.max_depth = query.max_depth.clamp(1, 20);
    query.max_results = query.max_results.min(65_536);
    query.max_segments = query.max_segments.min(4_194_304);
    Some(query)
}

impl HitIndex {
    pub fn new(objects: Vec<Object>, clips: Vec<Clip>) -> Self {
        let clip_bounds = clips.iter().map(geometry::clip_bounds).collect::<Vec<_>>();
        let rectangular_clips = clips
            .iter()
            .map(geometry::rectangular_clip_bounds)
            .collect::<Vec<_>>();
        let empty_clips: Arc<[usize]> = Arc::from([]);
        let mut indexed = Vec::with_capacity(objects.len());
        let mut keys = HashSet::new();
        let mut invalid = 0;
        let mut hairline_extent: f64 = 0.0;
        for object in objects {
            if !object.selectable {
                continue;
            }
            let Some(mut bounds) = geometry::shape_bounds(&object.shape) else {
                invalid += 1;
                continue;
            };
            let hairline = matches!(&object.shape,Shape::Path(path) if path.stroke.as_ref().is_some_and(|stroke|stroke.width==0.0));
            // The all-zero default is not an implicit rectangle at the origin.
            if bounds_valid(object.bounds) && (object.bounds[2] > 0.0 || object.bounds[3] > 0.0) {
                bounds = union(bounds, object.bounds);
            }
            let mut visible = true;
            let mut effective = None::<Vec<usize>>;
            for (position, &id) in object.clip_ids.iter().enumerate() {
                let Some(Some(clip)) = clip_bounds.get(id) else {
                    visible = false;
                    break;
                };
                // Hairline extent is known only at query time. Its centerline
                // can lie outside a clip while half a device pixel still paints
                // inside it; do not discard that occurrence during indexing.
                if !hairline {
                    let redundant = rectangular_clips[id].is_some_and(|rect| {
                        rect[0] <= bounds[0]
                            && rect[1] <= bounds[1]
                            && rect[0] + rect[2] >= bounds[0] + bounds[2]
                            && rect[1] + rect[3] >= bounds[1] + bounds[3]
                    });
                    if redundant {
                        if effective.is_none() {
                            effective = Some(object.clip_ids[..position].to_vec());
                        }
                        continue;
                    }
                    if let Some(clipped) = intersection(bounds, *clip) {
                        bounds = clipped;
                    } else {
                        visible = false;
                        break;
                    }
                }
                if let Some(effective) = &mut effective {
                    effective.push(id);
                }
            }
            if !visible {
                continue;
            }
            if !bounds_valid(bounds) || !keys.insert(object.key) {
                invalid += 1;
                continue;
            }
            let effective_clip_ids = match effective {
                Some(effective) if effective.is_empty() => empty_clips.clone(),
                Some(effective) => Arc::from(effective),
                None => object.clip_ids.clone(),
            };
            hairline_extent = hairline_extent.max(geometry::hairline_extent(&object.shape));
            indexed.push(IndexedObject {
                object,
                bounds,
                effective_clip_ids,
            });
        }
        let tree = Bvh::new(indexed.iter().map(|o| o.bounds).collect());
        let by_key = indexed
            .iter()
            .enumerate()
            .map(|(i, o)| (o.object.key, i))
            .collect();
        Self {
            data: Arc::new(Data {
                objects: indexed,
                clips,
                clip_bounds,
                tree,
                by_key,
                invalid,
                hairline_extent,
            }),
        }
    }
    pub fn len(&self) -> usize {
        self.data.objects.len()
    }
    pub fn is_empty(&self) -> bool {
        self.data.objects.is_empty()
    }
    pub fn invalid_objects(&self) -> usize {
        self.data.invalid
    }
    pub fn object(&self, key: usize) -> Option<&Object> {
        self.data
            .by_key
            .get(&key)
            .map(|i| &self.data.objects[*i].object)
    }
    pub fn clip(&self, index: usize) -> Option<&Clip> {
        self.data.clips.get(index)
    }
    pub fn bounds(&self, key: usize) -> Option<Bounds> {
        self.data
            .by_key
            .get(&key)
            .map(|i| self.data.objects[*i].bounds)
    }

    /// Determine whether one indexed object's geometry paints anything after
    /// clipping. This uses the key lookup directly: no page-wide BVH traversal,
    /// candidate collection, sorting, or result-cap truncation occurs. Hosts
    /// can memoize complete answers for lazy snap-target visibility checks.
    pub fn visible_cached(
        &self,
        key: usize,
        query: Query,
        cache: &mut QueryCache,
    ) -> VisibilityResult {
        let mut result = VisibilityResult::default();
        let Some(query) = normalized(query) else {
            return result;
        };
        let Some(&index) = self.data.by_key.get(&key) else {
            result.visible = Some(false);
            return result;
        };
        cache.bind(&self.data, query);
        result.stats.tested_objects = 1;
        let Some(shape) = cache.shape(index, &self.data, query, &mut result.stats) else {
            return result;
        };
        let indexed = &self.data.objects[index];
        let clips = indexed
            .effective_clip_ids
            .iter()
            .map(|&id| cache.clip(id, &self.data, query, &mut result.stats))
            .collect::<Option<Vec<_>>>();
        let Some(clips) = clips else {
            return result;
        };
        let refs = clips.iter().map(Arc::as_ref).collect::<Vec<_>>();
        let extent = geometry::hairline_extent(&indexed.object.shape);
        let bounds = inflate(
            indexed.bounds,
            extent / query.metric[0],
            extent / query.metric[1],
        );
        let device = [
            bounds[0] * query.metric[0],
            bounds[1] * query.metric[1],
            bounds[2] * query.metric[0],
            bounds[3] * query.metric[1],
        ];
        let painted = geometry::region_hit(
            &shape,
            &refs,
            device,
            RegionMode::Intersect,
            query,
            &mut result.stats,
        );
        if !result.stats.limit_reached && !(painted && shape.fallback) {
            result.visible = Some(painted);
        }
        result
    }

    pub fn query_point(&self, point: Point, query: Query) -> QueryResult {
        self.query_point_filtered(point, query, |_| true)
    }
    pub fn query_point_filtered(
        &self,
        point: Point,
        query: Query,
        filter: impl Fn(usize) -> bool,
    ) -> QueryResult {
        self.query_point_cached(point, query, &mut QueryCache::default(), filter)
    }
    pub fn query_point_cached(
        &self,
        point: Point,
        query: Query,
        cache: &mut QueryCache,
        filter: impl Fn(usize) -> bool,
    ) -> QueryResult {
        let mut result = QueryResult::default();
        let Some(query) = normalized(query) else {
            return result;
        };
        if !point_valid(point) || query.max_results == 0 {
            return result;
        }
        cache.bind(&self.data, query);
        let expansion = query.tolerance_px.max(query.flatness_px) + self.data.hairline_extent;
        let region = [
            point[0] - expansion / query.metric[0],
            point[1] - expansion / query.metric[1],
            expansion * 2.0 / query.metric[0],
            expansion * 2.0 / query.metric[1],
        ];
        let point = [point[0] * query.metric[0], point[1] * query.metric[1]];
        let mut candidates = Vec::new();
        result.stats.visited_nodes = self.data.tree.query(region, |index| {
            candidates.push(index);
            false
        });
        // Deterministic work limits favor paint nearer the front if an unusually
        // dense stack exhausts the explicit narrow-phase budget.
        candidates
            .sort_unstable_by_key(|i| std::cmp::Reverse(self.data.objects[*i].object.paint_order));
        let mut hits = Vec::new();
        for index in candidates {
            let object = &self.data.objects[index].object;
            if !filter(object.key) {
                continue;
            }
            result.stats.tested_objects += 1;
            // A large candidate may fail an up-front preparation budget while
            // cheap candidates can still use the remaining work. Preserve the
            // aggregate limit flag without poisoning later independent tests.
            let was_limited = std::mem::take(&mut result.stats.limit_reached);
            let mut hit =
                point_candidate(index, &self.data, cache, point, query, &mut result.stats);
            if result.stats.limit_reached {
                hit = fallback_point(index, &self.data, point, query);
            }
            result.stats.limit_reached |= was_limited;
            if let Some(hit) = hit {
                hits.push((hit, object.paint_order));
            }
        }
        hits.sort_by(|(a, ao), (b, bo)| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| {
                    if a.kind == HitKind::Exact {
                        bo.cmp(ao)
                    } else {
                        a.distance_px.total_cmp(&b.distance_px).then(bo.cmp(ao))
                    }
                })
                .then(a.key.cmp(&b.key))
        });
        result.hits = hits
            .into_iter()
            .take(query.max_results)
            .map(|(hit, _)| hit)
            .collect();
        result
    }

    pub fn query_region(&self, region: Bounds, mode: RegionMode, query: Query) -> QueryResult {
        self.query_region_filtered(region, mode, query, |_| true)
    }
    pub fn query_region_filtered(
        &self,
        region: Bounds,
        mode: RegionMode,
        query: Query,
        filter: impl Fn(usize) -> bool,
    ) -> QueryResult {
        self.query_region_cached(region, mode, query, &mut QueryCache::default(), filter)
    }
    pub fn query_region_cached(
        &self,
        region: Bounds,
        mode: RegionMode,
        query: Query,
        cache: &mut QueryCache,
        filter: impl Fn(usize) -> bool,
    ) -> QueryResult {
        let mut result = QueryResult::default();
        let Some(query) = normalized(query) else {
            return result;
        };
        if !bounds_valid(region) || query.max_results == 0 {
            return result;
        }
        cache.bind(&self.data, query);
        let mut candidates = Vec::new();
        let broad = inflate(
            region,
            self.data.hairline_extent / query.metric[0],
            self.data.hairline_extent / query.metric[1],
        );
        result.stats.visited_nodes = self.data.tree.query(broad, |index| {
            candidates.push(index);
            false
        });
        candidates
            .sort_unstable_by_key(|i| std::cmp::Reverse(self.data.objects[*i].object.paint_order));
        let device = [
            region[0] * query.metric[0],
            region[1] * query.metric[1],
            region[2] * query.metric[0],
            region[3] * query.metric[1],
        ];
        let candidate_count = candidates.len();
        for (position, index) in candidates.into_iter().enumerate() {
            let object = &self.data.objects[index].object;
            if !filter(object.key) {
                continue;
            }
            result.stats.tested_objects += 1;
            let Some(shape) = cache.shape(index, &self.data, query, &mut result.stats) else {
                if result.stats.limit_reached {
                    break;
                }
                continue;
            };
            let clip_ids = &self.data.objects[index].effective_clip_ids;
            let mut clips = Vec::with_capacity(clip_ids.len());
            let mut valid = true;
            for &id in clip_ids.iter() {
                if let Some(clip) = cache.clip(id, &self.data, query, &mut result.stats) {
                    clips.push(clip);
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                if result.stats.limit_reached {
                    break;
                }
                continue;
            }
            let refs = clips.iter().map(Arc::as_ref).collect::<Vec<_>>();
            if geometry::region_hit(&shape, &refs, device, mode, query, &mut result.stats) {
                result.hits.push(Hit {
                    key: object.key,
                    kind: if shape.fallback {
                        HitKind::Fallback
                    } else {
                        HitKind::Exact
                    },
                    distance_px: 0.0,
                    approximate: object.approximate || shape.fallback,
                });
            }
            if result.hits.len() >= query.max_results && position + 1 < candidate_count {
                result.stats.limit_reached = true;
            }
            if result.stats.limit_reached || result.hits.len() >= query.max_results {
                break;
            }
        }
        result
    }
}

fn point_candidate(
    index: usize,
    data: &Data,
    cache: &mut QueryCache,
    point: Point,
    query: Query,
    stats: &mut QueryStats,
) -> Option<Hit> {
    let indexed = &data.objects[index];
    let shape = cache.shape(index, data, query, stats)?;
    let clips = indexed
        .effective_clip_ids
        .iter()
        .map(|&id| cache.clip(id, data, query, stats))
        .collect::<Option<Vec<_>>>()?;
    let refs = clips.iter().map(Arc::as_ref).collect::<Vec<_>>();
    let (kind, distance_px) = geometry::point_hit(&shape, &refs, point, query, stats)?;
    Some(Hit {
        key: indexed.object.key,
        kind,
        distance_px,
        approximate: indexed.object.approximate || shape.fallback,
    })
}

/// Explicit conservative fallback for a work-limited point query. Clip AABBs
/// restrict this estimate, but unknown holes/masks are never asserted exact.
fn fallback_point(index: usize, data: &Data, point: Point, query: Query) -> Option<Hit> {
    let indexed = &data.objects[index];
    let extent = geometry::hairline_extent(&indexed.object.shape);
    let mut bounds = inflate(
        indexed.bounds,
        extent / query.metric[0],
        extent / query.metric[1],
    );
    for &id in indexed.object.clip_ids.iter() {
        bounds = intersection(bounds, *data.clip_bounds.get(id)?.as_ref()?)?;
    }
    let bounds = [
        bounds[0] * query.metric[0],
        bounds[1] * query.metric[1],
        bounds[2] * query.metric[0],
        bounds[3] * query.metric[1],
    ];
    let closest = [
        point[0].clamp(bounds[0], bounds[0] + bounds[2]),
        point[1].clamp(bounds[1], bounds[1] + bounds[3]),
    ];
    let distance_px = distance(point, closest);
    (distance_px <= query.tolerance_px.max(query.flatness_px) + EPS).then_some(Hit {
        key: indexed.object.key,
        kind: HitKind::Fallback,
        distance_px,
        approximate: true,
    })
}
