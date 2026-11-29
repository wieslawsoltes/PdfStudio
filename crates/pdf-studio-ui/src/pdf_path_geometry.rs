//! Displayed-page path geometry and capture identity, independent of FerroUI.
//! Coordinates remain unclamped because PDF paths may extend beyond the page.

pub type Point = [f64; 2];

#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Move(Point),
    Line(Point),
    Cubic {
        control1: Point,
        control2: Point,
        to: Point,
    },
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Anchor,
    Control1,
    Control2,
}

impl Handle {
    pub fn key(self) -> &'static str {
        match self {
            Self::Anchor => "anchor",
            Self::Control1 => "control1",
            Self::Control2 => "control2",
        }
    }
    pub fn from_key(key: &str) -> Self {
        match key {
            "control1" => Self::Control1,
            "control2" => Self::Control2,
            _ => Self::Anchor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub segment: usize,
    pub handle: Handle,
}

pub fn valid_point(point: Point) -> bool {
    point
        .into_iter()
        .all(|value| value.is_finite() && value.abs() <= 1_000_000.0)
}

pub fn point(path: &[Segment], node: Node) -> Option<Point> {
    match (path.get(node.segment)?, node.handle) {
        (Segment::Move(point) | Segment::Line(point), Handle::Anchor) => Some(*point),
        (Segment::Cubic { to, .. }, Handle::Anchor) => Some(*to),
        (Segment::Cubic { control1, .. }, Handle::Control1) => Some(*control1),
        (Segment::Cubic { control2, .. }, Handle::Control2) => Some(*control2),
        _ => None,
    }
}

pub fn nodes(path: &[Segment]) -> impl Iterator<Item = (Node, Point)> + '_ {
    path.iter().enumerate().flat_map(move |(segment, _)| {
        [Handle::Anchor, Handle::Control1, Handle::Control2]
            .into_iter()
            .filter_map(move |handle| {
                let node = Node { segment, handle };
                point(path, node).map(|point| (node, point))
            })
    })
}

pub fn start(path: &[Segment], segment: usize) -> Option<Point> {
    let mut current = None;
    let mut first = None;
    for entry in path.iter().take(segment) {
        match entry {
            Segment::Move(point) => {
                first = Some(*point);
                current = first;
            }
            Segment::Line(point) | Segment::Cubic { to: point, .. } => current = Some(*point),
            Segment::Close => current = first,
        }
    }
    current
}

pub fn anchor_count(path: &[Segment], segment: usize) -> usize {
    if segment >= path.len() {
        return 0;
    }
    let first = (0..=segment)
        .rev()
        .find(|index| matches!(path[*index], Segment::Move(_)))
        .unwrap_or(0);
    path.iter()
        .skip(first)
        .take_while(|entry| !matches!(entry, Segment::Close))
        .enumerate()
        .take_while(|(index, entry)| *index == 0 || !matches!(entry, Segment::Move(_)))
        .count()
}

fn translated(point: Point, delta: Point) -> Point {
    [point[0] + delta[0], point[1] + delta[1]]
}

fn mirror(anchor: Point, moved: Point, opposite: Point, metric: Point) -> Point {
    let delta = [
        (moved[0] - anchor[0]) * metric[0],
        (moved[1] - anchor[1]) * metric[1],
    ];
    let length = delta[0].hypot(delta[1]);
    if length <= 1e-12 {
        return opposite;
    }
    let previous_length =
        ((opposite[0] - anchor[0]) * metric[0]).hypot((opposite[1] - anchor[1]) * metric[1]);
    [
        anchor[0] - delta[0] / length * previous_length / metric[0],
        anchor[1] - delta[1] / length * previous_length / metric[1],
    ]
}

