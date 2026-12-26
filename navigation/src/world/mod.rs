//! The world in one file, ready to load.
//!
//! ```text
//! notice, a zero byte, "WSWORLD\n", version u32, length of the body u64, body, checksum u64
//! ```
//!
//! The body is the ground, the obstacles, the lanes, then 0, or 1 and the navigation mesh. A lane is its line, its
//! speed, those it leads to, then 0, or 1 and the junction that it goes through. Everything is
//! little-endian. The checksum covers all the bytes before it. It finds damage, not forgery:
//! the contents are checked all the same.

pub(crate) mod codec;

use std::{fmt, thread};

use crate::{
    BadLane, BadMesh, Geometry, LaneId, LaneShape, Lanes, Mesh, Navmesh, RapierCollisions, Solid,
    convert::{vec3, vector},
};
use codec::{POINT, Reader, Writer, point, word};

const MAGIC: &[u8; 8] = b"WSWORLD\n";
const VERSION: u32 = 2;
/// The most bytes of a notice.
const MAX_NOTICE: usize = 4096;
/// The magic, the version and the length of the body.
const HEADER: usize = 8 + 4 + 8;
const CHECKSUM: usize = 8;
/// A mesh without vertices nor triangles: two lengths.
const EMPTY_MESH: usize = 8;
/// A lane without points nor lanes after it: two lengths, its speed and whether it is a turn.
const EMPTY_LANE: usize = 13;

