//! Editable path geometry in unrotated page coordinates.
use crate::{error::invalid, PdfError, Point, Result};
use lopdf::content::Operation;
use lopdf::Object;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PathSegment {
    Move {
        to: Point,
    },
    Line {
        to: Point,
    },
    Cubic {
        control1: Point,
        control2: Point,
        to: Point,
    },
    Close,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PathPaint {
    Stroke,
    Fill,
    FillEvenOdd,
    FillStroke,
    FillStrokeEvenOdd,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PathGeometry {
    pub segments: Vec<PathSegment>,
    pub paint: PathPaint,
}
type Matrix = [f32; 6];
fn point(m: Matrix, p: Point) -> Point {
    [
        m[0] * p[0] + m[2] * p[1] + m[4],
        m[1] * p[0] + m[3] * p[1] + m[5],
    ]
}
fn mul(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}
fn number(o: &Object) -> Result<f32> {
    crate::util::number(o)
}
pub(crate) fn validate(path: &PathGeometry) -> Result<()> {
    if path.segments.is_empty() || path.segments.len() > 10000 {
        return Err(PdfError::Limit(
            "path must contain one to 10000 segments".into(),
        ));
    }
    let mut current = false;
    let mut has_edge = false;
    for segment in &path.segments {
        let points: Vec<Point> = match segment {
            PathSegment::Move { to } => {
                current = true;
                vec![*to]
            }
            PathSegment::Line { to } => {
                if !current {
                    return Err(invalid("path line needs a move"));
                }
                has_edge = true;
                vec![*to]
            }
            PathSegment::Cubic {
                control1,
                control2,
                to,
            } => {
                if !current {
                    return Err(invalid("path curve needs a move"));
                }
                has_edge = true;
                vec![*control1, *control2, *to]
            }
            PathSegment::Close => {
                if !current {
                    return Err(invalid("path close needs a move"));
                }
                vec![]
            }
        };
        if points
            .iter()
            .flatten()
            .any(|n| !n.is_finite() || n.abs() > 10_000_000.)
        {
            return Err(invalid(
                "path coordinate is not finite or exceeds the limit",
            ));
        }
    }
    if !has_edge {
        return Err(invalid("path needs at least one line or curve"));
    }
    Ok(())
}
impl PathPaint {
    pub(crate) fn operator(self) -> &'static str {
        match self {
            Self::Stroke => "S",
            Self::Fill => "f",
            Self::FillEvenOdd => "f*",
            Self::FillStroke => "B",
            Self::FillStrokeEvenOdd => "B*",
        }
    }
}
pub(crate) fn operations(path: &PathGeometry, inverse: Matrix) -> Result<Vec<Operation>> {
    validate(path)?;
    let mut out = vec![];
    for segment in &path.segments {
        let (name, points) = match segment {
            PathSegment::Move { to } => ("m", vec![*to]),
            PathSegment::Line { to } => ("l", vec![*to]),
            PathSegment::Cubic {
                control1,
                control2,
                to,
            } => ("c", vec![*control1, *control2, *to]),
            PathSegment::Close => ("h", vec![]),
        };
        let values = points
            .into_iter()
            .flat_map(|p| point(inverse, p))
            .map(Object::Real)
            .collect();
        out.push(Operation::new(name, values));
    }
    out.push(Operation::new(path.paint.operator(), vec![]));
    Ok(out)
}
pub(crate) fn inspect(ops: &[Operation], mut matrix: Matrix) -> Result<PathGeometry> {
    let mut stack = vec![];
    let mut segments = vec![];
    let mut current: Option<Point> = None;
    let mut start = None;
    let mut paint = PathPaint::Stroke;
    for operation in ops {
        let v = operation
            .operands
            .iter()
            .map(number)
            .collect::<Result<Vec<_>>>();
        let pair = |v: &[f32], i: usize| -> Result<Point> {
            if i + 1 >= v.len() {
                Err(invalid("truncated path coordinate"))
            } else {
                Ok(point(matrix, [v[i], v[i + 1]]))
            }
        };
        match operation.operator.as_str() {
            "q" => stack.push(matrix),
            "Q" => {
                matrix = stack
                    .pop()
                    .ok_or_else(|| invalid("unbalanced path graphics state"))?
            }
            "cm" => {
                let v = v?;
                if v.len() != 6 {
                    return Err(invalid("invalid path matrix"));
                }
                matrix = mul(matrix, v.try_into().unwrap());
            }
            "m" => {
                let p = pair(&v?, 0)?;
                segments.push(PathSegment::Move { to: p });
                current = Some(p);
                start = Some(p);
            }
            "l" => {
                let p = pair(&v?, 0)?;
                segments.push(PathSegment::Line { to: p });
                current = Some(p);
            }
            "c" => {
                let v = v?;
                let to = pair(&v, 4)?;
                segments.push(PathSegment::Cubic {
                    control1: pair(&v, 0)?,
                    control2: pair(&v, 2)?,
                    to,
                });
                current = Some(to);
            }
            "v" => {
                let v = v?;
                let to = pair(&v, 2)?;
                segments.push(PathSegment::Cubic {
                    control1: current.ok_or_else(|| invalid("curve has no current point"))?,
                    control2: pair(&v, 0)?,
                    to,
                });
                current = Some(to);
            }
            "y" => {
                let v = v?;
                let to = pair(&v, 2)?;
                segments.push(PathSegment::Cubic {
                    control1: pair(&v, 0)?,
                    control2: to,
                    to,
                });
                current = Some(to);
            }
            "h" => {
                segments.push(PathSegment::Close);
                current = start;
            }
            "re" => {
                let v = v?;
                if v.len() != 4 {
                    return Err(invalid("invalid rectangle"));
                }
                let [x, y, w, h]: [f32; 4] = v.try_into().unwrap();
                let p = point(matrix, [x, y]);
                segments.extend([
                    PathSegment::Move { to: p },
                    PathSegment::Line {
                        to: point(matrix, [x + w, y]),
                    },
                    PathSegment::Line {
                        to: point(matrix, [x + w, y + h]),
                    },
                    PathSegment::Line {
                        to: point(matrix, [x, y + h]),
                    },
                    PathSegment::Close,
                ]);
                current = Some(p);
                start = Some(p);
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                let op = operation.operator.as_str();
                if matches!(op, "s" | "b" | "b*") {
                    segments.push(PathSegment::Close);
                }
                paint = match op {
                    "S" | "s" => PathPaint::Stroke,
                    "f" | "F" => PathPaint::Fill,
                    "f*" => PathPaint::FillEvenOdd,
                    "B" | "b" => PathPaint::FillStroke,
                    _ => PathPaint::FillStrokeEvenOdd,
                };
            }
            _ => {}
        }
        if segments.len() > 10000 {
            return Err(PdfError::Limit("editable path segment count".into()));
        }
    }
    let result = PathGeometry { segments, paint };
    validate(&result)?;
    Ok(result)
}
