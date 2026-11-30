use crate::math::{overlaps, union};
use crate::Bounds;

#[derive(Clone, Debug)]
struct Node {
    bounds: Bounds,
    left: usize,
    right: usize,
    start: usize,
    len: usize,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Bvh {
    nodes: Vec<Node>,
    order: Vec<usize>,
    bounds: Vec<Bounds>,
}
impl Bvh {
    pub fn new(bounds: Vec<Bounds>) -> Self {
        let mut result = Self {
            order: (0..bounds.len()).collect(),
            bounds,
            nodes: Vec::new(),
        };
        if !result.order.is_empty() {
            result.build(0, result.order.len());
        }
        result
    }
    fn build(&mut self, start: usize, len: usize) -> usize {
        let mut bounds = self.bounds[self.order[start]];
        for &i in &self.order[start + 1..start + len] {
            bounds = union(bounds, self.bounds[i]);
        }
        let index = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            left: 0,
            right: 0,
            start,
            len,
        });
        if len > 8 {
            let axis = usize::from(bounds[3] > bounds[2]);
            let middle = len / 2;
            let all = &self.bounds;
            self.order[start..start + len].select_nth_unstable_by(middle, |a, b| {
                (all[*a][axis] + all[*a][axis + 2] * 0.5)
                    .total_cmp(&(all[*b][axis] + all[*b][axis + 2] * 0.5))
                    .then(a.cmp(b))
            });
            let left = self.build(start, middle);
            let right = self.build(start + middle, len - middle);
            self.nodes[index].left = left;
            self.nodes[index].right = right;
            self.nodes[index].len = 0;
        }
        index
    }
    pub fn bounds(&self) -> Option<Bounds> {
        self.nodes.first().map(|n| n.bounds)
    }
    /// Callback returns true to stop; the return value counts visited BVH nodes.
    pub fn query(&self, region: Bounds, mut visit: impl FnMut(usize) -> bool) -> usize {
        if self.nodes.is_empty() {
            return 0;
        }
        // A median-split tree over any realizable Vec fits this depth. Avoid a
        // heap allocation on every hover and every narrow-phase winding query.
        let mut stack = [0usize; 64];
        let mut len = 1;
        let mut visited = 0;
        while len > 0 {
            len -= 1;
            let node = &self.nodes[stack[len]];
            visited += 1;
            if !overlaps(node.bounds, region) {
                continue;
            }
            if node.len == 0 {
                stack[len] = node.left;
                stack[len + 1] = node.right;
                len += 2;
            } else {
                for &index in &self.order[node.start..node.start + node.len] {
                    if overlaps(self.bounds[index], region) && visit(index) {
                        return visited;
                    }
                }
            }
        }
        visited
    }
}
