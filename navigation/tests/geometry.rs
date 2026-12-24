use worldsim_core::Vec3;
use worldsim_navigation::{BadMesh, Mesh, Solid};

const ORIGIN: Vec3 = Vec3::new(0.0, 0.0, 0.0);
const EAST: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const NORTH: Vec3 = Vec3::new(0.0, 1.0, 0.0);
const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

const OUTWARDS: [[u32; 3]; 4] = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];

fn pyramid(triangles: Vec<[u32; 3]>) -> Result<Solid, BadMesh> {
    Solid::new(Mesh::new(vec![ORIGIN, EAST, NORTH, UP], triangles)?)
}

#[test]
fn a_closed_volume_is_a_solid() {
    assert!(pyramid(OUTWARDS.to_vec()).is_ok());
}

#[test]
fn a_volume_with_a_hole_is_refused() {
    let open = pyramid(OUTWARDS[..3].to_vec());
    assert!(matches!(open, Err(BadMesh::NotClosed { .. })), "{open:?}");
}

#[test]
fn a_volume_that_faces_inwards_is_refused() {
    let inwards = OUTWARDS.iter().map(|&[a, b, c]| [a, c, b]).collect();
    assert_eq!(pyramid(inwards), Err(BadMesh::InsideOut));
    assert_eq!(pyramid(Vec::new()), Err(BadMesh::InsideOut));
}

#[test]
fn a_triangle_facing_the_wrong_way_is_refused() {
    let mut triangles = OUTWARDS.to_vec();
    triangles[0] = [0, 1, 2];
    let twisted = pyramid(triangles);
    assert!(
        matches!(twisted, Err(BadMesh::NotClosed { .. })),
        "{twisted:?}"
    );
}

#[test]
fn coordinates_that_make_no_sense_are_refused() {
    for bad in [f32::NAN, f32::INFINITY, 1e9] {
        let mesh = Mesh::new(vec![ORIGIN, Vec3::new(0.0, bad, 0.0)], Vec::new());
        assert_eq!(mesh, Err(BadMesh::OutOfRange { vertex: 1 }));
    }
}

#[test]
fn a_triangle_without_its_vertices_is_refused() {
    let mesh = Mesh::new(vec![ORIGIN, EAST, NORTH], vec![[0, 1, 2], [0, 1, 3]]);
    assert_eq!(mesh, Err(BadMesh::NoSuchVertex { triangle: 1 }));
}