/// A world that is ready to be simulated.
pub struct World {
    /// The text at the start of the file: who the data is from, and under which license.
    pub notice: String,
    pub geometry: Geometry,
    /// Built over `geometry`.
    pub collisions: RapierCollisions,
    pub lanes: Lanes,
    /// Missing until someone has built it: see [`Navmesh::new`].
    pub navmesh: Option<Navmesh>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// It does not start as a world file does.
    NotAWorld,
    /// Written by another version of this format.
    Version { found: u32, read: u32 },
    /// Shorter than it says.
    Truncated,
    /// Its bytes are not those that were written.
    Altered,
    /// It holds something that makes no sense.
    Invalid(&'static str),
    /// A mesh of the geometry makes no sense.
    Mesh(BadMesh),
    /// A lane makes no sense.
    Lanes(BadLane),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAWorld => write!(f, "this is not a world file"),
            Self::Version { found, read } => write!(
                f,
                "the world file has version {found} and only version {read} can be read: \
                 import and prepare it again"
            ),
            Self::Truncated => write!(f, "the world file is cut short"),
            Self::Altered => write!(f, "the world file is damaged: its checksum does not match"),
            Self::Invalid(what) => write!(f, "the world file makes no sense: {what}"),
            Self::Mesh(error) => write!(
                f,
                "the world file holds a shape that makes no sense: {error:?}"
            ),
            Self::Lanes(error) => write!(
                f,
                "the world file holds a lane that makes no sense: {error:?}"
            ),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<BadMesh> for ReadError {
    fn from(error: BadMesh) -> Self {
        Self::Mesh(error)
    }
}

impl From<BadLane> for ReadError {
    fn from(error: BadLane) -> Self {
        Self::Lanes(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// The notice holds a zero byte, or is longer than 4096 bytes.
    Notice,
    /// The navigation mesh was built over another ground.
    OtherGround,
    /// A list has more items than a `u32` counts.
    TooLarge,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Notice => write!(f, "the notice is too long or holds a zero byte"),
            Self::OtherGround => write!(f, "the navigation mesh is of another ground"),
            Self::TooLarge => write!(f, "the world is too large for the format"),
        }
    }
}

impl std::error::Error for WriteError {}

impl World {
    /// The bytes of a world file. `navmesh` must have been built over `geometry`.
    pub fn write(
        notice: &str,
        geometry: &Geometry,
        lanes: &Lanes,
        navmesh: Option<&Navmesh>,
    ) -> Result<Vec<u8>, WriteError> {
        if notice.len() > MAX_NOTICE || notice.contains('\0') {
            return Err(WriteError::Notice);
        }
        if navmesh.is_some_and(|navmesh| !navmesh.covers(&geometry.ground)) {
            return Err(WriteError::OtherGround);
        }
        let mut body = Writer::default();
        write_mesh(&mut body, &geometry.ground)?;
        body.length(geometry.obstacles.len())?;
        for solid in &geometry.obstacles {
            write_mesh(&mut body, solid.mesh())?;
        }
        write_lanes(&mut body, lanes)?;
        body.0.push(u8::from(navmesh.is_some()));
        if let Some(navmesh) = navmesh {
            navmesh.write(&mut body)?;
        }
        Ok(seal(notice, &body.0))
    }

    /// Reads a whole world file, and builds its [`RapierCollisions`].
    pub fn read(file: &[u8]) -> Result<Self, ReadError> {
        let (notice, body) = open(file)?;
        let mut input = Reader(body);
        let geometry = read_geometry(&mut input)?;
        // The collisions take most of the time, so the rest is read while they are built.
        let (collisions, rest) = thread::scope(|scope| {
            let collisions = scope.spawn(|| RapierCollisions::new(&geometry));
            let rest = read_lanes(&mut input)
                .and_then(|lanes| Ok((lanes, read_navmesh(input, &geometry.ground)?)));
            match collisions.join() {
                Ok(collisions) => (collisions, rest),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        });
        let (lanes, navmesh) = rest?;
        Ok(Self {
            notice: notice.to_owned(),
            lanes,
            navmesh,
            collisions,
            geometry,
        })
    }
}

fn read_navmesh(mut input: Reader, ground: &Mesh) -> Result<Option<Navmesh>, ReadError> {
    let navmesh = match input.u8()? {
        0 => None,
        1 => Some(Navmesh::read(&mut input, ground)?),
        _ => return Err(ReadError::Invalid("a mesh is neither there nor missing")),
    };
    if input.0.is_empty() {
        Ok(navmesh)
    } else {
        Err(ReadError::Invalid("bytes follow the world"))
    }
}

fn seal(notice: &str, body: &[u8]) -> Vec<u8> {
    let mut file = Vec::with_capacity(notice.len() + 1 + HEADER + body.len() + CHECKSUM);
    file.extend_from_slice(notice.as_bytes());
    file.push(0);
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&VERSION.to_le_bytes());
    file.extend_from_slice(&(body.len() as u64).to_le_bytes());
    file.extend_from_slice(body);
    let sum = checksum(&file);
    file.extend_from_slice(&sum.to_le_bytes());
    file
}

/// The notice and the body of a file, once its frame is checked.
fn open(file: &[u8]) -> Result<(&str, &[u8]), ReadError> {
    let end = file
        .iter()
        .take(MAX_NOTICE + 1)
        .position(|&byte| byte == 0)
        .ok_or(ReadError::NotAWorld)?;
    let mut header = Reader(&file[end + 1..]);
    let magic = &header.0[..header.0.len().min(MAGIC.len())];
    if !MAGIC.starts_with(magic) {
        return Err(ReadError::NotAWorld);
    }
    header.array::<8>().map_err(|_| ReadError::Truncated)?;
    let version = header.u32().map_err(|_| ReadError::Truncated)?;
    if version != VERSION {
        return Err(ReadError::Version {
            found: version,
            read: VERSION,
        });
    }
    let length = header.array().map_err(|_| ReadError::Truncated)?;
    let length = u64::from_le_bytes(length);
    let rest = header.0;
    let Some(body) = (rest.len() as u64).checked_sub(CHECKSUM as u64) else {
        return Err(ReadError::Truncated);
    };
    if body < length {
        return Err(ReadError::Truncated);
    }
    if body > length {
        return Err(ReadError::Altered);
    }
    let (covered, sum) = file
        .split_last_chunk::<CHECKSUM>()
        .ok_or(ReadError::Truncated)?;
    if checksum(covered) != u64::from_le_bytes(*sum) {
        return Err(ReadError::Altered);
    }
    let notice = std::str::from_utf8(&file[..end])
        .map_err(|_| ReadError::Invalid("the notice is not text"))?;
    Ok((notice, &rest[..rest.len() - CHECKSUM]))
}

/// Four sums side by side, for speed. A step is one to one in its sum, so two files that differ
/// in one word only never have the same checksum.
fn checksum(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x9e37_79b9_7f4a_7c15;
    let step = |sum: u64, word: u64| (sum ^ word).wrapping_mul(PRIME).rotate_left(29);
    let mut sums = [1, 2, 3, 4];
    let (blocks, rest) = bytes.as_chunks::<32>();
    for block in blocks {
        for (sum, word) in sums.iter_mut().zip(block.as_chunks::<8>().0) {
            *sum = step(*sum, u64::from_le_bytes(*word));
        }
    }
    let mut last = [0; 32];
    last[..rest.len()].copy_from_slice(rest);
    for (sum, word) in sums.iter_mut().zip(last.as_chunks::<8>().0) {
        *sum = step(*sum, u64::from_le_bytes(*word));
    }
    sums.into_iter().fold(bytes.len() as u64, step)
}

fn write_mesh(out: &mut Writer, mesh: &Mesh) -> Result<(), WriteError> {
    out.length(mesh.vertices().len())?;
    for &vertex in mesh.vertices() {
        out.point(vector(vertex));
    }
    out.length(mesh.triangles().len())?;
    for triangle in mesh.triangles() {
        for &corner in triangle {
            out.u32(corner);
        }
    }
    Ok(())
}

fn write_lanes(out: &mut Writer, lanes: &Lanes) -> Result<(), WriteError> {
    out.length(lanes.len())?;
    for lane in lanes.iter() {
        let shape = lane.shape();
        out.length(shape.line.len())?;
        for &point in &shape.line {
            out.point(vector(point));
        }
        out.f32(shape.speed);
        out.length(shape.next.len())?;
        for next in &shape.next {
            out.u32(next.0);
        }
        out.0.push(u8::from(shape.junction.is_some()));
        if let Some(junction) = shape.junction {
            out.u32(junction);
        }
    }
    Ok(())
}

fn read_lanes(input: &mut Reader) -> Result<Lanes, ReadError> {
    let count = input.length(EMPTY_LANE)?;
    let mut shapes = Vec::with_capacity(count);
    for _ in 0..count {
        let line = input.records::<POINT>()?;
        let line = line.iter().map(|record| vec3(point(record, 0))).collect();
        let speed = input.f32()?;
        let next = input.records::<4>()?;
        let next = next
            .iter()
            .map(|&id| LaneId(u32::from_le_bytes(id)))
            .collect();
        let junction = match input.u8()? {
            0 => None,
            1 => Some(input.u32()?),
            _ => return Err(ReadError::Invalid("a lane is neither a turn nor another")),
        };
        shapes.push(LaneShape {
            line,
            speed,
            next,
            junction,
        });
    }
    Ok(Lanes::new(shapes)?)
}

/// The vertices and the triangles of a mesh, as they are in the file.
type StoredMesh<'a> = (&'a [[u8; POINT]], &'a [[u8; 12]]);

fn split_mesh<'a>(input: &mut Reader<'a>) -> Result<StoredMesh<'a>, ReadError> {
    Ok((input.records()?, input.records()?))
}