/// Moving an anchor carries both attached tangent handles. Moving a tangent
/// independently changes only that handle unless its opposite is linked.
pub fn moved(
    path: &[Segment],
    node: Node,
    target: Point,
    linked: bool,
    metric: Point,
) -> Option<Vec<Segment>> {
    if !valid_point(target)
        || metric
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return None;
    }
    let original = point(path, node)?;
    let delta = [target[0] - original[0], target[1] - original[1]];
    let mut result = path.to_vec();
    match node.handle {
        Handle::Anchor => {
            match &mut result[node.segment] {
                Segment::Move(point) | Segment::Line(point) => *point = target,
                Segment::Cubic { control2, to, .. } => {
                    *control2 = translated(*control2, delta);
                    *to = target;
                }
                Segment::Close => return None,
            }
            if let Some(Segment::Cubic { control1, .. }) = result.get_mut(node.segment + 1) {
                *control1 = translated(*control1, delta);
            }
        }
        Handle::Control1 => {
            let anchor = start(path, node.segment)?;
            let Segment::Cubic { control1, .. } = &mut result[node.segment] else {
                return None;
            };
            *control1 = target;
            if linked && node.segment > 0 {
                if let Some(Segment::Cubic { control2, .. }) = result.get_mut(node.segment - 1) {
                    *control2 = mirror(anchor, target, *control2, metric);
                }
            }
        }
        Handle::Control2 => {
            let Segment::Cubic { control2, to, .. } = &mut result[node.segment] else {
                return None;
            };
            let anchor = *to;
            *control2 = target;
            if linked {
                if let Some(Segment::Cubic { control1, .. }) = result.get_mut(node.segment + 1) {
                    *control1 = mirror(anchor, target, *control1, metric);
                }
            }
        }
    }
    let valid = nodes(&result).all(|(_, point)| valid_point(point));
    valid.then_some(result)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub source: String,
    pub page: u64,
    pub revision: String,
    pub id: String,
    pub fingerprint: String,
    pub path: Vec<Segment>,
    pub view: [f64; 4],
    pub node: Node,
}

