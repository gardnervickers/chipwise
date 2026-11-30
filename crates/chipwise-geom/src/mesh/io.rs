//! Binary and ASCII STL I/O, in millimetres. For mesh data with analytic hints
//! and face IDs, serialize or deserialize [`TriMesh`] using Serde.

use super::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
use crate::{GeomError, Point3};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read, Write};

const HEADER_BYTES: usize = 84;
const FACET_BYTES: usize = 50;

/// An unsuccessful STL read or write.
#[derive(Debug)]
pub enum StlError {
    /// The underlying stream failed, including unexpected end of binary input.
    Io(io::Error),
    /// The stream did not conform to the STL format.
    Malformed(&'static str),
    /// Geometry is invalid or cannot be represented by the selected encoding.
    Geometry(GeomError),
}

impl fmt::Display for StlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "STL I/O: {error}"),
            Self::Malformed(reason) => write!(formatter, "malformed STL: {reason}"),
            Self::Geometry(error) => write!(formatter, "STL geometry: {error}"),
        }
    }
}

impl std::error::Error for StlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Malformed(_) => None,
            Self::Geometry(error) => Some(error),
        }
    }
}

impl From<io::Error> for StlError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<GeomError> for StlError {
    fn from(error: GeomError) -> Self {
        Self::Geometry(error)
    }
}

impl From<StlError> for GeomError {
    fn from(error: StlError) -> Self {
        match error {
            StlError::Geometry(error) => error,
            StlError::Malformed(what) => Self::Degenerate {
                what,
                value_mm: 0.0,
            },
            StlError::Io(_) => Self::Degenerate {
                what: "STL input/output stream",
                value_mm: 0.0,
            },
        }
    }
}

/// Reads a binary or ASCII STL by buffering input and detecting the format.
/// An exact match to the binary count takes precedence over an ASCII `solid`
/// header, which can also appear in a binary STL. See [`read_binary_stl`] and
/// [`read_ascii_stl`] for format-specific reads.
pub fn read_stl(mut reader: impl Read) -> Result<TriMesh, StlError> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    if let Some(count) = bytes.get(80..84) {
        let count = u32::from_le_bytes([count[0], count[1], count[2], count[3]]);
        let expected = HEADER_BYTES as u64 + FACET_BYTES as u64 * u64::from(count);
        if expected == bytes.len() as u64 {
            return read_binary_stl(bytes.as_slice());
        }
    }
    if let Ok(text) = std::str::from_utf8(&bytes)
        && text.split_ascii_whitespace().next() == Some("solid")
    {
        return parse_ascii(text);
    }
    read_binary_stl(bytes.as_slice())
}

/// Reads a binary STL with the standard little-endian layout. Attribute words
/// are ignored. A short header or facet, or bytes beyond the declared facets,
/// is an error. Stored normals are ignored in favour of vertex winding.
/// Exact duplicate vertices are welded in first-use order, including signed
/// zeros. All triangles belong to the single freeform face with ID zero.
pub fn read_binary_stl(mut reader: impl Read) -> Result<TriMesh, StlError> {
    let mut header = [0; HEADER_BYTES];
    reader.read_exact(&mut header)?;
    let count = u32::from_le_bytes([header[80], header[81], header[82], header[83]]);
    let mut mesh = StlMesh::default();
    let mut facet = [0; FACET_BYTES];
    for _ in 0..count {
        reader.read_exact(&mut facet)?;
        let points = std::array::from_fn(|vertex| {
            Point3::from_array(std::array::from_fn(|component| {
                let i = 12 + vertex * 12 + component * 4;
                f64::from(f32::from_le_bytes([
                    facet[i],
                    facet[i + 1],
                    facet[i + 2],
                    facet[i + 3],
                ]))
            }))
        });
        mesh.push(points)?;
    }
    match reader.read_exact(&mut [0]) {
        Ok(()) => Err(StlError::Malformed("bytes after the last binary facet")),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => mesh.finish(),
        Err(error) => Err(error.into()),
    }
}

/// Reads ASCII STL solids with whitespace-separated facet records and names
/// on the header and footer lines. Every solid and facet must be complete. Normals
/// are ignored in favour of vertex winding. Exact duplicate vertices are welded
/// in first-use order, and all triangles share freeform face zero.
pub fn read_ascii_stl(mut reader: impl Read) -> Result<TriMesh, StlError> {
    let mut text = String::new();
    reader.read_to_string(&mut text)?;
    parse_ascii(&text)
}

fn parse_ascii(text: &str) -> Result<TriMesh, StlError> {
    let mut tokens = AsciiTokens { remaining: text };
    let mut mesh = StlMesh::default();
    let mut solid = tokens.next();
    loop {
        if solid != Some("solid") {
            return Err(StlError::Malformed("expected an ASCII solid header"));
        }
        tokens.skip_name();
        loop {
            match tokens.next() {
                Some("endsolid") => break,
                Some("facet") => {
                    tokens.expect("normal")?;
                    tokens.vector()?;
                    tokens.expect("outer")?;
                    tokens.expect("loop")?;
                    let mut points = [Point3::ZERO; 3];
                    for point in &mut points {
                        tokens.expect("vertex")?;
                        *point = tokens.vector()?;
                    }
                    tokens.expect("endloop")?;
                    tokens.expect("endfacet")?;
                    mesh.push(points)?;
                }
                _ => return Err(StlError::Malformed("expected an ASCII facet or endsolid")),
            }
        }
        tokens.skip_name();
        solid = tokens.next();
        if solid.is_none() {
            return mesh.finish();
        }
    }
}

