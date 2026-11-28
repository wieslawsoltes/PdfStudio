use crate::{ImageError, Point, Quad, RgbaImage};
use serde::{Deserialize, Serialize};

/// A manual, destination-to-source mesh for non-planar pages. Each point marks
/// the photographed position corresponding to a regular flattened page grid.
/// This is a reusable correction primitive, not a claim of automatic 3D book
/// reconstruction. Rows are stored from top to bottom, each left to right.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshWarp {
    pub columns: u32,
    pub rows: u32,
    pub points: Vec<Point>,
}

impl MeshWarp {
    pub fn regular(width: u32, height: u32, columns: u32, rows: u32) -> Result<Self, ImageError> {
        if width < 2 || height < 2 || !(2..=33).contains(&columns) || !(2..=33).contains(&rows) {
            return Err(ImageError::InvalidParameter("mesh dimensions"));
        }
        let points = (0..rows)
            .flat_map(|y| {
                (0..columns).map(move |x| {
                    Point::new(
                        x as f64 * (width - 1) as f64 / (columns - 1) as f64,
                        y as f64 * (height - 1) as f64 / (rows - 1) as f64,
                    )
                })
            })
            .collect();
        Ok(Self {
            columns,
            rows,
            points,
        })
    }

    pub fn validate(&self, width: u32, height: u32) -> Result<(), ImageError> {
        if !(2..=33).contains(&self.columns)
            || !(2..=33).contains(&self.rows)
            || self.points.len() != (self.columns * self.rows) as usize
        {
            return Err(ImageError::InvalidParameter("mesh dimensions"));
        }
        let cols = self.columns as usize;
        for y in 0..self.rows as usize - 1 {
            for x in 0..cols - 1 {
                let quad = Quad {
                    points: [
                        self.points[y * cols + x],
                        self.points[y * cols + x + 1],
                        self.points[(y + 1) * cols + x + 1],
                        self.points[(y + 1) * cols + x],
                    ],
                };
                quad.validate(width, height)
                    .map_err(|_| ImageError::InvalidParameter("folded or out-of-bounds mesh"))?;
            }
        }
        Ok(())
    }
}

pub fn warp_mesh(
    image: &RgbaImage,
    mesh: &MeshWarp,
    width: u32,
    height: u32,
) -> Result<RgbaImage, ImageError> {
    mesh.validate(image.width(), image.height())?;
    if width < 2 || height < 2 {
        return Err(ImageError::InvalidDimensions);
    }
    let mut out = RgbaImage::solid(width, height, [255; 4])?;
    let cols = mesh.columns as usize;
    for y in 0..height {
        let gy = y as f64 / (height - 1) as f64 * (mesh.rows - 1) as f64;
        let row = (gy.floor() as usize).min(mesh.rows as usize - 2);
        let v = gy - row as f64;
        for x in 0..width {
            let gx = x as f64 / (width - 1) as f64 * (mesh.columns - 1) as f64;
            let col = (gx.floor() as usize).min(cols - 2);
            let u = gx - col as f64;
            let p = [
                mesh.points[row * cols + col],
                mesh.points[row * cols + col + 1],
                mesh.points[(row + 1) * cols + col],
                mesh.points[(row + 1) * cols + col + 1],
            ];
            let weights = [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v];
            let sx = (0..4).map(|i| p[i].x * weights[i]).sum::<f64>();
            let sy = (0..4).map(|i| p[i].y * weights[i]).sum::<f64>();
            out.set(x, y, image.bilinear(sx, sy, [255; 4]));
        }
    }
    Ok(out)
}