impl Capture {
    pub fn accepts(&self, current: &Self, selection: &[String], enabled: bool) -> bool {
        enabled
            && selection.len() == 1
            && selection[0] == self.id
            && self.source == current.source
            && self.page == current.page
            && self.revision == current.revision
            && self.id == current.id
            && self.fingerprint == current.fingerprint
            && self.path == current.path
            && self.node == current.node
            && self
                .view
                .into_iter()
                .zip(current.view)
                .all(|(a, b)| (a - b).abs() < 1e-6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn curves() -> Vec<Segment> {
        vec![
            Segment::Move([0.1, 0.2]),
            Segment::Cubic {
                control1: [0.2, 0.1],
                control2: [0.3, 0.4],
                to: [0.4, 0.3],
            },
            Segment::Cubic {
                control1: [0.5, 0.2],
                control2: [0.6, 0.2],
                to: [0.7, 0.3],
            },
            Segment::Close,
        ]
    }
    fn close(a: Point, b: Point) {
        assert!(
            (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9,
            "{a:?} != {b:?}"
        );
    }
    #[test]
    fn moving_shared_anchor_translates_only_attached_controls() {
        let source = curves();
        let edited = moved(
            &source,
            Node {
                segment: 1,
                handle: Handle::Anchor,
            },
            [0.5, 0.5],
            false,
            [600.0, 800.0],
        )
        .unwrap();
        close(
            point(
                &edited,
                Node {
                    segment: 1,
                    handle: Handle::Control2,
                },
            )
            .unwrap(),
            [0.4, 0.6],
        );
        close(
            point(
                &edited,
                Node {
                    segment: 2,
                    handle: Handle::Control1,
                },
            )
            .unwrap(),
            [0.6, 0.4],
        );
        assert_eq!(
            point(
                &edited,
                Node {
                    segment: 1,
                    handle: Handle::Control1
                }
            ),
            point(
                &source,
                Node {
                    segment: 1,
                    handle: Handle::Control1
                }
            )
        );
        assert_eq!(edited[3], Segment::Close);
    }
    #[test]
    fn start_anchor_carries_outgoing_control_and_can_move_outside_page() {
        let edited = moved(
            &curves(),
            Node {
                segment: 0,
                handle: Handle::Anchor,
            },
            [-0.1, 0.1],
            false,
            [600.0, 800.0],
        )
        .unwrap();
        close(
            point(
                &edited,
                Node {
                    segment: 1,
                    handle: Handle::Control1,
                },
            )
            .unwrap(),
            [0.0, 0.0],
        );
    }
    #[test]
    fn linked_handle_preserves_opposite_physical_length_on_non_square_page() {
        let source = curves();
        let edited = moved(
            &source,
            Node {
                segment: 1,
                handle: Handle::Control2,
            },
            [0.4, 0.5],
            true,
            [600.0, 800.0],
        )
        .unwrap();
        let mirrored = point(
            &edited,
            Node {
                segment: 2,
                handle: Handle::Control1,
            },
        )
        .unwrap();
        close(mirrored, [0.4, 0.175]); // original opposite length is hypot(60,80)=100 pt
        let independent = moved(
            &source,
            Node {
                segment: 1,
                handle: Handle::Control2,
            },
            [0.4, 0.5],
            false,
            [600.0, 800.0],
        )
        .unwrap();
        close(
            point(
                &independent,
                Node {
                    segment: 2,
                    handle: Handle::Control1,
                },
            )
            .unwrap(),
            [0.5, 0.2],
        );
    }
    #[test]
    fn subpath_boundaries_and_invalid_points_do_not_modify_other_geometry() {
        let mut path = curves();
        path.extend([Segment::Move([0.8, 0.8]), Segment::Line([0.9, 0.9])]);
        assert_eq!(anchor_count(&path, 1), 3);
        assert_eq!(anchor_count(&path, 5), 2);
        assert!(moved(
            &path,
            Node {
                segment: 3,
                handle: Handle::Anchor
            },
            [0.0, 0.0],
            false,
            [1.0, 1.0]
        )
        .is_none());
        assert!(moved(
            &path,
            Node {
                segment: 1,
                handle: Handle::Control1
            },
            [f64::NAN, 0.0],
            false,
            [1.0, 1.0]
        )
        .is_none());
        assert!(moved(
            &path,
            Node {
                segment: 1,
                handle: Handle::Control1
            },
            [0.0, 0.0],
            false,
            [0.0, 1.0]
        )
        .is_none());
    }
    #[test]
    fn stale_source_revision_node_selection_path_or_view_cancels_capture() {
        let original = Capture {
            source: "source".into(),
            page: 0,
            revision: "revision".into(),
            id: "object".into(),
            fingerprint: "hash".into(),
            path: curves(),
            view: [0.0, 0.0, 600.0, 800.0],
            node: Node {
                segment: 1,
                handle: Handle::Anchor,
            },
        };
        let selection = vec!["object".into()];
        assert!(original.accepts(&original, &selection, true));
        assert!(!original.accepts(&original, &selection, false));
        assert!(!original.accepts(&original, &[], true));
        let mut changed = original.clone();
        changed.source = "other".into();
        assert!(!original.accepts(&changed, &selection, true));
        changed = original.clone();
        changed.page = 1;
        assert!(!original.accepts(&changed, &selection, true));
        changed = original.clone();
        changed.revision = "undo".into();
        assert!(!original.accepts(&changed, &selection, true));
        changed = original.clone();
        changed.fingerprint = "changed".into();
        assert!(!original.accepts(&changed, &selection, true));
        changed = original.clone();
        changed.node.handle = Handle::Control1;
        assert!(!original.accepts(&changed, &selection, true));
        changed = original.clone();
        changed.view[2] += 1.0;
        assert!(!original.accepts(&changed, &selection, true));
        changed = original.clone();
        changed.path[0] = Segment::Move([0.2, 0.2]);
        assert!(!original.accepts(&changed, &selection, true));
    }
}