struct AsciiTokens<'a> {
    remaining: &'a str,
}

impl<'a> AsciiTokens<'a> {
    fn next(&mut self) -> Option<&'a str> {
        self.remaining = self.remaining.trim_ascii_start();
        let end = self
            .remaining
            .find(|character: char| character.is_ascii_whitespace())
            .unwrap_or(self.remaining.len());
        let (token, rest) = self.remaining.split_at(end);
        self.remaining = rest;
        (!token.is_empty()).then_some(token)
    }

    fn skip_name(&mut self) {
        self.remaining = self.remaining.split_once('\n').map_or("", |(_, rest)| rest);
    }

    fn expect(&mut self, keyword: &str) -> Result<(), StlError> {
        if self.next() == Some(keyword) {
            Ok(())
        } else {
            Err(StlError::Malformed("incomplete or invalid ASCII facet"))
        }
    }

    fn vector(&mut self) -> Result<Point3, StlError> {
        let mut coordinates = [0.0; 3];
        for coordinate in &mut coordinates {
            *coordinate = self
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .ok_or(StlError::Malformed("invalid ASCII coordinate"))?;
        }
        Ok(Point3::from_array(coordinates))
    }
}

#[derive(Default)]
struct StlMesh {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    indices: BTreeMap<[u64; 3], u32>,
}

impl StlMesh {
    fn push(&mut self, points: [Point3; 3]) -> Result<(), GeomError> {
        let mut indices = [0; 3];
        for (point, index) in points.into_iter().zip(&mut indices) {
            if !point.is_finite() {
                return Err(GeomError::NonFinite { what: "STL vertex" });
            }
            let coordinates = point
                .to_array()
                .map(|value| if value == 0.0 { 0.0 } else { value });
            let next = u32::try_from(self.vertices.len()).map_err(|_| GeomError::OutOfRange {
                what: "STL vertex count",
                value: self.vertices.len() as f64,
                min: 0.0,
                max: f64::from(u32::MAX),
            })?;
            *index = *self
                .indices
                .entry(coordinates.map(f64::to_bits))
                .or_insert_with(|| {
                    self.vertices.push(Point3::from_array(coordinates));
                    next
                });
        }
        self.triangles.push(indices);
        Ok(())
    }

    fn finish(self) -> Result<TriMesh, StlError> {
        let face_of = vec![FaceId(0); self.triangles.len()];
        Ok(TriMesh::new(
            self.vertices,
            self.triangles,
            face_of,
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )?)
    }
}

/// Writes binary STL in triangle index order. Positions and winding normals
/// are rounded to STL's 32-bit floats. Coordinates outside their finite range
/// are rejected. Degenerate facets are emitted with zero normals.
pub fn write_binary_stl(mesh: &TriMesh, mut writer: impl Write) -> Result<(), StlError> {
    let count = mesh.triangles().len();
    let count = u32::try_from(count).map_err(|_| GeomError::OutOfRange {
        what: "binary STL facet count",
        value: count as f64,
        min: 0.0,
        max: f64::from(u32::MAX),
    })?;
    let mut header = [0; HEADER_BYTES];
    header[..8].copy_from_slice(b"Chipwise");
    header[80..].copy_from_slice(&count.to_le_bytes());
    writer.write_all(&header)?;
    for (i, &triangle) in mesh.triangles().iter().enumerate() {
        let mut facet = [0; FACET_BYTES];
        for (vector, bytes) in facet_vectors(mesh, i as u32, triangle)
            .into_iter()
            .zip(facet[..48].as_chunks_mut::<12>().0)
        {
            for (coordinate, field) in vector
                .to_array()
                .into_iter()
                .zip(bytes.as_chunks_mut::<4>().0)
            {
                let rounded = coordinate as f32;
                if !rounded.is_finite() {
                    return Err(GeomError::OutOfRange {
                        what: "binary STL coordinate",
                        value: coordinate,
                        min: -f64::from(f32::MAX),
                        max: f64::from(f32::MAX),
                    }
                    .into());
                }
                *field = rounded.to_le_bytes();
            }
        }
        writer.write_all(&facet)?;
    }
    Ok(())
}

/// Writes an ASCII STL solid in triangle index order, using round-trippable
/// decimal coordinates. Degenerate facets are emitted with zero normals.
pub fn write_ascii_stl(mesh: &TriMesh, mut writer: impl Write) -> Result<(), StlError> {
    writeln!(writer, "solid chipwise")?;
    for (i, &triangle) in mesh.triangles().iter().enumerate() {
        let [normal, a, b, c] = facet_vectors(mesh, i as u32, triangle);
        let [nx, ny, nz] = normal.to_array();
        writeln!(writer, "  facet normal {nx:e} {ny:e} {nz:e}")?;
        writeln!(writer, "    outer loop")?;
        for [x, y, z] in [a, b, c].map(|point| point.to_array()) {
            writeln!(writer, "      vertex {x:e} {y:e} {z:e}")?;
        }
        writeln!(writer, "    endloop")?;
        writeln!(writer, "  endfacet")?;
    }
    writeln!(writer, "endsolid chipwise")?;
    Ok(())
}

fn facet_vectors(mesh: &TriMesh, index: u32, triangle: [u32; 3]) -> [Point3; 4] {
    let [a, b, c] = triangle.map(|vertex| mesh.vertices()[vertex as usize]);
    let normal = mesh
        .triangle_normal(index)
        .map_or(Point3::ZERO, |unit| unit.get());
    [normal, a, b, c]
}