fn mesh((vertices, triangles): StoredMesh) -> Result<Mesh, BadMesh> {
    let vertices = vertices
        .iter()
        .map(|record| vec3(point(record, 0)))
        .collect();
    let triangles = triangles
        .iter()
        .map(|record| std::array::from_fn(|i| u32::from_le_bytes(word(record, i))))
        .collect();
    Mesh::new(vertices, triangles)
}

fn read_geometry(input: &mut Reader) -> Result<Geometry, ReadError> {
    let ground = mesh(split_mesh(input)?)?;
    let count = input.length(EMPTY_MESH)?;
    let mut stored = Vec::with_capacity(count);
    for _ in 0..count {
        stored.push(split_mesh(input)?);
    }
    Ok(Geometry {
        ground,
        obstacles: solids(&stored)?,
    })
}

/// Checking that a city of solids is closed takes a second on one core, so all of them work.
fn solids(stored: &[StoredMesh]) -> Result<Vec<Solid>, BadMesh> {
    let threads = thread::available_parallelism().map_or(1, usize::from);
    let share = stored.len().div_ceil(threads).max(1);
    thread::scope(|scope| {
        let workers: Vec<_> = stored
            .chunks(share)
            .map(|meshes| {
                scope.spawn(move || {
                    let solids = meshes.iter().map(|&stored| Solid::new(mesh(stored)?));
                    solids.collect::<Result<Vec<_>, _>>()
                })
            })
            .collect();
        let mut solids = Vec::with_capacity(stored.len());
        for worker in workers {
            match worker.join() {
                Ok(share) => solids.extend(share?),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        Ok(solids)
    })
}

#[cfg(test)]
mod tests;
